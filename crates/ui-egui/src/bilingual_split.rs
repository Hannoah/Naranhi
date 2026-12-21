//! Side-by-side EN / KR dual-page workspace view: active WordCraft canvas beside
//! the aligned partner page view without reflowing the original document layout.

use std::collections::BTreeSet;

use bilingual_core::{Lang, ParaId, ParaStatus, ParaWarning, Paragraph, Side};
use egui::{Color32, Frame, Margin, RichText, ScrollArea, Stroke, Ui};
use serde_json::json;
use wordcraft_engine::bilingual::active_para_selection;

use crate::WordApp;
use crate::bilingual_pane::{BilingualUiState, render_inline_diff};

struct SyncContext {
    partner_lang: Lang,
    show_sent_ids: bool,
    scroll_target_id: Option<ParaId>,
    highlighted_para_id: Option<ParaId>,
    highlighted_sids: BTreeSet<String>,
    word_fallback: bool,
    busy: bool,
}

/// Render the active WordCraft editor on the left and the aligned partner language page on the right.
pub(crate) fn show(app: &mut WordApp, ui: &mut Ui) {
    let Some(active_lang) = app.session.bilingual.as_ref().map(|st| st.active_lang) else {
        crate::canvas::show(app, ui);
        return;
    };
    let partner_lang = active_lang.other();
    let active_label = if active_lang == Lang::En { "English (Active Editor)" } else { "한국어 (Active Editor)" };
    let partner_label = if partner_lang == Lang::En { "English (Aligned Partner)" } else { "한국어 (Aligned Partner)" };

    let total_width = ui.available_width();
    let half_width = ((total_width - 12.0) * 0.5).max(220.0);
    let mut actions: Vec<(&'static str, serde_json::Value)> = Vec::new();

    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(egui::vec2(half_width, ui.available_height()), egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.label(RichText::new(active_label).strong().small());
            crate::canvas::show(app, ui);
        });
        ui.separator();
        ui.allocate_ui_with_layout(egui::vec2(half_width, ui.available_height()), egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(partner_label).strong().small());
                if ui.small_button("Switch Side (Ctrl+Tab)").clicked() {
                    actions.push(("bilingual.switchSide", json!({})));
                }
                if ui.small_button("Assistant").clicked() {
                    actions.push(("bilingual.assistantPane", json!({})));
                }
            });
            if let Some(st) = app.session.bilingual.as_ref() {
                let bui = &mut app.bilingual_ui;
                let active_sel = active_para_selection(&app.session.doc, &app.session.sel, st.active_lang);
                let busy = {
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        st.active_job.is_some()
                    }
                    #[cfg(target_arch = "wasm32")]
                    {
                        false
                    }
                };
                let mut scroll_target_id = None;
                let mut highlighted_para_id = None;
                let mut highlighted_sids = BTreeSet::new();
                let mut word_fallback = false;

                if let Some((idx, byte_range)) = active_sel
                    && let Some(para) = st.doc.paragraphs.get(idx)
                {
                    if st.sync_selection {
                        if bui.last_synced_para_idx != Some(idx) {
                            bui.selected_para = Some(para.id);
                        }
                        if let Some(res) = st.doc.selection_sync(para.id, active_lang, byte_range) {
                            highlighted_para_id = Some(para.id);
                            highlighted_sids = res.target_sids.into_iter().collect();
                            word_fallback = res.whole_sentence_fallback;
                        }
                    }
                    if st.sync_scroll && bui.last_synced_para_idx != Some(idx) {
                        scroll_target_id = Some(para.id);
                    }
                    bui.last_synced_para_idx = Some(idx);
                }

                let sync_ctx = SyncContext {
                    partner_lang,
                    show_sent_ids: st.show_sent_ids,
                    scroll_target_id,
                    highlighted_para_id,
                    highlighted_sids,
                    word_fallback,
                    busy,
                };
                show_partner_sheet(bui, ui, &sync_ctx, &st.doc.paragraphs, &mut actions);
            }
        });
    });

    for (cmd, params) in actions {
        if let Err(err) = app.run(cmd, params) {
            app.status(format!("Error: {err}"));
        }
    }
}

fn show_partner_sheet(
    bui: &mut BilingualUiState,
    ui: &mut Ui,
    sync_ctx: &SyncContext,
    paragraphs: &[Paragraph],
    actions: &mut Vec<(&'static str, serde_json::Value)>,
) {
    let desk_bg = Color32::from_rgb(236, 238, 242);
    let page_bg = Color32::WHITE;
    Frame::new().fill(desk_bg).inner_margin(Margin::same(12)).show(ui, |ui| {
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            Frame::new().fill(page_bg).stroke(Stroke::new(1.0, Color32::from_rgb(210, 214, 220))).inner_margin(Margin::same(24)).show(ui, |ui| {
                ui.set_min_width((ui.available_width() - 8.0).max(160.0));
                for para in paragraphs {
                    show_partner_para(bui, ui, para, sync_ctx, actions);
                    ui.add_space(6.0);
                }
            });
        });
    });
}

fn show_partner_para(
    bui: &mut BilingualUiState,
    ui: &mut Ui,
    para: &Paragraph,
    sync_ctx: &SyncContext,
    actions: &mut Vec<(&'static str, serde_json::Value)>,
) {
    let selected = bui.selected_para == Some(para.id);
    let bg = if selected { Color32::from_rgb(224, 238, 255) } else { Color32::TRANSPARENT };
    let border = match para.status {
        ParaStatus::Stale(_) => Stroke::new(1.0, Color32::from_rgb(234, 88, 12)),
        ParaStatus::Manual => Stroke::new(1.0, Color32::from_rgb(126, 34, 206)),
        ParaStatus::PendingEdit => Stroke::new(1.0, Color32::from_rgb(22, 163, 74)),
        _ => Stroke::NONE,
    };

    let frame_resp = Frame::new().fill(bg).stroke(border).inner_margin(Margin::symmetric(6, 4)).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            match para.status {
                ParaStatus::Stale(_) => {
                    ui.label(RichText::new("Source changed").small().color(Color32::from_rgb(194, 65, 12)));
                    if ui.add_enabled(!sync_ctx.busy, egui::Button::new("Retranslate").small()).clicked() {
                        actions.push(("bilingual.translate", json!({"para_ids": [para.id.to_string()], "async": true})));
                    }
                }
                ParaStatus::Manual => {
                    ui.label(RichText::new("Protected").small().color(Color32::from_rgb(126, 34, 206)));
                }
                ParaStatus::PendingEdit => {
                    ui.label(RichText::new("AI Edit Pending").small().color(Color32::from_rgb(22, 101, 52)));
                    if ui.small_button("Apply").clicked() {
                        actions.push(("bilingual.approveEdit", json!({"para_id": para.id.to_string()})));
                    }
                    if ui.small_button("Cancel").clicked() {
                        actions.push(("bilingual.rejectEdit", json!({"para_id": para.id.to_string()})));
                    }
                }
                ParaStatus::Untranslated => {
                    ui.label(RichText::new("Untranslated").small().color(Color32::GRAY));
                }
                ParaStatus::Synced if para.reviewed => {
                    ui.label(RichText::new("Reviewed").small().color(Color32::from_rgb(22, 101, 52)));
                }
                ParaStatus::Synced => {}
            }
            for warn in &para.warnings {
                let msg = match warn {
                    ParaWarning::NumberMismatch { .. } => "Number mismatch",
                    ParaWarning::MissingGlossaryTerm { .. } => "Glossary warning",
                    ParaWarning::TranslationError(_) => "Translation error",
                };
                ui.label(RichText::new(msg).small().color(Color32::from_rgb(185, 28, 28)));
            }
        });

        let side = para.side(sync_ctx.partner_lang);
        let is_editing = bui.editing_para == Some(para.id);
        if is_editing {
            ui.add(egui::TextEdit::multiline(&mut bui.edit_buffer).desired_rows(2).desired_width(f32::INFINITY));
            ui.horizontal(|ui| {
                if ui.small_button("Save").clicked() {
                    let txt = bui.edit_buffer.clone();
                    actions.push(("bilingual.setText", json!({"para_id": para.id.to_string(), "lang": sync_ctx.partner_lang.code(), "text": txt})));
                    bui.editing_para = None;
                }
                if ui.small_button("Cancel").clicked() {
                    bui.editing_para = None;
                }
            });
        } else if para.status == ParaStatus::PendingEdit
            && let Some(edit) = para.pending_edit.as_ref()
        {
            let proposed = match sync_ctx.partner_lang {
                Lang::En => edit.en.iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join(" "),
                Lang::Ko => edit.ko.iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join(" "),
            };
            render_inline_diff(ui, &side.text, &proposed);
        } else {
            let text_color = match para.status {
                ParaStatus::Stale(_) => Color32::from_rgb(120, 120, 128),
                ParaStatus::Untranslated => Color32::from_rgb(156, 163, 175),
                _ => Color32::from_rgb(30, 30, 34),
            };
            if side.text.is_empty() && side.prefix.is_empty() {
                let resp = ui.add(
                    egui::Label::new(RichText::new("Not translated yet — double-click to edit or click Translate All.").color(text_color))
                        .sense(egui::Sense::click()),
                );
                handle_para_clicks(bui, &resp, para.id, side);
            } else {
                let para_highlighted = sync_ctx.highlighted_para_id == Some(para.id);
                let resp = ui
                    .horizontal_wrapped(|ui| {
                        if !side.prefix.is_empty() {
                            ui.label(RichText::new(&side.prefix).color(text_color).strong());
                        }
                        for sent in &side.sentences {
                            let is_hl = para_highlighted && sync_ctx.highlighted_sids.contains(&sent.id);
                            let mut rich = if sync_ctx.show_sent_ids {
                                RichText::new(format!("[{}] {}", sent.id, sent.text)).color(text_color)
                            } else {
                                RichText::new(&sent.text).color(text_color)
                            };
                            if is_hl {
                                let hl_bg = if sync_ctx.word_fallback { Color32::from_rgb(232, 242, 255) } else { Color32::from_rgb(191, 219, 254) };
                                rich = rich.background_color(hl_bg);
                            }
                            ui.label(rich);
                        }
                    })
                    .response
                    .interact(egui::Sense::click());
                handle_para_clicks(bui, &resp, para.id, side);
            }
        }
    });

    if sync_ctx.scroll_target_id == Some(para.id) {
        frame_resp.response.scroll_to_me(Some(egui::Align::Center));
    }
}

fn handle_para_clicks(bui: &mut BilingualUiState, resp: &egui::Response, para_id: ParaId, side: &Side) {
    if resp.clicked() {
        bui.selected_para = Some(para_id);
    }
    if resp.double_clicked() {
        bui.selected_para = Some(para_id);
        bui.editing_para = Some(para_id);
        bui.edit_buffer = side.full_text();
    }
}
