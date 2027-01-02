//! The Translate ribbon tab: bilingual EN/KR translation, glossary, AI edit, sync toggles, and engine status.

use craft::behavior::IconId;
use craft::keymap::CommandRef;
use craft::menu::ribbon::{RibbonGroup, RibbonRow};
use craft::ui::buttons::{Arrangement, Button};
use craft::ui::choice::Checkbox;
use craft::ui::contract::Gap;
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, clicked};
use craft::ui::display::Text;
use craft::ui::layout_components::Stack;

use super::common::labelled;
use super::{Ui, WordApp, json};

pub(super) fn translate(row: &mut RibbonRow<'_>, app: &mut WordApp) {
    let has_pair = app.session.bilingual.is_some();
    let (sync_scroll, sync_selection, show_sent_ids, internal_only, provider_name) = match app.session.bilingual.as_ref() {
        Some(st) => (
            st.sync_scroll,
            st.sync_selection,
            st.show_sent_ids,
            st.doc.internal_provider_only,
            if st.active_provider.is_empty() { "Default".to_string() } else { crate::bilingual_pane::friendly_provider_name(&st.active_provider) },
        ),
        None => (true, true, false, false, "Default".to_string()),
    };

    let mut run_cmd: Option<(&'static str, serde_json::Value)> = None;

    row.group(RibbonGroup::new("translate.actions", tl!("Translate").to_string(), IconId::new("printLayout").into()), |ui| {
        labelled(ui, |ui| {
            if !has_pair {
                Button::command(CommandRef::with_params("bilingual.init", json!({})))
                    .label(tl!("Init\nBilingual").to_string())
                    .icon(IconId::new("sideToSide"))
                    .arrangement(Arrangement::Stacked)
                    .show(ui);
            } else {
                Button::command(CommandRef::with_params("bilingual.translate", json!({"all": true, "async": true})))
                    .label(tl!("Translate\nAll").to_string())
                    .icon(IconId::new("sideToSide"))
                    .arrangement(Arrangement::Stacked)
                    .show(ui);
                Button::command(CommandRef::with_params("bilingual.translateSelection", json!({"async": true})))
                    .label(tl!("Translate\nSelection").to_string())
                    .icon(IconId::new("sideToSide"))
                    .arrangement(Arrangement::Stacked)
                    .show(ui);
                Button::command(CommandRef::with_params("bilingual.savePair", json!({})))
                    .label(tl!("Save\nEN / KR").to_string())
                    .icon(IconId::new("printLayout"))
                    .arrangement(Arrangement::Stacked)
                    .show(ui);
            }
        });
    });

    row.group(RibbonGroup::new("translate.glossary", tl!("Glossary").to_string(), IconId::new("outline").into()), |ui| {
        labelled(ui, |ui| {
            Button::command(CommandRef::with_params("bilingual.assistantPane", json!({})))
                .label(tl!("Assistant\nPane").to_string())
                .icon(IconId::new("outline"))
                .arrangement(Arrangement::Stacked)
                .show(ui);
        });
    });

    row.group(RibbonGroup::new("translate.edit", tl!("Edit").to_string(), IconId::new("draft").into()), |ui| {
        labelled(ui, |ui| {
            Button::command(CommandRef::with_params("bilingual.switchSide", json!({})))
                .label(tl!("Switch\nEN / KR").to_string())
                .icon(IconId::new("vertical"))
                .arrangement(Arrangement::Stacked)
                .show(ui);
        });
    });

    row.group(RibbonGroup::new("translate.view", tl!("View").to_string(), IconId::new("wordcraft.ruler").into()), |ui| {
        Stack::new().gap(Gap::Tight).show(ui, |ui, _| {
            if let Some(val) = toggle_row(ui, "Sync Scroll", sync_scroll, has_pair) {
                run_cmd = Some(("bilingual.toggleView", json!({"sync_scroll": val})));
            }
            if let Some(val) = toggle_row(ui, "Sync Selection", sync_selection, has_pair) {
                run_cmd = Some(("bilingual.toggleView", json!({"sync_selection": val})));
            }
            if let Some(val) = toggle_row(ui, "Sentence IDs", show_sent_ids, has_pair) {
                run_cmd = Some(("bilingual.toggleView", json!({"show_sent_ids": val})));
            }
        });
    });

    row.group(RibbonGroup::new("translate.engine", tl!("Engine").to_string(), IconId::new("readMode").into()), |ui| {
        Stack::new().gap(Gap::Tight).show(ui, |ui, _| {
            Button::command(CommandRef::with_params("ui.backstage", json!({"value": true, "page": "options", "pane": "translation"})))
                .label(format!("{}: {provider_name}", tl!("AI")))
                .show(ui);
            if let Some(val) = toggle_row(ui, "Internal Only", internal_only, has_pair) {
                run_cmd = Some(("bilingual.toggleView", json!({"internal_provider_only": val})));
            }
        });
    });

    if let Some((cmd, params)) = run_cmd {
        let _ = app.run(cmd, params);
    }
}

fn toggle_row(ui: &mut Ui, label: &str, current: bool, enabled: bool) -> Option<bool> {
    if !enabled {
        let _ = Text::new(label.to_string()).show(ui);
        return None;
    }
    let out = Checkbox::new(Bind::given(current)).label(tl!(label).to_string()).show(ui);
    if clicked(&out.response) { Some(!current) } else { None }
}
