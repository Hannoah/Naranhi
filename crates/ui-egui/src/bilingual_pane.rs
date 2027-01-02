//! Right-side Translation Assistant task pane and shared Translation & AI Settings UI.

use bilingual_core::{DiffSegment, GlossaryEntry, ParaId, ParaStatus, Paragraph, Scope, diff_sentences};
use egui::{Color32, CornerRadius, Frame, Margin, RichText, Stroke, Ui};
use serde_json::json;

use crate::WordApp;

/// Transient UI state for the Translation Assistant pane, settings modal, and twin Word editor.
#[derive(Default)]
pub(crate) struct BilingualUiState {
    pub(crate) selected_para: Option<ParaId>,
    pub(crate) last_synced_para_idx: Option<usize>,
    pub(crate) partner_card_mode: bool,
    pub(crate) settings_open: bool,
    pub(crate) twin_session: Option<wordcraft_engine::Session>,
    pub(crate) twin_canvas: crate::canvas::CanvasState,
    pub(crate) twin_synced_key: Option<(ParaId, bilingual_core::Lang, u64)>,
    pub(crate) cached_partner_hl: Option<(u64, u64, wordcraft_engine::Selection, u64, Vec<(usize, wordcraft_geom::Rect)>)>,
    pub(crate) ai_instruction: String,
    pub(crate) glossary_en: String,
    pub(crate) glossary_ko: String,
    pub(crate) glossary_note: String,
    pub(crate) glossary_case_sensitive: bool,
    pub(crate) glossary_global: bool,
    pub(crate) editing_para: Option<ParaId>,
    pub(crate) edit_buffer: String,
}

#[derive(Clone, Copy)]
pub(crate) struct ModernPalette {
    pub(crate) panel: Color32,
    pub(crate) chrome: Color32,
    pub(crate) border: Color32,
    pub(crate) text: Color32,
    pub(crate) muted: Color32,
    pub(crate) accent: Color32,
    pub(crate) on_accent: Color32,
    pub(crate) accent_soft: Color32,
    pub(crate) hover: Color32,
    pub(crate) ok: Color32,
    pub(crate) ok_soft: Color32,
    pub(crate) warn: Color32,
    pub(crate) warn_soft: Color32,
    pub(crate) bad: Color32,
    pub(crate) bad_soft: Color32,
}

impl ModernPalette {
    pub(crate) fn of(ui: &Ui) -> Self {
        let env = craft::ui::runtime::env::Env::of(ui);
        let dark = ui.visuals().dark_mode;
        let accent = craft::ui::style::rgba_color(env.tokens.color.accent.solid);
        let on_accent = craft::ui::style::rgba_color(env.tokens.color.text.on_strong);
        let ok = if dark { Color32::from_rgb(74, 222, 128) } else { Color32::from_rgb(22, 163, 74) };
        let warn = if dark { Color32::from_rgb(251, 146, 60) } else { Color32::from_rgb(217, 119, 6) };
        let bad = if dark { Color32::from_rgb(248, 113, 113) } else { Color32::from_rgb(220, 38, 38) };
        let alpha_soft = if dark { 42 } else { 24 };
        Self {
            panel: craft::ui::style::rgba_color(env.tokens.color.surface.panel),
            chrome: craft::ui::style::rgba_color(env.tokens.color.surface.chrome),
            border: craft::ui::style::rgba_color(env.tokens.color.line.divider),
            text: craft::ui::style::rgba_color(env.tokens.color.text.normal),
            muted: craft::ui::style::rgba_color(env.tokens.color.text.muted),
            accent,
            on_accent,
            accent_soft: Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), alpha_soft),
            hover: craft::ui::style::rgba_color(env.tokens.color.state.hover),
            ok,
            ok_soft: Color32::from_rgba_unmultiplied(ok.r(), ok.g(), ok.b(), alpha_soft),
            warn,
            warn_soft: Color32::from_rgba_unmultiplied(warn.r(), warn.g(), warn.b(), alpha_soft),
            bad,
            bad_soft: Color32::from_rgba_unmultiplied(bad.r(), bad.g(), bad.b(), alpha_soft),
        }
    }
}

pub(crate) fn card_frame(p: &ModernPalette) -> Frame {
    Frame::new().fill(p.panel).stroke(Stroke::new(1.0, p.border)).corner_radius(CornerRadius::same(8)).inner_margin(Margin::same(12))
}

pub(crate) fn primary_button(label: &str, enabled: bool, p: &ModernPalette) -> egui::Button<'static> {
    let fg = if enabled { p.on_accent } else { p.muted };
    let fill = if enabled { p.accent } else { p.hover };
    egui::Button::new(RichText::new(label.to_string()).small().strong().color(fg))
        .fill(fill)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(6))
}

pub(crate) fn subtle_button(label: &str, active: bool, p: &ModernPalette) -> egui::Button<'static> {
    let (fill, stroke, fg) =
        if active { (p.accent_soft, Stroke::new(1.0, p.accent), p.accent) } else { (p.panel, Stroke::new(1.0, p.border), p.text) };
    egui::Button::new(RichText::new(label.to_string()).small().color(fg)).fill(fill).stroke(stroke).corner_radius(CornerRadius::same(6))
}

pub(crate) fn friendly_provider_name(raw: &str) -> String {
    match raw {
        "" => "Default".to_string(),
        "claude_cli" => "Claude CLI".to_string(),
        "codex_cli" => "Codex CLI".to_string(),
        "copilot_cli" => "Copilot CLI".to_string(),
        other => other.replace('_', " "),
    }
}

pub(crate) fn show(app: &mut WordApp, ui: &mut Ui) {
    let p = ModernPalette::of(ui);
    if app.session.bilingual.is_none() {
        ui.add_space(6.0);
        card_frame(&p).show(ui, |ui| {
            ui.label(RichText::new("Bilingual Workspace").strong().color(p.text));
            ui.add_space(4.0);
            ui.label(RichText::new("Open a paired _EN / _KR contract or start side-by-side translation for this document.").small().color(p.muted));
            ui.add_space(10.0);
            if ui.add(primary_button("Initialize Bilingual Pair", true, &p)).clicked()
                && let Err(err) = app.run("bilingual.init", json!({}))
            {
                app.status(format!("Error: {err}"));
            }
        });
        return;
    }

    let mut actions: Vec<(&'static str, serde_json::Value)> = Vec::new();
    let mut open_settings = false;

    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        if let Some(state) = app.session.bilingual.as_ref() {
            let bui = &mut app.bilingual_ui;
            let counts = state.doc.counts();
            let job_info = active_job_info(state);
            let prov_label = friendly_provider_name(&state.active_provider);

            // Header row with Settings trigger (provider selection lives in Settings, not inline chips).
            ui.horizontal(|ui| {
                ui.label(RichText::new("Assistant").strong().size(15.0).color(p.text));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(subtle_button("Settings", false, &p)).on_hover_text(format!("AI Engine: {prov_label}")).clicked() {
                        open_settings = true;
                    }
                });
            });
            ui.add_space(8.0);

            // Live progress or dismissible result toast.
            if let Some((label, prov, done, total, secs)) = job_info {
                show_progress_card(ui, &p, &friendly_provider_name(prov), label, done, total, secs);
                ui.add_space(8.0);
            } else if let Some((msg, is_err)) = state.last_banner.as_ref() {
                show_banner_card(ui, &p, msg, *is_err, &mut actions);
                ui.add_space(8.0);
            }

            // Compact 4-stat overview grid.
            show_stats_row(ui, &p, &counts);
            ui.add_space(10.0);

            // Primary action strip.
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                if ui.add_enabled(job_info.is_none(), primary_button("Translate All", job_info.is_none(), &p)).clicked() {
                    actions.push(("bilingual.translate", json!({"all": true, "async": true})));
                }
                if ui.add_enabled(job_info.is_none(), subtle_button("Selection", false, &p)).clicked() {
                    actions.push(("bilingual.translateSelection", json!({"async": true})));
                }
                if ui.add(subtle_button("Save Pair", false, &p)).clicked() {
                    actions.push(("bilingual.savePair", json!({})));
                }
            });
            ui.add_space(4.0);
            ui.label(RichText::new(format!("Engine: {prov_label}")).small().color(p.muted));
            ui.add_space(10.0);

            // AI Edit card.
            show_ai_edit_section(bui, ui, &p, job_info.is_some(), &mut actions);

            // Pending AI Edits.
            let pending_count = state.doc.paragraphs.iter().filter(|para| para.status == ParaStatus::PendingEdit).count();
            if pending_count > 0 {
                ui.add_space(10.0);
                ui.label(RichText::new(format!("PENDING EDITS ({pending_count})")).small().strong().color(p.muted));
                ui.add_space(4.0);
                for para in state.doc.paragraphs.iter().filter(|para| para.status == ParaStatus::PendingEdit) {
                    show_pending_edit_card(ui, &p, para, &mut actions);
                    ui.add_space(6.0);
                }
            }

            // Glossary suggestions.
            if !state.pending_suggestions.is_empty() {
                ui.add_space(10.0);
                ui.label(RichText::new("SUGGESTED TERMS").small().strong().color(p.muted));
                ui.add_space(4.0);
                for sug in &state.pending_suggestions {
                    card_frame(&p).show(ui, |ui| {
                        ui.label(RichText::new(format!("\"{}\" → \"{}\"", sug.en, sug.ko)).small().strong().color(p.text));
                        ui.label(RichText::new(format!("Edited consistently {}x", sug.count)).small().color(p.muted));
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if ui.add(primary_button("Add", true, &p)).clicked() {
                                actions.push(("bilingual.glossaryAdd", json!({"en": sug.en, "ko": sug.ko, "scope": "document"})));
                            }
                            if ui.add(subtle_button("Ignore", false, &p)).clicked() {
                                actions.push(("bilingual.glossaryIgnore", json!({"en": sug.en, "ko": sug.ko})));
                            }
                        });
                    });
                    ui.add_space(6.0);
                }
            }

            ui.add_space(10.0);
            show_glossary_section(bui, ui, &p, &state.doc.doc_glossary, &state.global_glossary.entries, &mut actions);
        }
    });

    if open_settings {
        app.bilingual_ui.settings_open = true;
    }

    for (cmd, params) in actions {
        if let Err(err) = app.run(cmd, params) {
            app.status(format!("Error: {err}"));
        }
    }
}

/// Shared Translation & AI Settings body used in BOTH the modal dialog and `File › Options › Translation`.
pub(crate) fn show_settings_body(app: &mut WordApp, ui: &mut Ui) {
    let p = ModernPalette::of(ui);
    let Some(state) = app.session.bilingual.as_ref() else {
        card_frame(&p).show(ui, |ui| {
            ui.label(RichText::new("No bilingual pair is open.").strong().color(p.text));
            ui.add_space(4.0);
            ui.label(
                RichText::new("Open a paired _EN / _KR contract or initialize bilingual mode to configure AI engine settings.")
                    .small()
                    .color(p.muted),
            );
            ui.add_space(8.0);
            if ui.add(primary_button("Initialize Bilingual Pair", true, &p)).clicked()
                && let Err(err) = app.run("bilingual.init", json!({}))
            {
                app.status(format!("Error: {err}"));
            }
        });
        return;
    };

    let active_prov = state.active_provider.clone();
    let providers = state.available_providers.clone();
    let sync_scroll = state.sync_scroll;
    let sync_selection = state.sync_selection;
    let show_sent_ids = state.show_sent_ids;
    let internal_only = state.doc.internal_provider_only;

    let mut actions: Vec<(&'static str, serde_json::Value)> = Vec::new();

    // AI Engine card.
    card_frame(&p).show(ui, |ui| {
        ui.label(RichText::new("AI Translation Engine").strong().color(p.text));
        ui.label(RichText::new("Choose which configured provider handles translation and dual-language edits.").small().color(p.muted));
        ui.add_space(8.0);

        if providers.is_empty() {
            ui.label(RichText::new("No providers found in config.toml.").small().color(p.warn));
        } else {
            for prov in &providers {
                let is_sel = prov == &active_prov;
                let row_fill = if is_sel { p.accent_soft } else { Color32::TRANSPARENT };
                let row_stroke = if is_sel { Stroke::new(1.0, p.accent) } else { Stroke::new(1.0, p.border) };
                let resp = Frame::new()
                    .fill(row_fill)
                    .stroke(row_stroke)
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let dot_color = if is_sel { p.accent } else { p.border };
                            let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                            ui.painter().circle_filled(r.center(), 4.5, dot_color);
                            if is_sel {
                                ui.painter().circle_filled(r.center(), 2.0, p.on_accent);
                            }
                            ui.label(RichText::new(friendly_provider_name(prov)).small().strong().color(p.text));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let status = if is_sel { "Active" } else { prov.as_str() };
                                ui.label(RichText::new(status).small().color(if is_sel { p.accent } else { p.muted }));
                            });
                        });
                    })
                    .response
                    .interact(egui::Sense::click());
                if resp.clicked() && !is_sel {
                    actions.push(("bilingual.toggleView", json!({"active_provider": prov})));
                }
                ui.add_space(4.0);
            }
        }

        ui.add_space(4.0);
        let mut internal_val = internal_only;
        if ui.checkbox(&mut internal_val, RichText::new("Internal providers only (block external APIs)").small().color(p.text)).changed() {
            actions.push(("bilingual.toggleView", json!({"internal_provider_only": internal_val})));
        }
    });

    ui.add_space(10.0);

    // Workspace & Sync card.
    card_frame(&p).show(ui, |ui| {
        ui.label(RichText::new("Workspace & Sync").strong().color(p.text));
        ui.add_space(6.0);
        let mut s_scroll = sync_scroll;
        if ui.checkbox(&mut s_scroll, RichText::new("Sync scrolling between English and Korean").small().color(p.text)).changed() {
            actions.push(("bilingual.toggleView", json!({"sync_scroll": s_scroll})));
        }
        let mut s_sel = sync_selection;
        if ui.checkbox(&mut s_sel, RichText::new("Highlight aligned partner sentences").small().color(p.text)).changed() {
            actions.push(("bilingual.toggleView", json!({"sync_selection": s_sel})));
        }
        let mut s_ids = show_sent_ids;
        if ui.checkbox(&mut s_ids, RichText::new("Show sentence IDs in Cards view").small().color(p.text)).changed() {
            actions.push(("bilingual.toggleView", json!({"show_sent_ids": s_ids})));
        }
    });

    ui.add_space(10.0);

    // Cache card.
    card_frame(&p).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("Translation Cache").strong().color(p.text));
                ui.label(RichText::new("Stores hashes and results locally — never raw contract text.").small().color(p.muted));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(subtle_button("Clear Cache", false, &p)).clicked() {
                    actions.push(("bilingual.clearCache", json!({})));
                }
            });
        });
    });

    for (cmd, params) in actions {
        if let Err(err) = app.run(cmd, params) {
            app.status(format!("Error: {err}"));
        }
    }
}

/// Centered modal overlay for Translation & AI Settings opened from the Translate bar or Assistant.
pub(crate) fn show_settings_modal(app: &mut WordApp, ctx: &egui::Context) {
    if !app.bilingual_ui.settings_open {
        return;
    }
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        app.bilingual_ui.settings_open = false;
        return;
    }

    let mut open = app.bilingual_ui.settings_open;
    egui::Window::new("Translation Settings")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(420.0)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            ui.add_space(4.0);
            show_settings_body(app, ui);
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let p = ModernPalette::of(ui);
                if ui.add(primary_button("Done", true, &p)).clicked() {
                    app.bilingual_ui.settings_open = false;
                }
            });
        });
    if !open {
        app.bilingual_ui.settings_open = false;
    }
}

fn active_job_info(state: &wordcraft_engine::bilingual::BilingualState) -> Option<(&str, &str, usize, usize, f32)> {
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
        let _ = state;
        None
    }
}

fn show_stats_row(ui: &mut Ui, p: &ModernPalette, counts: &bilingual_core::StatusCounts) {
    let items = [
        ("Stale", counts.stale, if counts.stale > 0 { p.warn } else { p.muted }),
        ("Protected", counts.manual, p.text),
        ("Empty", counts.untranslated, if counts.untranslated > 0 { p.accent } else { p.muted }),
        ("Pending", counts.pending_edit, if counts.pending_edit > 0 { p.ok } else { p.muted }),
    ];
    let gap = 6.0;
    let w = ((ui.available_width() - gap * 3.0) * 0.25).max(52.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (label, value, col) in items {
            Frame::new()
                .fill(p.chrome)
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(Margin::symmetric(6, 6))
                .show(ui, |ui| {
                    ui.set_min_width(w - 14.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(value.to_string()).strong().size(15.0).color(col));
                        ui.label(RichText::new(label).size(10.5).color(p.muted));
                    });
                });
        }
    });
}

fn show_progress_card(ui: &mut Ui, p: &ModernPalette, prov: &str, label: &str, done: usize, total: usize, secs: f32) {
    Frame::new()
        .fill(p.accent_soft)
        .stroke(Stroke::new(1.0, p.accent))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{label} · {done}/{total}")).small().strong().color(p.text));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(format!("{prov} · {secs:.0}s")).small().color(p.muted));
                });
            });
            ui.add_space(4.0);
            let frac = if total > 0 { (done as f32 / total as f32).clamp(0.03, 1.0) } else { 0.35 };
            let (bar_rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 3.0), egui::Sense::hover());
            ui.painter().rect_filled(bar_rect, CornerRadius::same(2), p.border);
            let fill_rect = egui::Rect::from_min_size(bar_rect.min, egui::vec2(bar_rect.width() * frac, bar_rect.height()));
            ui.painter().rect_filled(fill_rect, CornerRadius::same(2), p.accent);
        });
}

fn show_banner_card(ui: &mut Ui, p: &ModernPalette, msg: &str, is_err: bool, actions: &mut Vec<(&'static str, serde_json::Value)>) {
    let (bg, border, fg) = if is_err { (p.bad_soft, p.bad, p.bad) } else { (p.ok_soft, p.ok, p.ok) };
    Frame::new().fill(bg).stroke(Stroke::new(1.0, border)).corner_radius(CornerRadius::same(8)).inner_margin(Margin::symmetric(10, 6)).show(
        ui,
        |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(msg).small().color(fg));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("×").clicked() {
                        actions.push(("bilingual.toggleView", json!({"dismiss_banner": true})));
                    }
                });
            });
        },
    );
}

fn show_ai_edit_section(
    bui: &mut BilingualUiState,
    ui: &mut Ui,
    p: &ModernPalette,
    busy: bool,
    actions: &mut Vec<(&'static str, serde_json::Value)>,
) {
    card_frame(p).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("AI Edit").strong().color(p.text));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let badge = match bui.selected_para {
                    Some(id) => format!("#{}", id.to_string().chars().take(6).collect::<String>()),
                    None => "No paragraph".to_string(),
                };
                ui.label(RichText::new(badge).small().color(p.muted));
            });
        });
        ui.add_space(6.0);
        ui.add(
            egui::TextEdit::multiline(&mut bui.ai_instruction)
                .desired_rows(2)
                .desired_width(f32::INFINITY)
                .hint_text("Describe an edit to apply to both EN and KR..."),
        );
        ui.add_space(6.0);
        let can_run = !busy && bui.selected_para.is_some() && !bui.ai_instruction.trim().is_empty();
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add_enabled(can_run, primary_button("Propose Edit", can_run, p)).clicked()
                && let Some(id) = bui.selected_para
            {
                let instr = bui.ai_instruction.trim().to_string();
                actions.push(("bilingual.edit", json!({"para_ids": [id.to_string()], "instruction": instr, "async": true})));
            }
        });
    });
}

fn show_pending_edit_card(ui: &mut Ui, p: &ModernPalette, para: &Paragraph, actions: &mut Vec<(&'static str, serde_json::Value)>) {
    let Some(edit) = para.pending_edit.as_ref() else {
        return;
    };
    let proposed_en = edit.en.iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join(" ");
    let proposed_ko = edit.ko.iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join(" ");
    card_frame(p).show(ui, |ui| {
        ui.label(RichText::new(&edit.instruction).small().italics().color(p.muted));
        ui.add_space(4.0);
        ui.label(RichText::new("EN").small().strong().color(p.accent));
        render_inline_diff(ui, &para.en.text, &proposed_en);
        ui.add_space(4.0);
        ui.label(RichText::new("KR").small().strong().color(p.accent));
        render_inline_diff(ui, &para.ko.text, &proposed_ko);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.add(primary_button("Apply to Both", true, p)).clicked() {
                actions.push(("bilingual.approveEdit", json!({"para_id": para.id.to_string()})));
            }
            if ui.add(subtle_button("Dismiss", false, p)).clicked() {
                actions.push(("bilingual.rejectEdit", json!({"para_id": para.id.to_string()})));
            }
        });
    });
}

pub(crate) fn render_inline_diff(ui: &mut Ui, old_text: &str, new_text: &str) {
    let p = ModernPalette::of(ui);
    let segments = diff_sentences(old_text, new_text);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for seg in segments {
            match seg {
                DiffSegment::Equal(t) => {
                    ui.label(RichText::new(t).small().color(p.text));
                }
                DiffSegment::Delete(t) => {
                    ui.label(RichText::new(t).small().strikethrough().color(p.bad));
                }
                DiffSegment::Insert(t) => {
                    ui.label(RichText::new(t).small().background_color(p.ok_soft).color(p.ok));
                }
            }
        }
    });
}

fn show_glossary_section(
    bui: &mut BilingualUiState,
    ui: &mut Ui,
    p: &ModernPalette,
    doc_entries: &[GlossaryEntry],
    global_entries: &[GlossaryEntry],
    actions: &mut Vec<(&'static str, serde_json::Value)>,
) {
    card_frame(p).show(ui, |ui| {
        let total = doc_entries.len() + global_entries.len();
        ui.horizontal(|ui| {
            ui.label(RichText::new("Glossary").strong().color(p.text));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(format!("{total} rules")).small().color(p.muted));
            });
        });
        ui.add_space(6.0);
        ui.columns(2, |cols| {
            cols[0].add(egui::TextEdit::singleline(&mut bui.glossary_en).desired_width(f32::INFINITY).hint_text("EN term"));
            cols[1].add(egui::TextEdit::singleline(&mut bui.glossary_ko).desired_width(f32::INFINITY).hint_text("KR term"));
        });
        ui.add_space(4.0);
        ui.add(egui::TextEdit::singleline(&mut bui.glossary_note).desired_width(f32::INFINITY).hint_text("Note (optional)"));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.checkbox(&mut bui.glossary_case_sensitive, RichText::new("Case").small().color(p.muted));
            ui.checkbox(&mut bui.glossary_global, RichText::new("Global").small().color(p.muted));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let can_add = !bui.glossary_en.trim().is_empty() && !bui.glossary_ko.trim().is_empty();
                if ui.add_enabled(can_add, primary_button("Add", can_add, p)).clicked() {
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
        });

        if total > 0 {
            ui.add_space(8.0);
            for entry in doc_entries.iter().chain(global_entries.iter()) {
                let (scope_tag, badge_bg, badge_fg) = match entry.scope {
                    Scope::Global => ("Global", p.accent_soft, p.accent),
                    Scope::Document => ("Doc", p.chrome, p.muted),
                };
                ui.horizontal_wrapped(|ui| {
                    Frame::new().fill(badge_bg).corner_radius(CornerRadius::same(4)).inner_margin(Margin::symmetric(5, 1)).show(ui, |ui| {
                        ui.label(RichText::new(scope_tag).size(10.0).color(badge_fg));
                    });
                    ui.label(RichText::new(format!("{} → {}", entry.en, entry.ko)).small().color(p.text));
                    if let Some(note) = entry.note.as_deref() {
                        ui.label(RichText::new(note).small().color(p.muted));
                    }
                });
                ui.add_space(2.0);
            }
        }
    });
}
