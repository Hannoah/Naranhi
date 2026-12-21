//! Side-by-side EN / KR dual-page workspace view: active WordCraft canvas beside
//! the aligned partner page view without reflowing the original document layout.

use std::collections::BTreeSet;

use bilingual_core::{Lang, ParaId, ParaStatus, ParaWarning, Paragraph, Side};
use egui::{Color32, CornerRadius, Frame, Margin, RichText, ScrollArea, Stroke, Ui};
use serde_json::json;
use wordcraft_engine::bilingual::{BilingualState, active_para_selection};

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
            ui.horizontal(|ui| {
                ui.label(RichText::new(active_label).strong().small());
            });
            crate::canvas::show(app, ui);
        });
        ui.separator();
        ui.allocate_ui_with_layout(egui::vec2(half_width, ui.available_height()), egui::Layout::top_down(egui::Align::LEFT), |ui| {
            let left_scroll_y = app.canvas.view.offset.1;
            let left_zoom = app.canvas.view.zoom;
            let left_total_pt_h: f32 = if app.session.bilingual.as_ref().is_some_and(|s| s.sync_scroll) {
                app.session.layout().pages.iter().map(|p| p.h + 16.0).sum()
            } else {
                0.0
            };
            if let Some(st) = app.session.bilingual.as_ref() {
                let active_sel = active_para_selection(&app.session.doc, &app.session.sel, active_lang);
                let busy = is_job_busy(st);
                let bui = &mut app.bilingual_ui;
                show_partner_toolbar(ui, partner_label, st, bui, busy, &mut actions);
                show_live_banner(ui, st, &mut actions);

                if bui.partner_card_mode {
                    let sync_ctx = build_sync_context(active_sel, st, bui, active_lang, partner_lang, busy);
                    show_partner_sheet(bui, ui, &sync_ctx, &st.doc.paragraphs, &mut actions);
                } else {
                    let left_scroll_ratio = compute_left_scroll_ratio(st.sync_scroll, left_scroll_y, left_zoom, left_total_pt_h, bui);
                    show_partner_word_pages(ui, st, bui, left_scroll_ratio, &mut actions);
                }
            }
        });
    });

    for (cmd, params) in actions {
        if let Err(err) = app.run(cmd, params) {
            app.status(format!("Error: {err}"));
        }
    }
}

fn is_job_busy(st: &BilingualState) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        st.active_job.is_some()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = st;
        false
    }
}

fn build_sync_context(
    active_sel: Option<(usize, std::ops::Range<usize>)>,
    st: &BilingualState,
    bui: &mut BilingualUiState,
    active_lang: Lang,
    partner_lang: Lang,
    busy: bool,
) -> SyncContext {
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

    SyncContext { partner_lang, show_sent_ids: st.show_sent_ids, scroll_target_id, highlighted_para_id, highlighted_sids, word_fallback, busy }
}

fn show_partner_toolbar(
    ui: &mut Ui,
    partner_label: &str,
    st: &BilingualState,
    bui: &mut BilingualUiState,
    busy: bool,
    actions: &mut Vec<(&'static str, serde_json::Value)>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(partner_label).strong().small());
        if ui.selectable_label(!bui.partner_card_mode, RichText::new("Page").small()).clicked() {
            bui.partner_card_mode = false;
        }
        if ui.selectable_label(bui.partner_card_mode, RichText::new("Cards").small()).clicked() {
            bui.partner_card_mode = true;
        }
        if ui.add_enabled(!busy, egui::Button::new(RichText::new("Translate All").small())).clicked() {
            actions.push(("bilingual.translate", json!({"all": true, "async": true})));
        }
        if ui.small_button("Switch Side (Ctrl+Tab)").clicked() {
            actions.push(("bilingual.switchSide", json!({})));
        }
        if ui.small_button("Assistant").clicked() {
            actions.push(("bilingual.assistantPane", json!({})));
        }
        for prov in &st.available_providers {
            if ui.selectable_label(prov == &st.active_provider, RichText::new(prov).small()).clicked() {
                actions.push(("bilingual.toggleView", json!({"active_provider": prov})));
            }
        }
    });
}

fn compute_left_scroll_ratio(sync_scroll: bool, cur_y: f64, zoom: f64, total_pt_h: f32, bui: &mut BilingualUiState) -> Option<f32> {
    if !sync_scroll {
        return None;
    }
    if (cur_y - bui.last_left_scroll_y).abs() < 0.5 {
        return None;
    }
    bui.last_left_scroll_y = cur_y;
    let total_px = f64::from(total_pt_h) * zoom.max(0.1);
    if total_px <= 1.0 {
        return Some(0.0);
    }
    Some((cur_y / total_px).clamp(0.0, 1.0) as f32)
}

fn show_partner_word_pages(
    ui: &mut Ui,
    st: &BilingualState,
    bui: &mut BilingualUiState,
    left_scroll_ratio: Option<f32>,
    actions: &mut Vec<(&'static str, serde_json::Value)>,
) {
    let dark = ui.visuals().dark_mode;
    let desk_bg = if dark { Color32::from_rgb(30, 32, 38) } else { Color32::from_rgb(232, 235, 240) };
    let border_col = if dark { Color32::from_rgb(64, 68, 78) } else { Color32::from_rgb(198, 203, 212) };

    Frame::new().fill(desk_bg).inner_margin(Margin::symmetric(8, 12)).show(ui, |ui| {
        let avail_w = ui.available_width();
        bui.partner_pages.ensure(ui.ctx(), &st.partner_doc, st.partner_rev, avail_w);
        let page_count = bui.partner_pages.textures.len();
        let est_total_h: f32 = bui.partner_pages.textures.iter().map(|(_, sz)| sz.y + 32.0).sum();
        let scrollable_h = (est_total_h - ui.available_height()).max(0.0);
        let mut scroll = ScrollArea::vertical().auto_shrink([false, false]);
        if let Some(ratio) = left_scroll_ratio {
            scroll = scroll.vertical_scroll_offset(ratio * scrollable_h);
        }
        scroll.show(ui, |ui| {
            ui.vertical_centered(|ui| {
                for (idx, (tex, size)) in bui.partner_pages.textures.iter().enumerate() {
                    Frame::new()
                        .fill(Color32::WHITE)
                        .stroke(Stroke::new(1.0, border_col))
                        .shadow(egui::Shadow { offset: [0, 2], blur: 8, spread: 0, color: Color32::from_black_alpha(if dark { 90 } else { 32 }) })
                        .show(ui, |ui| {
                            let img = egui::Image::from_texture((tex.id(), *size)).sense(egui::Sense::click());
                            if ui.add(img).on_hover_text("Double-click to edit this side").double_clicked() {
                                actions.push(("bilingual.switchSide", json!({})));
                            }
                        });
                    ui.label(RichText::new(format!("Page {} / {page_count}", idx + 1)).small().color(Color32::GRAY));
                    ui.add_space(12.0);
                }
            });
        });
    });
}

fn show_live_banner(ui: &mut Ui, st: &BilingualState, actions: &mut Vec<(&'static str, serde_json::Value)>) {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(job) = st.active_job.as_ref() {
        let done = job.progress.completed.load(std::sync::atomic::Ordering::Relaxed);
        let total = job.progress.total;
        let secs = job.progress.started_at.elapsed().as_secs_f32();
        let prov = &job.progress.provider;
        Frame::new()
            .fill(Color32::from_rgb(239, 246, 255))
            .stroke(Stroke::new(1.0, Color32::from_rgb(147, 197, 253)))
            .corner_radius(CornerRadius::same(4))
            .inner_margin(Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(14.0));
                    ui.label(RichText::new(format!("{prov} · {} ({done}/{total}) · {secs:.1}s", job.label)).small().strong());
                });
                let frac = if total > 0 { (done as f32 / total as f32).clamp(0.05, 1.0) } else { 0.5 };
                ui.add(egui::ProgressBar::new(frac).animate(true).desired_height(5.0));
            });
        ui.add_space(4.0);
        return;
    }

    if let Some((msg, is_err)) = st.last_banner.as_ref() {
        let (bg, border, fg) = if *is_err {
            (Color32::from_rgb(254, 242, 242), Color32::from_rgb(252, 165, 165), Color32::from_rgb(185, 28, 28))
        } else {
            (Color32::from_rgb(236, 253, 245), Color32::from_rgb(110, 231, 183), Color32::from_rgb(6, 95, 70))
        };
        Frame::new().fill(bg).stroke(Stroke::new(1.0, border)).corner_radius(CornerRadius::same(4)).inner_margin(Margin::symmetric(10, 5)).show(
            ui,
            |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(msg).small().color(fg));
                    if ui.small_button("×").clicked() {
                        actions.push(("bilingual.toggleView", json!({"dismiss_banner": true})));
                    }
                });
            },
        );
        ui.add_space(4.0);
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
    let is_hovered = ui.rect_contains_pointer(ui.available_rect_before_wrap().with_max_y(ui.cursor().top() + 80.0));
    let bg = if selected {
        Color32::from_rgb(232, 242, 255)
    } else if is_hovered {
        Color32::from_rgb(248, 250, 252)
    } else {
        Color32::TRANSPARENT
    };
    let accent = match para.status {
        ParaStatus::Stale(_) => Color32::from_rgb(234, 88, 12),
        ParaStatus::Manual => Color32::from_rgb(126, 34, 206),
        ParaStatus::PendingEdit => Color32::from_rgb(22, 163, 74),
        ParaStatus::Untranslated => Color32::from_rgb(203, 213, 225),
        ParaStatus::Synced if selected => Color32::from_rgb(59, 130, 246),
        ParaStatus::Synced => Color32::TRANSPARENT,
    };

    let frame_resp = Frame::new()
        .fill(bg)
        .stroke(if selected { Stroke::new(1.0, Color32::from_rgb(147, 197, 253)) } else { Stroke::NONE })
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin::symmetric(8, 5))
        .show(ui, |ui| {
            show_para_header(bui, ui, para, selected || is_hovered, sync_ctx, actions);
            show_para_body(bui, ui, para, sync_ctx, actions);
        });

    if accent != Color32::TRANSPARENT {
        let r = frame_resp.response.rect;
        let bar = egui::Rect::from_min_max(r.left_top(), egui::pos2(r.left() + 3.0, r.bottom()));
        ui.painter().rect_filled(bar, CornerRadius::same(2), accent);
    }

    if sync_ctx.scroll_target_id == Some(para.id) {
        frame_resp.response.scroll_to_me(Some(egui::Align::Center));
    }
}

fn show_para_header(
    bui: &mut BilingualUiState,
    ui: &mut Ui,
    para: &Paragraph,
    show_quick_actions: bool,
    sync_ctx: &SyncContext,
    actions: &mut Vec<(&'static str, serde_json::Value)>,
) {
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
                ParaWarning::TranslationError(e) => e.as_str(),
            };
            ui.label(RichText::new(msg).small().color(Color32::from_rgb(185, 28, 28)));
        }

        if show_quick_actions && bui.editing_para != Some(para.id) {
            let side = para.side(sync_ctx.partner_lang);
            if ui.small_button("Edit").clicked() {
                bui.selected_para = Some(para.id);
                bui.editing_para = Some(para.id);
                bui.edit_buffer = side.full_text();
            }
            if matches!(para.status, ParaStatus::Untranslated | ParaStatus::Synced | ParaStatus::Manual)
                && ui.add_enabled(!sync_ctx.busy, egui::Button::new("Translate").small()).clicked()
            {
                actions.push(("bilingual.translate", json!({"para_ids": [para.id.to_string()], "async": true})));
            }
            if matches!(para.status, ParaStatus::Synced | ParaStatus::Manual) && !para.reviewed && ui.small_button("Review ✓").clicked() {
                actions.push(("bilingual.markReviewed", json!({"para_id": para.id.to_string()})));
            }
            if ui.small_button("AI Edit").clicked() {
                bui.selected_para = Some(para.id);
                actions.push(("bilingual.assistantPane", json!({"value": true})));
            }
        }
    });
}

fn show_para_body(
    bui: &mut BilingualUiState,
    ui: &mut Ui,
    para: &Paragraph,
    sync_ctx: &SyncContext,
    actions: &mut Vec<(&'static str, serde_json::Value)>,
) {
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
                egui::Label::new(RichText::new("Not translated yet — click Translate or double-click to edit.").color(text_color))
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
