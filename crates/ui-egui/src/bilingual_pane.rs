//! Right-side Translation Assistant task pane: status summary, AI edit diff approval,
//! glossary suggestions, and terminology management.

use bilingual_core::{DiffSegment, GlossarySuggestion, ParaId, ParaStatus, Paragraph, diff_sentences};
use egui::{Color32, RichText, Ui};
use serde_json::json;

use crate::WordApp;

/// Transient UI state for the Translation Assistant pane and partner-side inline editor.
#[derive(Default)]
pub(crate) struct BilingualUiState {
    pub(crate) selected_para: Option<ParaId>,
    pub(crate) last_synced_para_idx: Option<usize>,
    pub(crate) ai_instruction: String,
    pub(crate) glossary_en: String,
    pub(crate) glossary_ko: String,
    pub(crate) glossary_note: String,
    pub(crate) glossary_case_sensitive: bool,
    pub(crate) glossary_global: bool,
    pub(crate) editing_para: Option<ParaId>,
    pub(crate) edit_buffer: String,
}

pub(crate) fn show(app: &mut WordApp, ui: &mut Ui) {
    let Some(state) = app.session.bilingual.as_ref() else {
        ui.heading("Translation Assistant");
        ui.add_space(6.0);
        ui.label("Open a paired _EN.docx / _KR.docx contract or initialize bilingual mode for this document.");
        ui.add_space(8.0);
        if ui.button("Initialize Bilingual Pair").clicked() {
            let _ = app.run("bilingual.init", json!({}));
        }
        return;
    };

    let counts = state.doc.counts();
    let pending_edits: Vec<Paragraph> = state.doc.paragraphs.iter().filter(|p| p.status == ParaStatus::PendingEdit).cloned().collect();
    let suggestions: Vec<GlossarySuggestion> = state.pending_suggestions.clone();
    let doc_glossary = state.doc.doc_glossary.clone();
    let global_glossary = state.global_glossary.entries.clone();
    let active_lang_label = match state.active_lang {
        bilingual_core::Lang::En => "EN",
        bilingual_core::Lang::Ko => "KR",
    };
    let job_running = {
        #[cfg(not(target_arch = "wasm32"))]
        {
            state.active_job.as_ref().map(|j| j.label.clone())
        }
        #[cfg(target_arch = "wasm32")]
        {
            None::<String>
        }
    };

    let mut actions: Vec<(&'static str, serde_json::Value)> = Vec::new();

    ui.heading("Translation Assistant");
    ui.label(
        RichText::new(format!(
            "Active editor: {active_lang_label}  |  Stale: {}  ·  Protected: {}  ·  Untranslated: {}  ·  Pending: {}",
            counts.stale, counts.manual, counts.untranslated, counts.pending_edit
        ))
        .small(),
    );
    if let Some(label) = job_running.as_deref() {
        ui.label(RichText::new(format!("Running: {label}…")).small().color(Color32::from_rgb(37, 99, 235)));
    }
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        if ui.add_enabled(job_running.is_none(), egui::Button::new("Translate All")).clicked() {
            actions.push(("bilingual.translate", json!({"all": true, "async": true})));
        }
        if ui.button("Save _EN / _KR").clicked() {
            actions.push(("bilingual.savePair", json!({})));
        }
        if ui.button("Switch Side").clicked() {
            actions.push(("bilingual.switchSide", json!({})));
        }
    });

    ui.separator();
    show_ai_edit_section(app, ui, job_running.is_some(), &mut actions);

    if !pending_edits.is_empty() {
        ui.separator();
        ui.strong(format!("Pending AI Edits ({})", pending_edits.len()));
        for para in &pending_edits {
            show_pending_edit_card(ui, para, &mut actions);
        }
    }

    if !suggestions.is_empty() {
        ui.separator();
        ui.strong("Glossary Suggestions");
        for sug in &suggestions {
            ui.group(|ui| {
                ui.label(format!("Add to glossary? \"{}\" → \"{}\" ({}x)", sug.en, sug.ko, sug.count));
                ui.horizontal(|ui| {
                    if ui.button("Add").clicked() {
                        actions.push(("bilingual.glossaryAdd", json!({"en": sug.en, "ko": sug.ko, "scope": "document"})));
                    }
                    if ui.button("Ignore").clicked() {
                        actions.push(("bilingual.glossaryIgnore", json!({"en": sug.en, "ko": sug.ko})));
                    }
                });
            });
        }
    }

    ui.separator();
    show_glossary_section(app, ui, &doc_glossary, &global_glossary, &mut actions);

    for (cmd, params) in actions {
        let _ = app.run(cmd, params);
    }
}

fn show_ai_edit_section(app: &mut WordApp, ui: &mut Ui, busy: bool, actions: &mut Vec<(&'static str, serde_json::Value)>) {
    ui.strong("AI Edit (Both Sides)");
    let sel_label = match app.bilingual_ui.selected_para {
        Some(id) => format!("Target paragraph: {}", id.to_string().chars().take(8).collect::<String>()),
        None => "Select a paragraph on the partner pane to target.".to_string(),
    };
    ui.label(RichText::new(sel_label).small());
    ui.add(
        egui::TextEdit::multiline(&mut app.bilingual_ui.ai_instruction)
            .desired_rows(2)
            .hint_text("e.g. Change payment term to 45 days and make more concise"),
    );
    if ui.add_enabled(!busy, egui::Button::new("Propose AI Edit")).clicked()
        && let Some(id) = app.bilingual_ui.selected_para
        && !app.bilingual_ui.ai_instruction.trim().is_empty()
    {
        let instr = app.bilingual_ui.ai_instruction.trim().to_string();
        actions.push(("bilingual.edit", json!({"para_ids": [id.to_string()], "instruction": instr, "async": true})));
    }
}

fn show_pending_edit_card(ui: &mut Ui, para: &Paragraph, actions: &mut Vec<(&'static str, serde_json::Value)>) {
    let Some(edit) = para.pending_edit.as_ref() else {
        return;
    };
    let proposed_en = edit.en.iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join(" ");
    let proposed_ko = edit.ko.iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join(" ");
    ui.group(|ui| {
        ui.label(RichText::new(format!("Instruction: {}", edit.instruction)).small().italics());
        ui.label(RichText::new("EN:").strong());
        render_inline_diff(ui, &para.en.text, &proposed_en);
        ui.label(RichText::new("KR:").strong());
        render_inline_diff(ui, &para.ko.text, &proposed_ko);
        ui.horizontal(|ui| {
            if ui.button("Apply to Both").clicked() {
                actions.push(("bilingual.approveEdit", json!({"para_id": para.id.to_string()})));
            }
            if ui.button("Cancel").clicked() {
                actions.push(("bilingual.rejectEdit", json!({"para_id": para.id.to_string()})));
            }
        });
    });
}

pub(crate) fn render_inline_diff(ui: &mut Ui, old_text: &str, new_text: &str) {
    let segments = diff_sentences(old_text, new_text);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for seg in segments {
            match seg {
                DiffSegment::Equal(t) => {
                    ui.label(t);
                }
                DiffSegment::Delete(t) => {
                    ui.label(RichText::new(t).strikethrough().color(Color32::from_rgb(185, 28, 28)));
                }
                DiffSegment::Insert(t) => {
                    ui.label(RichText::new(t).background_color(Color32::from_rgb(220, 252, 231)).color(Color32::from_rgb(22, 101, 52)));
                }
            }
        }
    });
}

fn show_glossary_section(
    app: &mut WordApp,
    ui: &mut Ui,
    doc_entries: &[bilingual_core::GlossaryEntry],
    global_entries: &[bilingual_core::GlossaryEntry],
    actions: &mut Vec<(&'static str, serde_json::Value)>,
) {
    ui.strong("Glossary");
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut app.bilingual_ui.glossary_en).desired_width(110.0).hint_text("EN term"));
        ui.add(egui::TextEdit::singleline(&mut app.bilingual_ui.glossary_ko).desired_width(110.0).hint_text("KR term"));
    });
    ui.add(egui::TextEdit::singleline(&mut app.bilingual_ui.glossary_note).hint_text("Note (optional)"));
    ui.horizontal(|ui| {
        ui.checkbox(&mut app.bilingual_ui.glossary_case_sensitive, "Case");
        ui.checkbox(&mut app.bilingual_ui.glossary_global, "Global");
        if ui.button("Add Rule").clicked() && !app.bilingual_ui.glossary_en.trim().is_empty() && !app.bilingual_ui.glossary_ko.trim().is_empty() {
            let scope = if app.bilingual_ui.glossary_global { "global" } else { "document" };
            actions.push((
                "bilingual.glossaryAdd",
                json!({
                    "en": app.bilingual_ui.glossary_en.trim(),
                    "ko": app.bilingual_ui.glossary_ko.trim(),
                    "note": app.bilingual_ui.glossary_note.trim(),
                    "case_sensitive": app.bilingual_ui.glossary_case_sensitive,
                    "scope": scope,
                }),
            ));
            app.bilingual_ui.glossary_en.clear();
            app.bilingual_ui.glossary_ko.clear();
            app.bilingual_ui.glossary_note.clear();
        }
    });

    ui.add_space(4.0);
    for entry in doc_entries.iter().chain(global_entries.iter()) {
        let scope_tag = match entry.scope {
            bilingual_core::Scope::Global => "Global",
            bilingual_core::Scope::Document => "Doc",
        };
        let note_suffix = entry.note.as_deref().map(|n| format!(" — {n}")).unwrap_or_default();
        ui.label(RichText::new(format!("[{scope_tag}] {} → {}{note_suffix}", entry.en, entry.ko)).small());
    }
}
