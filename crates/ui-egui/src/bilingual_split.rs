//! Side-by-side EN / KR dual-page workspace view: active WordCraft canvas beside
//! the aligned partner page view without reflowing the original document layout.

use std::collections::BTreeSet;

use bilingual_core::{Lang, ParaId, ParaStatus, ParaWarning, Paragraph, Side, extract_prefix};
use egui::{Color32, CornerRadius, Frame, Margin, RichText, ScrollArea, Stroke, Ui};
use serde_json::json;
use wordcraft_doc::{Document, Pos, StoryRef};
use wordcraft_engine::Selection;
use wordcraft_engine::bilingual::{BilingualState, active_para_range, active_para_selection, para_path_at};
use wordcraft_layout::DocLayout;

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

struct PartnerViewStyle {
    desk_bg: Color32,
    page_bg: Color32,
    border_col: Color32,
    highlight_fill: Color32,
    text_primary: Color32,
    text_muted: Color32,
    selected_bg: Color32,
    selected_stroke: Color32,
    hover_bg: Color32,
    dark: bool,
}

/// Render the active WordCraft editor on the left and the aligned partner language page on the right.
pub(crate) fn show(app: &mut WordApp, ui: &mut Ui) {
    let Some(active_lang) = app.session.bilingual.as_ref().map(|st| st.active_lang) else {
        crate::canvas::show(app, ui);
        return;
    };
    let partner_lang = active_lang.other();
    let active_title = if active_lang == Lang::En { "English" } else { "한국어" };
    let partner_title = if partner_lang == Lang::En { "English" } else { "한국어" };

    let mut actions: Vec<(&'static str, serde_json::Value)> = Vec::new();
    if let Some(st) = app.session.bilingual.as_ref() {
        let busy = is_job_busy(st);
        show_shared_toolbar(ui, st, &mut app.bilingual_ui, busy, &mut actions);
        show_live_banner(ui, st, &mut actions);
        ui.separator();
    }

    let total_width = ui.available_width();
    let half_width = ((total_width - 12.0) * 0.5).max(220.0);
    let page_scale = app
        .canvas
        .shown
        .pages
        .first()
        .map(|p| p.scale as f32)
        .unwrap_or_else(|| (app.canvas.view.zoom as f32).clamp(0.1, 5.0) * crate::canvas::PX_PER_PT);
    let left_scroll_y = app.canvas.view.offset.1;
    let left_total_h = match (app.canvas.shown.laid.first(), app.canvas.shown.laid.last()) {
        (Some(first), Some(last)) => (last.bottom() - first.top()).max(0.0),
        _ => 0.0,
    };
    let left_view_h = app.canvas.shown.view.height().max(1.0);
    let left_max_scroll = (left_total_h - left_view_h).max(0.0);
    let left_scroll_ratio = if left_max_scroll > 0.0 { (left_scroll_y as f32 / left_max_scroll).clamp(0.0, 1.0) } else { 0.0 };
    let env = craft::ui::runtime::env::Env::of(ui);
    let accent_rgb = craft::ui::style::rgba_color(env.tokens.color.accent.solid);
    let dark = ui.visuals().dark_mode;
    let style = PartnerViewStyle {
        desk_bg: craft::ui::style::rgba_color(env.tokens.color.surface.chrome),
        page_bg: craft::ui::style::rgba_color(env.tokens.color.surface.panel),
        border_col: craft::ui::style::rgba_color(env.tokens.color.line.divider),
        highlight_fill: {
            let alpha = if app.session.sel.is_collapsed() { 28 } else { 72 };
            Color32::from_rgba_unmultiplied(accent_rgb.r(), accent_rgb.g(), accent_rgb.b(), alpha)
        },
        text_primary: craft::ui::style::rgba_color(env.tokens.color.text.normal),
        text_muted: craft::ui::style::rgba_color(env.tokens.color.text.muted),
        selected_bg: Color32::from_rgba_unmultiplied(accent_rgb.r(), accent_rgb.g(), accent_rgb.b(), if dark { 48 } else { 28 }),
        selected_stroke: Color32::from_rgba_unmultiplied(accent_rgb.r(), accent_rgb.g(), accent_rgb.b(), 140),
        hover_bg: craft::ui::style::rgba_color(env.tokens.color.state.hover),
        dark,
    };

    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(egui::vec2(half_width, ui.available_height()), egui::Layout::top_down(egui::Align::LEFT), |ui| {
            show_pane_header(ui, active_title, "Active");
            crate::canvas::show(app, ui);
        });
        ui.separator();
        ui.allocate_ui_with_layout(egui::vec2(half_width, ui.available_height()), egui::Layout::top_down(egui::Align::LEFT), |ui| {
            show_pane_header(ui, partner_title, "Partner");
            if let Some(st) = app.session.bilingual.as_ref() {
                let active_sel = active_para_selection(&app.session.doc, &app.session.sel, active_lang);
                let busy = is_job_busy(st);
                let bui = &mut app.bilingual_ui;
                if bui.partner_card_mode {
                    let sync_ctx = build_sync_context(active_sel, st, bui, active_lang, partner_lang, busy);
                    show_partner_sheet(bui, ui, &sync_ctx, &st.doc.paragraphs, &style, &mut actions);
                } else {
                    bui.partner_pages.ensure(ui.ctx(), &st.partner_doc, st.partner_rev, page_scale);
                    let sel_rects = bui
                        .partner_pages
                        .layout
                        .as_deref()
                        .map(|layout| compute_partner_selection_rects(&app.session.doc, &app.session.sel, active_lang, st, layout))
                        .unwrap_or_default();
                    let scroll_ratio = next_partner_scroll_ratio(st.sync_scroll, left_scroll_y, left_scroll_ratio, bui);
                    show_partner_word_pages(ui, bui, page_scale, scroll_ratio, &sel_rects, &style, &mut actions);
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

fn show_pane_header(ui: &mut Ui, title: &str, role: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).strong().small());
        ui.label(RichText::new(role).small().weak());
    });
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

fn show_shared_toolbar(
    ui: &mut Ui,
    st: &BilingualState,
    bui: &mut BilingualUiState,
    busy: bool,
    actions: &mut Vec<(&'static str, serde_json::Value)>,
) {
    ui.horizontal_wrapped(|ui| {
        if ui.selectable_label(!bui.partner_card_mode, RichText::new("Page").small()).clicked() {
            bui.partner_card_mode = false;
        }
        if ui.selectable_label(bui.partner_card_mode, RichText::new("Cards").small()).clicked() {
            bui.partner_card_mode = true;
        }
        ui.separator();
        if ui.add_enabled(!busy, egui::Button::new(RichText::new("Translate All").small())).clicked() {
            actions.push(("bilingual.translate", json!({"all": true, "async": true})));
        }
        if ui.add_enabled(!busy, egui::Button::new(RichText::new("Translate Selection").small())).clicked() {
            actions.push(("bilingual.translateSelection", json!({"async": true})));
        }
        if ui.small_button("Switch Side (Ctrl+Tab)").clicked() {
            actions.push(("bilingual.switchSide", json!({})));
        }
        if ui.small_button("Assistant").clicked() {
            actions.push(("bilingual.assistantPane", json!({})));
        }
        if !st.available_providers.is_empty() {
            ui.separator();
            for prov in &st.available_providers {
                if ui.selectable_label(prov == &st.active_provider, RichText::new(prov).small()).clicked() {
                    actions.push(("bilingual.toggleView", json!({"active_provider": prov})));
                }
            }
        }
    });
}

fn next_partner_scroll_ratio(sync_scroll: bool, cur_y: f64, ratio: f32, bui: &mut BilingualUiState) -> Option<f32> {
    if !sync_scroll || (cur_y - bui.last_left_scroll_y).abs() < 0.5 {
        return None;
    }
    bui.last_left_scroll_y = cur_y;
    Some(ratio.clamp(0.0, 1.0))
}

fn compute_partner_selection_rects(
    active_doc: &Document,
    sel: &Selection,
    active_lang: Lang,
    st: &BilingualState,
    partner_layout: &DocLayout,
) -> Vec<(usize, wordcraft_geom::Rect)> {
    if !st.sync_selection {
        return Vec::new();
    }
    let Some((start_idx, end_idx)) = active_para_range(active_doc, sel) else {
        return Vec::new();
    };
    if start_idx == end_idx {
        let Some((path, para_len)) = para_path_at(&st.partner_doc, start_idx) else {
            return Vec::new();
        };
        let (off_a, off_b) = partner_sentence_offsets(active_doc, sel, active_lang, st, start_idx, para_len);
        let a = Pos::new(StoryRef::Body, path.clone(), off_a);
        let b = Pos::new(StoryRef::Body, path, off_b);
        return partner_layout.selection_rects(&st.partner_doc, &a, &b, 0);
    }
    let Some((start_path, _)) = para_path_at(&st.partner_doc, start_idx) else {
        return Vec::new();
    };
    let Some((end_path, end_len)) = para_path_at(&st.partner_doc, end_idx) else {
        return Vec::new();
    };
    let a = Pos::new(StoryRef::Body, start_path, 0);
    let b = Pos::new(StoryRef::Body, end_path, end_len);
    partner_layout.selection_rects(&st.partner_doc, &a, &b, 0)
}

fn partner_sentence_offsets(
    active_doc: &Document,
    sel: &Selection,
    active_lang: Lang,
    st: &BilingualState,
    para_idx: usize,
    para_len: usize,
) -> (usize, usize) {
    let Some((_, byte_range)) = active_para_selection(active_doc, sel, active_lang) else {
        return (0, para_len);
    };
    let Some(para) = st.doc.paragraphs.get(para_idx) else {
        return (0, para_len);
    };
    let Some(sync) = st.doc.selection_sync(para.id, active_lang, byte_range) else {
        return (0, para_len);
    };
    if sync.target_sids.is_empty() {
        return (0, para_len);
    }
    let partner_lang = active_lang.other();
    let partner_side = para.side(partner_lang);
    let full = partner_side.full_text();
    let (prefix, _) = extract_prefix(&full, partner_lang);
    let mut search_from = prefix.len().min(para_len);
    let mut span: Option<(usize, usize)> = None;
    for sent in &partner_side.sentences {
        let Some(rel) = full[search_from..].find(&sent.text) else {
            continue;
        };
        let s_start = search_from + rel;
        let s_end = (s_start + sent.text.len()).min(para_len);
        search_from = s_end;
        if sync.target_sids.iter().any(|sid| sid == &sent.id) {
            span = Some(match span {
                Some((a, _)) => (a, s_end),
                None => (s_start, s_end),
            });
        }
    }
    span.unwrap_or((0, para_len))
}

fn show_partner_word_pages(
    ui: &mut Ui,
    bui: &BilingualUiState,
    page_scale: f32,
    scroll_ratio: Option<f32>,
    sel_rects: &[(usize, wordcraft_geom::Rect)],
    style: &PartnerViewStyle,
    actions: &mut Vec<(&'static str, serde_json::Value)>,
) {
    Frame::new().fill(style.desk_bg).inner_margin(Margin::symmetric(8, 12)).show(ui, |ui| {
        let est_total_h: f32 = bui.partner_pages.textures.iter().map(|(_, sz)| sz.y + 16.0).sum();
        let scrollable_h = (est_total_h - ui.available_height()).max(0.0);
        let mut scroll = ScrollArea::both().auto_shrink([false, false]);
        if let Some(ratio) = scroll_ratio {
            scroll = scroll.vertical_scroll_offset((ratio * scrollable_h).clamp(0.0, scrollable_h));
        }
        scroll.show(ui, |ui| {
            ui.vertical_centered(|ui| {
                for (idx, (tex, size)) in bui.partner_pages.textures.iter().enumerate() {
                    let page_resp = Frame::new()
                        .fill(Color32::WHITE)
                        .stroke(Stroke::new(1.0, style.border_col))
                        .shadow(egui::Shadow {
                            offset: [0, 2],
                            blur: 8,
                            spread: 0,
                            color: Color32::from_black_alpha(if style.dark { 90 } else { 32 }),
                        })
                        .show(ui, |ui| {
                            let img = egui::Image::from_texture((tex.id(), *size)).sense(egui::Sense::click());
                            let resp = ui.add(img).on_hover_text("Double-click to edit this side");
                            if resp.double_clicked() {
                                actions.push(("bilingual.switchSide", json!({})));
                            }
                            resp
                        })
                        .inner;
                    paint_partner_selection(ui, page_resp.rect.min, page_scale, idx, sel_rects, style.highlight_fill);
                    ui.add_space(16.0);
                }
            });
        });
    });
}

fn paint_partner_selection(
    ui: &Ui,
    origin: egui::Pos2,
    page_scale: f32,
    page_idx: usize,
    sel_rects: &[(usize, wordcraft_geom::Rect)],
    fill: Color32,
) {
    let painter = ui.painter();
    for (p_idx, r) in sel_rects {
        if *p_idx != page_idx {
            continue;
        }
        let min = origin + egui::vec2(r.x * page_scale, r.y * page_scale);
        let max = origin + egui::vec2((r.x + r.w) * page_scale, (r.y + r.h) * page_scale);
        painter.rect_filled(egui::Rect::from_min_max(min, max), 1.0, fill);
    }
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
    style: &PartnerViewStyle,
    actions: &mut Vec<(&'static str, serde_json::Value)>,
) {
    Frame::new().fill(style.desk_bg).inner_margin(Margin::same(12)).show(ui, |ui| {
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            Frame::new().fill(style.page_bg).stroke(Stroke::new(1.0, style.border_col)).inner_margin(Margin::same(24)).show(ui, |ui| {
                ui.set_min_width((ui.available_width() - 8.0).max(160.0));
                for para in paragraphs {
                    show_partner_para(bui, ui, para, sync_ctx, style, actions);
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
    style: &PartnerViewStyle,
    actions: &mut Vec<(&'static str, serde_json::Value)>,
) {
    let selected = bui.selected_para == Some(para.id);
    let is_hovered = ui.rect_contains_pointer(ui.available_rect_before_wrap().with_max_y(ui.cursor().top() + 80.0));
    let bg = if selected {
        style.selected_bg
    } else if is_hovered {
        style.hover_bg
    } else {
        Color32::TRANSPARENT
    };
    let accent = match para.status {
        ParaStatus::Stale(_) => Color32::from_rgb(234, 88, 12),
        ParaStatus::Manual => Color32::from_rgb(126, 34, 206),
        ParaStatus::PendingEdit => Color32::from_rgb(22, 163, 74),
        ParaStatus::Untranslated => style.border_col,
        ParaStatus::Synced if selected => style.selected_stroke,
        ParaStatus::Synced => Color32::TRANSPARENT,
    };

    let frame_resp = Frame::new()
        .fill(bg)
        .stroke(if selected { Stroke::new(1.0, style.selected_stroke) } else { Stroke::NONE })
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin::symmetric(8, 5))
        .show(ui, |ui| {
            show_para_header(bui, ui, para, selected || is_hovered, sync_ctx, actions);
            show_para_body(bui, ui, para, sync_ctx, style, actions);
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
    style: &PartnerViewStyle,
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
            ParaStatus::Stale(_) | ParaStatus::Untranslated => style.text_muted,
            _ => style.text_primary,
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
                            let hl_bg = if sync_ctx.word_fallback { style.selected_bg } else { style.highlight_fill };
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
