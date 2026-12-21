//! Right-side Translation Assistant task pane: status summary, AI edit diff approval,
//! glossary suggestions, and terminology management.

use bilingual_core::{DiffSegment, ParaId, ParaStatus, Paragraph, diff_sentences};
use egui::{Color32, RichText, Ui};
use serde_json::json;

use crate::WordApp;

/// Cached rasterized A4 pages of `partner_doc` rendered via `wordcraft_layout` + `wordcraft_render`.
pub(crate) struct PartnerPageCache {
    rev: u64,
    scale_key: u32,
    dpi_key: u32,
    layout_cache: wordcraft_layout::LayoutCache,
    pub(crate) layout: Option<std::sync::Arc<wordcraft_layout::DocLayout>>,
    pub(crate) textures: Vec<(egui::TextureHandle, egui::Vec2)>,
}

impl Default for PartnerPageCache {
    fn default() -> Self {
        Self { rev: 0, scale_key: 0, dpi_key: 0, layout_cache: wordcraft_layout::LayoutCache::new(), layout: None, textures: Vec::new() }
    }
}

impl PartnerPageCache {
    pub(crate) fn ensure(&mut self, ctx: &egui::Context, doc: &wordcraft_doc::Document, rev: u64, page_scale: f32) {
        let page_scale = page_scale.clamp(0.15, 6.0);
        let scale_key = (page_scale * 100.0).round() as u32;
        let dpi = ctx.pixels_per_point();
        let dpi_key = (dpi * 100.0).round() as u32;
        if self.rev == rev && self.scale_key == scale_key && self.dpi_key == dpi_key && !self.textures.is_empty() && self.layout.is_some() {
            return;
        }
        if self.rev != rev || self.layout.is_none() {
            let laid = wordcraft_layout::layout(doc, &mut self.layout_cache, &wordcraft_layout::LayoutOptions::default());
            self.layout = Some(std::sync::Arc::new(laid));
        }
        let Some(layout) = self.layout.as_ref() else {
            return;
        };
        let opts = wordcraft_render::RenderOptions::default();
        let raster_scale = (page_scale * dpi).clamp(0.5, 3.0);
        let mut new_textures = Vec::with_capacity(layout.pages.len());
        for (idx, page) in layout.pages.iter().enumerate() {
            let img = wordcraft_render::render_page(doc, page, raster_scale, &opts);
            let color_img = egui::ColorImage::from_rgba_premultiplied([img.width as usize, img.height as usize], &img.pixels);
            let tex = ctx.load_texture(format!("naranhi_partner_p{idx}_{rev}_{scale_key}"), color_img, egui::TextureOptions::LINEAR);
            new_textures.push((tex, egui::vec2(page.w * page_scale, page.h * page_scale)));
        }
        self.rev = rev;
        self.scale_key = scale_key;
        self.dpi_key = dpi_key;
        self.textures = new_textures;
    }
}

/// Transient UI state for the Translation Assistant pane and partner-side inline editor.
#[derive(Default)]
pub(crate) struct BilingualUiState {
    pub(crate) selected_para: Option<ParaId>,
    pub(crate) last_synced_para_idx: Option<usize>,
    pub(crate) last_left_scroll_y: f64,
    pub(crate) partner_card_mode: bool,
    pub(crate) partner_pages: PartnerPageCache,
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
    if app.session.bilingual.is_none() {
        ui.heading("Translation Assistant");
        ui.add_space(6.0);
        ui.label("Open a paired _EN.docx / _KR.docx contract or initialize bilingual mode for this document.");
        ui.add_space(8.0);
        if ui.button("Initialize Bilingual Pair").clicked()
            && let Err(err) = app.run("bilingual.init", json!({}))
        {
            app.status(format!("Error: {err}"));
        }
        return;
    }

    let mut actions: Vec<(&'static str, serde_json::Value)> = Vec::new();
    if let Some(state) = app.session.bilingual.as_ref() {
        let bui = &mut app.bilingual_ui;
        let counts = state.doc.counts();
        let active_lang_label = match state.active_lang {
            bilingual_core::Lang::En => "EN",
            bilingual_core::Lang::Ko => "KR",
        };
        let job_info = {
            #[cfg(not(target_arch = "wasm32"))]
            {
                state.active_job.as_ref().map(|j| {
                    let done = j.progress.completed.load(std::sync::atomic::Ordering::Relaxed);
                    let total = j.progress.total;
                    let secs = j.progress.started_at.elapsed().as_secs_f32();
                    (j.label.as_str(), j.progress.provider.as_str(), done, total, secs)
                })
            }
            #[cfg(target_arch = "wasm32")]
            {
                None::<(&str, &str, usize, usize, f32)>
            }
        };

        ui.heading("Translation Assistant");
        ui.label(
            RichText::new(format!(
                "Active editor: {active_lang_label}  |  Stale: {}  ·  Protected: {}  ·  Untranslated: {}  ·  Pending: {}",
                counts.stale, counts.manual, counts.untranslated, counts.pending_edit
            ))
            .small(),
        );
        if let Some((label, prov, done, total, secs)) = job_info {
            egui::Frame::new()
                .fill(Color32::from_rgb(239, 246, 255))
                .stroke(egui::Stroke::new(1.0, Color32::from_rgb(147, 197, 253)))
                .inner_margin(egui::Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(14.0));
                        ui.label(RichText::new(format!("{prov} · {label} ({done}/{total}) · {secs:.1}s")).small().strong());
                    });
                    let frac = if total > 0 { (done as f32 / total as f32).clamp(0.05, 1.0) } else { 0.5 };
                    ui.add(egui::ProgressBar::new(frac).animate(true).desired_height(5.0));
                });
        } else if let Some((msg, is_err)) = state.last_banner.as_ref() {
            let (bg, border, fg) = if *is_err {
                (Color32::from_rgb(254, 242, 242), Color32::from_rgb(252, 165, 165), Color32::from_rgb(185, 28, 28))
            } else {
                (Color32::from_rgb(236, 253, 245), Color32::from_rgb(110, 231, 183), Color32::from_rgb(6, 95, 70))
            };
            egui::Frame::new().fill(bg).stroke(egui::Stroke::new(1.0, border)).inner_margin(egui::Margin::symmetric(8, 5)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(msg).small().color(fg));
                    if ui.small_button("×").clicked() {
                        actions.push(("bilingual.toggleView", json!({"dismiss_banner": true})));
                    }
                });
            });
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(job_info.is_none(), egui::Button::new("Translate All")).clicked() {
                actions.push(("bilingual.translate", json!({"all": true, "async": true})));
            }
            if ui.add_enabled(job_info.is_none(), egui::Button::new("Translate Selection")).clicked() {
                actions.push(("bilingual.translateSelection", json!({"async": true})));
            }
            if ui.button("Save _EN / _KR").clicked() {
                actions.push(("bilingual.savePair", json!({})));
            }
            if ui.button("Switch Side").clicked() {
                actions.push(("bilingual.switchSide", json!({})));
            }
            if ui.small_button("Clear Cache").clicked() {
                actions.push(("bilingual.clearCache", json!({})));
            }
        });
        if !state.available_providers.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Provider:").small());
                for prov in &state.available_providers {
                    if ui.selectable_label(prov == &state.active_provider, RichText::new(prov).small()).clicked() {
                        actions.push(("bilingual.toggleView", json!({"active_provider": prov})));
                    }
                }
            });
        }

        ui.separator();
        show_ai_edit_section(bui, ui, job_info.is_some(), &mut actions);

        let pending_count = state.doc.paragraphs.iter().filter(|p| p.status == ParaStatus::PendingEdit).count();
        if pending_count > 0 {
            ui.separator();
            ui.strong(format!("Pending AI Edits ({pending_count})"));
            for para in state.doc.paragraphs.iter().filter(|p| p.status == ParaStatus::PendingEdit) {
                show_pending_edit_card(ui, para, &mut actions);
            }
        }

        if !state.pending_suggestions.is_empty() {
            ui.separator();
            ui.strong("Glossary Suggestions");
            for sug in &state.pending_suggestions {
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
        show_glossary_section(bui, ui, &state.doc.doc_glossary, &state.global_glossary.entries, &mut actions);
    }

    for (cmd, params) in actions {
        if let Err(err) = app.run(cmd, params) {
            app.status(format!("Error: {err}"));
        }
    }
}

fn show_ai_edit_section(bui: &mut BilingualUiState, ui: &mut Ui, busy: bool, actions: &mut Vec<(&'static str, serde_json::Value)>) {
    ui.strong("AI Edit (Both Sides)");
    let sel_label = match bui.selected_para {
        Some(id) => format!("Target paragraph: {}", id.to_string().chars().take(8).collect::<String>()),
        None => "Select a paragraph on the partner pane to target.".to_string(),
    };
    ui.label(RichText::new(sel_label).small());
    ui.add(egui::TextEdit::multiline(&mut bui.ai_instruction).desired_rows(2).hint_text("e.g. Change payment term to 45 days and make more concise"));
    if ui.add_enabled(!busy, egui::Button::new("Propose AI Edit")).clicked()
        && let Some(id) = bui.selected_para
        && !bui.ai_instruction.trim().is_empty()
    {
        let instr = bui.ai_instruction.trim().to_string();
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
    bui: &mut BilingualUiState,
    ui: &mut Ui,
    doc_entries: &[bilingual_core::GlossaryEntry],
    global_entries: &[bilingual_core::GlossaryEntry],
    actions: &mut Vec<(&'static str, serde_json::Value)>,
) {
    ui.strong("Glossary");
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut bui.glossary_en).desired_width(110.0).hint_text("EN term"));
        ui.add(egui::TextEdit::singleline(&mut bui.glossary_ko).desired_width(110.0).hint_text("KR term"));
    });
    ui.add(egui::TextEdit::singleline(&mut bui.glossary_note).hint_text("Note (optional)"));
    ui.horizontal(|ui| {
        ui.checkbox(&mut bui.glossary_case_sensitive, "Case");
        ui.checkbox(&mut bui.glossary_global, "Global");
        if ui.button("Add Rule").clicked() && !bui.glossary_en.trim().is_empty() && !bui.glossary_ko.trim().is_empty() {
            let scope = if bui.glossary_global { "global" } else { "document" };
            actions.push((
                "bilingual.glossaryAdd",
                json!({
                    "en": bui.glossary_en.trim(),
                    "ko": bui.glossary_ko.trim(),
                    "note": bui.glossary_note.trim(),
                    "case_sensitive": bui.glossary_case_sensitive,
                    "scope": scope,
                }),
            ));
            bui.glossary_en.clear();
            bui.glossary_ko.clear();
            bui.glossary_note.clear();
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
