//! Side-by-side EN / KR twin Word workspace: both English (left) and Korean (right) render
//! through the exact same WordCraft `canvas::show` pipeline with identical rulers, page layout,
//! dark mode, formatting marks, zoom, and bidirectional smooth scroll sync.

use std::collections::BTreeSet;

use bilingual_core::{Lang, ParaId, ParaStatus, ParaWarning, Paragraph, Side, extract_prefix};
use egui::{Color32, CornerRadius, Frame, Margin, RichText, ScrollArea, Stroke, Ui};
use serde_json::json;
use wordcraft_doc::{Document, Pos, StoryRef};
use wordcraft_engine::bilingual::{BilingualState, active_para_range, active_para_selection, para_path_at};
use wordcraft_engine::{Selection, Session};
use wordcraft_layout::DocLayout;

use crate::WordApp;
use crate::bilingual_pane::{BilingualUiState, ModernPalette, friendly_provider_name, primary_button, render_inline_diff, subtle_button};
use crate::canvas::CanvasState;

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
}

/// Fixed twin slot order: English is always on the left, Korean is always on the right.
const SLOTS: [Lang; 2] = [Lang::En, Lang::Ko];

/// Render the identical twin WordCraft screens for English (left) and Korean (right).
pub(crate) fn show(app: &mut WordApp, ui: &mut Ui) {
    let Some(active_lang) = app.session.bilingual.as_ref().map(|st| st.active_lang) else {
        crate::canvas::show(app, ui);
        return;
    };

    let mut actions: Vec<(&'static str, serde_json::Value)> = Vec::new();
    let palette = ModernPalette::of(ui);
    let assistant_open = app.session.view.bilingual_pane;
    if let Some(st) = app.session.bilingual.as_ref() {
        let busy = is_job_busy(st);
        show_shared_toolbar(ui, st, &mut app.bilingual_ui, &palette, busy, assistant_open, &mut actions);
        show_live_banner(ui, st, &palette, &mut actions);
    }

    let style = build_style(app, ui);
    let accent = craft::ui::style::rgba_color(craft::ui::runtime::env::Env::of(ui).tokens.color.accent.solid);
    let total_width = ui.available_width();
    let total_height = ui.available_height();
    let divider_w = 1.0;
    let half_width = ((total_width - divider_w - 8.0) * 0.5).max(220.0);
    let card_mode = app.bilingual_ui.partner_card_mode;
    let sync_scroll = app.session.bilingual.as_ref().is_some_and(|st| st.sync_scroll);

    // Move twin state out for this pass so `canvas::show` can borrow `app` cleanly for either pane.
    let (mut twin_session, mut twin_canvas, mut twin_key) = prepare_twin_state(app);
    let active_had_sync = app.canvas.sync_in.abs() > 0.01;
    let twin_had_sync = twin_canvas.sync_in.abs() > 0.01;
    let mut active_sync_out = 0.0_f32;
    let mut twin_sync_out = 0.0_f32;
    let mut switch_to_twin: Option<Selection> = None;

    ui.horizontal_top(|ui| {
        for (i, slot_lang) in SLOTS.iter().copied().enumerate() {
            if i == 1 {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(divider_w + 8.0, total_height), egui::Sense::hover());
                let x = rect.center().x;
                ui.painter().line_segment([egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())], Stroke::new(divider_w, style.border_col));
            }
            let is_active = slot_lang == active_lang;
            let title = if slot_lang == Lang::En { "English" } else { "한국어" };
            ui.allocate_ui_with_layout(egui::vec2(half_width, total_height), egui::Layout::top_down(egui::Align::LEFT), |ui| {
                ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
                show_twin_header(ui, title, is_active, accent);
                let salt = if slot_lang == Lang::En { "naranhi_twin_en" } else { "naranhi_twin_ko" };
                ui.push_id(salt, |ui| {
                    if is_active {
                        crate::canvas::show(app, ui);
                        active_sync_out = std::mem::take(&mut app.canvas.sync_out);
                    } else if card_mode {
                        if let Some(st) = app.session.bilingual.as_ref() {
                            let active_sel = active_para_selection(&app.session.doc, &app.session.sel, active_lang);
                            let busy = is_job_busy(st);
                            let sync_ctx = build_sync_context(active_sel, st, &mut app.bilingual_ui, active_lang, slot_lang, busy);
                            show_partner_sheet(&mut app.bilingual_ui, ui, &sync_ctx, &st.doc.paragraphs, &style, &mut actions);
                        }
                    } else {
                        let res = show_inactive_word_twin(app, ui, &mut twin_session, &mut twin_canvas, active_lang, &style);
                        twin_sync_out = res.sync_out;
                        if let Some(sel) = res.clicked_sel {
                            switch_to_twin = Some(sel);
                        }
                    }
                });
            });
        }
    });

    // Bidirectional scroll sync without clamp ping-pong: never echo back a pane that just received `sync_in`.
    if sync_scroll && !card_mode {
        if !active_had_sync && active_sync_out.abs() > 0.5 && active_sync_out.abs() < 2000.0 {
            twin_canvas.sync_in += active_sync_out;
        } else if !twin_had_sync && twin_sync_out.abs() > 0.5 && twin_sync_out.abs() < 2000.0 {
            app.canvas.sync_in += twin_sync_out;
        }
    } else {
        app.canvas.sync_in = 0.0;
        twin_canvas.sync_in = 0.0;
    }

    // Put twin state back before handling click-to-switch or ribbon/toolbar actions.
    app.bilingual_ui.twin_session = Some(twin_session);
    app.bilingual_ui.twin_canvas = twin_canvas;
    app.bilingual_ui.twin_synced_key = twin_key.take();

    if let Some(clicked_sel) = switch_to_twin {
        switch_active_into_twin(app, clicked_sel);
        ui.ctx().request_repaint();
    }

    for (cmd, params) in actions {
        if let Err(err) = app.run(cmd, params) {
            app.status(format!("Error: {err}"));
        }
    }
}

struct TwinPassResult {
    sync_out: f32,
    clicked_sel: Option<Selection>,
}

fn build_style(app: &WordApp, ui: &Ui) -> PartnerViewStyle {
    let env = craft::ui::runtime::env::Env::of(ui);
    let accent_rgb = craft::ui::style::rgba_color(env.tokens.color.accent.solid);
    let dark = ui.visuals().dark_mode;
    PartnerViewStyle {
        desk_bg: craft::ui::style::rgba_color(env.tokens.color.surface.chrome),
        page_bg: craft::ui::style::rgba_color(env.tokens.color.surface.panel),
        border_col: craft::ui::style::rgba_color(env.tokens.color.line.divider),
        highlight_fill: {
            let alpha = if app.session.sel.is_collapsed() { 26 } else { 64 };
            Color32::from_rgba_unmultiplied(accent_rgb.r(), accent_rgb.g(), accent_rgb.b(), alpha)
        },
        text_primary: craft::ui::style::rgba_color(env.tokens.color.text.normal),
        text_muted: craft::ui::style::rgba_color(env.tokens.color.text.muted),
        selected_bg: Color32::from_rgba_unmultiplied(accent_rgb.r(), accent_rgb.g(), accent_rgb.b(), if dark { 48 } else { 28 }),
        selected_stroke: Color32::from_rgba_unmultiplied(accent_rgb.r(), accent_rgb.g(), accent_rgb.b(), 140),
        hover_bg: craft::ui::style::rgba_color(env.tokens.color.state.hover),
    }
}

fn prepare_twin_state(app: &mut WordApp) -> (Session, CanvasState, Option<(ParaId, Lang, u64)>) {
    let mut twin_session = app.bilingual_ui.twin_session.take().unwrap_or_else(|| Session::new(Document::new()));
    let mut twin_canvas = std::mem::take(&mut app.bilingual_ui.twin_canvas);
    let mut twin_key = app.bilingual_ui.twin_synced_key.take();

    if let Some(st) = app.session.bilingual.as_ref() {
        let wanted = (st.doc.pair_id, st.active_lang.other(), st.partner_rev);
        if twin_key != Some(wanted) {
            if let Some((prev_pair, prev_partner_lang, _)) = twin_key
                && prev_pair == wanted.0
                && prev_partner_lang != wanted.1
            {
                // Side flipped externally (e.g. Ctrl+Tab / Assistant button): keep each language's scroll/zoom state attached to its fixed slot.
                std::mem::swap(&mut app.canvas, &mut twin_canvas);
            }
            twin_session.set_document(st.partner_doc.clone());
            // `set_document` assigns a new document_id, invalidating `doc_snapshot` while preserving scroll offset.
            twin_canvas.page_keys = Default::default();
            twin_canvas.settled_pages.clear();
            twin_canvas.scroll_to_caret = false;
            twin_canvas.focus_pending = false;
            twin_key = Some(wanted);
        }
    }

    // Mirror every view & display preference so both Word screens render identically.
    twin_session.view = app.session.view.clone();
    twin_session.prefs = app.session.prefs.clone();
    twin_canvas.focus_pending = false;
    twin_canvas.scroll_to_caret = false;

    (twin_session, twin_canvas, twin_key)
}

fn show_inactive_word_twin(
    app: &mut WordApp,
    ui: &mut Ui,
    twin_session: &mut Session,
    twin_canvas: &mut CanvasState,
    active_lang: Lang,
    style: &PartnerViewStyle,
) -> TwinPassResult {
    let pane_rect = ui.available_rect_before_wrap();
    let pointer_pressed_in_pane =
        ui.input(|i| i.pointer.primary_pressed() && i.pointer.interact_pos().is_some_and(|p| pane_rect.contains(p))) && !app.modal_open();

    // Reuse cached partner highlight rects when selection and partner document did not change.
    let partner_rev = app.session.bilingual.as_ref().map_or(0, |st| st.partner_rev);
    let hl_key = (app.session.document_id(), app.session.rev(), app.session.sel.clone(), partner_rev);
    let sel_rects = match &app.bilingual_ui.cached_partner_hl {
        Some((d, r, s, pr, cached)) if *d == hl_key.0 && *r == hl_key.1 && *s == hl_key.2 && *pr == hl_key.3 => cached.clone(),
        _ => {
            let computed = app
                .session
                .bilingual
                .as_ref()
                .map(|st| compute_partner_selection_rects(&app.session.doc, &app.session.sel, active_lang, st, &twin_session.layout()))
                .unwrap_or_default();
            app.bilingual_ui.cached_partner_hl = Some((hl_key.0, hl_key.1, hl_key.2, hl_key.3, computed.clone()));
            computed
        }
    };

    let view_before = (twin_session.view.zoom, twin_session.view.fit.clone(), twin_session.view.hide_white_space);

    // Temporarily mount twin session & canvas so the exact same WordCraft renderer runs on both sides.
    std::mem::swap(&mut app.session, twin_session);
    std::mem::swap(&mut app.canvas, twin_canvas);
    crate::canvas::show(app, ui);
    let sync_out = std::mem::take(&mut app.canvas.sync_out);
    let placed_pages = app.canvas.shown.pages.clone();
    let clicked_sel = if pointer_pressed_in_pane { Some(app.session.sel.clone()) } else { None };
    let view_after = (app.session.view.zoom, app.session.view.fit.clone(), app.session.view.hide_white_space);
    std::mem::swap(&mut app.session, twin_session);
    std::mem::swap(&mut app.canvas, twin_canvas);

    // Propagate zoom / fit / hide-whitespace changes made in the twin back to the shared View state.
    if view_after != view_before {
        app.session.view.zoom = view_after.0;
        app.session.view.fit = view_after.1;
        app.session.view.hide_white_space = view_after.2;
    }

    // Paint subtle aligned sentence/paragraph highlight directly over the twin's placed Word pages.
    if !sel_rects.is_empty() {
        let painter = ui.painter();
        for placed in &placed_pages {
            let page_scale = placed.scale as f32;
            for (p_idx, r) in &sel_rects {
                if *p_idx != placed.page {
                    continue;
                }
                let min = placed.rect.min + egui::vec2(r.x * page_scale, r.y * page_scale);
                let max = placed.rect.min + egui::vec2((r.x + r.w) * page_scale, (r.y + r.h) * page_scale);
                painter.rect_filled(egui::Rect::from_min_max(min, max), 1.0, style.highlight_fill);
            }
        }
    }

    TwinPassResult { sync_out, clicked_sel }
}

/// Swap the active editing side into the twin the user just clicked, preserving both panes'
/// screen position, scroll offsets, and the clicked caret location with zero flicker.
fn switch_active_into_twin(app: &mut WordApp, clicked_sel: Selection) {
    let prev_active_doc = app.session.doc.clone();
    let prev_active_lang = match app.session.bilingual.as_ref() {
        Some(st) => st.active_lang,
        None => return,
    };
    let prev_pair_id = app.session.bilingual.as_ref().map(|st| st.doc.pair_id);
    if app.run("bilingual.switchSide", json!({})).is_err() {
        return;
    }
    app.session.sel = clicked_sel;
    std::mem::swap(&mut app.canvas, &mut app.bilingual_ui.twin_canvas);
    app.canvas.scroll_to_caret = false;
    app.canvas.focus_pending = true;
    app.canvas.ime_preedit.clear();
    app.canvas.ime_preedit_range = None;
    app.canvas.ime_window_cache = None;
    app.canvas.ime_interrupt_now = true;
    app.bilingual_ui.twin_canvas.focus_pending = false;
    app.bilingual_ui.twin_canvas.ime_preedit.clear();
    app.bilingual_ui.twin_canvas.ime_preedit_range = None;

    if let Some(twin_session) = app.bilingual_ui.twin_session.as_mut() {
        twin_session.set_document(prev_active_doc);
        if let (Some(pair_id), Some(st)) = (prev_pair_id, app.session.bilingual.as_ref()) {
            app.bilingual_ui.twin_synced_key = Some((pair_id, prev_active_lang, st.partner_rev));
        }
    }
}

fn show_twin_header(ui: &mut Ui, title: &str, is_active: bool, accent: Color32) {
    let p = ModernPalette::of(ui);
    let h = 28.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0.0, p.panel);
    let bottom = egui::Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - 1.0), rect.right_bottom());
    ui.painter().rect_filled(bottom, 0.0, p.border);
    if is_active {
        let active_bar = egui::Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - 2.0), rect.right_bottom());
        ui.painter().rect_filled(active_bar, 0.0, accent);
    }
    let child_rect = rect.shrink2(egui::vec2(12.0, 0.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(child_rect).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
        let (dot_rect, _) = ui.allocate_exact_size(egui::vec2(6.0, 6.0), egui::Sense::hover());
        ui.painter().circle_filled(dot_rect.center(), 3.0, if is_active { accent } else { p.border });
        ui.add_space(6.0);
        let label = if is_active { RichText::new(title).strong().small().color(p.text) } else { RichText::new(title).small().color(p.muted) };
        ui.label(label);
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
    p: &ModernPalette,
    busy: bool,
    assistant_open: bool,
    actions: &mut Vec<(&'static str, serde_json::Value)>,
) {
    let counts = st.doc.counts();
    let prov_label = friendly_provider_name(&st.active_provider);
    Frame::new().fill(p.panel).stroke(Stroke::new(0.0, Color32::TRANSPARENT)).inner_margin(Margin::symmetric(12, 6)).show(ui, |ui| {
        ui.horizontal(|ui| {
            // Segmented Page / Cards pill control.
            Frame::new().fill(p.chrome).stroke(Stroke::new(1.0, p.border)).corner_radius(CornerRadius::same(7)).inner_margin(Margin::same(2)).show(
                ui,
                |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for (label, is_cards) in [("Page", false), ("Cards", true)] {
                        let active = bui.partner_card_mode == is_cards;
                        let btn = egui::Button::new(RichText::new(label).small().color(if active { p.text } else { p.muted }))
                            .fill(if active { p.panel } else { Color32::TRANSPARENT })
                            .stroke(if active { Stroke::new(1.0, p.border) } else { Stroke::NONE })
                            .corner_radius(CornerRadius::same(5));
                        if ui.add(btn).clicked() {
                            bui.partner_card_mode = is_cards;
                        }
                    }
                },
            );

            ui.add_space(10.0);

            // Quiet status pills (shown only when attention is needed).
            if counts.stale > 0 {
                status_pill(ui, &format!("Stale {}", counts.stale), p.warn, p.warn_soft);
            }
            if counts.untranslated > 0 {
                status_pill(ui, &format!("Empty {}", counts.untranslated), p.accent, p.accent_soft);
            }
            if counts.pending_edit > 0 {
                status_pill(ui, &format!("Pending {}", counts.pending_edit), p.ok, p.ok_soft);
            }

            // Right-aligned modern action cluster; AI provider selection lives in Settings.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if ui.add(subtle_button(&format!("⚙ {prov_label}"), bui.settings_open, p)).on_hover_text("Translation & AI Settings").clicked() {
                    bui.settings_open = true;
                }
                if ui.add(subtle_button("Assistant", assistant_open, p)).clicked() {
                    actions.push(("bilingual.assistantPane", json!({})));
                }
                if ui.add_enabled(!busy, primary_button("Translate All", !busy, p)).clicked() {
                    actions.push(("bilingual.translate", json!({"all": true, "async": true})));
                }
                if ui.add_enabled(!busy, subtle_button("Selection", false, p)).clicked() {
                    actions.push(("bilingual.translateSelection", json!({"async": true})));
                }
            });
        });
    });
    let r = ui.min_rect();
    ui.painter().line_segment([egui::pos2(r.left(), r.bottom()), egui::pos2(r.right(), r.bottom())], Stroke::new(1.0, p.border));
}

fn status_pill(ui: &mut Ui, label: &str, dot: Color32, bg: Color32) {
    Frame::new().fill(bg).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(8, 2)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            let (r, _) = ui.allocate_exact_size(egui::vec2(6.0, 6.0), egui::Sense::hover());
            ui.painter().circle_filled(r.center(), 3.0, dot);
            ui.label(RichText::new(label).size(11.0).color(dot));
        });
    });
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

fn show_live_banner(ui: &mut Ui, st: &BilingualState, p: &ModernPalette, actions: &mut Vec<(&'static str, serde_json::Value)>) {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(job) = st.active_job.as_ref() {
        let done = job.progress.completed.load(std::sync::atomic::Ordering::Relaxed);
        let total = job.progress.total;
        let secs = job.progress.started_at.elapsed().as_secs_f32();
        let prov = friendly_provider_name(&job.progress.provider);
        Frame::new().fill(p.panel).inner_margin(Margin::symmetric(12, 4)).show(ui, |ui| {
            ui.horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(egui::vec2(6.0, 6.0), egui::Sense::hover());
                ui.painter().circle_filled(dot.center(), 3.0, p.accent);
                ui.add_space(6.0);
                ui.label(RichText::new(format!("{} {done}/{total}", job.label)).small().color(p.text));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(format!("{prov} · {secs:.0}s")).small().color(p.muted));
                });
            });
        });
        let frac = if total > 0 { (done as f32 / total as f32).clamp(0.03, 1.0) } else { 0.35 };
        let (bar_rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 2.0), egui::Sense::hover());
        ui.painter().rect_filled(bar_rect, 0.0, p.border);
        let fill_rect = egui::Rect::from_min_size(bar_rect.min, egui::vec2(bar_rect.width() * frac, bar_rect.height()));
        ui.painter().rect_filled(fill_rect, 0.0, p.accent);
        return;
    }

    if let Some((msg, is_err)) = st.last_banner.as_ref() {
        let (bg, fg) = if *is_err { (p.bad_soft, p.bad) } else { (p.ok_soft, p.ok) };
        Frame::new().fill(bg).inner_margin(Margin::symmetric(12, 4)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(msg).small().color(fg));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("×").clicked() {
                        actions.push(("bilingual.toggleView", json!({"dismiss_banner": true})));
                    }
                });
            });
        });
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
