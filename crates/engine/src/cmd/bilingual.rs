//! Registered engine commands for bilingual EN/KR contract editing (`bilingual.*`).
//!
//! Every user and agent action goes through these commands so paragraph alignment,
//! `Manual` protection, automation root confinement, and unified Undo all apply consistently.

use std::path::Path;

use bilingual_core::{BilingualDoc, Glossary, GlossaryEntry, GlossarySuggestion, Lang, ParaId, ParaStatus, Paragraph, Scope};
use serde_json::{Value, json};
use uuid::Uuid;
use wordcraft_doc::{StoryRef, count_chars};

#[cfg(not(target_arch = "wasm32"))]
use crate::bilingual::{BilingualJob, BilingualJobOutcome, BilingualJobProgress};
use crate::bilingual::{BilingualState, build_empty_mirror, collect_doc_paragraphs, flat_para_index};
use crate::{CmdError, CmdResult, CommandSpec, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "bilingual.init",
            label: "Initialize Bilingual Pair",
            location: "Translate",
            shortcut: "",
            params: r#"{"lang"?: "en"|"ko"}"#,
            mutates: false,
            enabled: always,
            run: cmd_init,
        },
        CommandSpec {
            id: "bilingual.openPair",
            label: "Open Bilingual Pair",
            location: "File",
            shortcut: "",
            params: r#"{"path": string}"#,
            mutates: false,
            enabled: always,
            run: cmd_open_pair,
        },
        CommandSpec {
            id: "bilingual.savePair",
            label: "Save Bilingual Pair",
            location: "File",
            shortcut: "",
            params: r#"{"path"?: string}"#,
            mutates: false,
            enabled: has_bilingual,
            run: cmd_save_pair,
        },
        CommandSpec {
            id: "bilingual.getParagraphs",
            label: "Get Bilingual Paragraphs",
            location: "Translate",
            shortcut: "",
            params: r#"{"range"?: [start, end], "status"?: "untranslated"|"synced"|"stale"|"manual"|"pending_edit"}"#,
            mutates: false,
            enabled: has_bilingual,
            run: cmd_get_paragraphs,
        },
        CommandSpec {
            id: "bilingual.setText",
            label: "Set Paragraph Text",
            location: "Translate",
            shortcut: "",
            params: r#"{"para_id": string, "lang": "en"|"ko", "sentences"?: string[], "text"?: string}"#,
            mutates: true,
            enabled: has_bilingual,
            run: cmd_set_text,
        },
        CommandSpec {
            id: "bilingual.translate",
            label: "Translate Paragraphs",
            location: "Translate",
            shortcut: "Mod+Shift+Enter",
            params: r#"{"para_ids"?: string[], "all"?: bool, "provider"?: string}"#,
            mutates: true,
            enabled: has_bilingual,
            run: cmd_translate,
        },
        CommandSpec {
            id: "bilingual.edit",
            label: "AI Edit Bilingual Selection",
            location: "Translate › Edit",
            shortcut: "Mod+K",
            params: r#"{"para_ids": string[], "instruction": string, "provider"?: string}"#,
            mutates: false,
            enabled: has_bilingual,
            run: cmd_edit,
        },
        CommandSpec {
            id: "bilingual.approveEdit",
            label: "Approve Pending AI Edit",
            location: "Translate › Edit",
            shortcut: "",
            params: r#"{"para_id": string}"#,
            mutates: true,
            enabled: has_bilingual,
            run: cmd_approve_edit,
        },
        CommandSpec {
            id: "bilingual.rejectEdit",
            label: "Reject Pending AI Edit",
            location: "Translate › Edit",
            shortcut: "",
            params: r#"{"para_id": string}"#,
            mutates: false,
            enabled: has_bilingual,
            run: cmd_reject_edit,
        },
        CommandSpec {
            id: "bilingual.markReviewed",
            label: "Mark Paragraph Reviewed",
            location: "Translate › Edit",
            shortcut: "",
            params: r#"{"para_id": string}"#,
            mutates: false,
            enabled: has_bilingual,
            run: cmd_mark_reviewed,
        },
        CommandSpec {
            id: "bilingual.listPending",
            label: "List Pending Bilingual Paragraphs",
            location: "Translate",
            shortcut: "",
            params: "{}",
            mutates: false,
            enabled: has_bilingual,
            run: cmd_list_pending,
        },
        CommandSpec {
            id: "bilingual.glossaryGet",
            label: "Get Glossary",
            location: "Translate › Glossary",
            shortcut: "",
            params: "{}",
            mutates: false,
            enabled: has_bilingual,
            run: cmd_glossary_get,
        },
        CommandSpec {
            id: "bilingual.glossarySuggest",
            label: "Suggest Glossary Entry",
            location: "Translate › Glossary",
            shortcut: "",
            params: r#"{"en": string, "ko": string, "note"?: string}"#,
            mutates: false,
            enabled: has_bilingual,
            run: cmd_glossary_suggest,
        },
        CommandSpec {
            id: "bilingual.glossaryAdd",
            label: "Add Glossary Entry",
            location: "Translate › Glossary",
            shortcut: "",
            params: r#"{"en": string, "ko": string, "note"?: string, "case_sensitive"?: bool, "scope"?: "global"|"document"}"#,
            mutates: false,
            enabled: has_bilingual,
            run: cmd_glossary_add,
        },
        CommandSpec {
            id: "bilingual.glossaryIgnore",
            label: "Ignore Glossary Suggestion",
            location: "Translate › Glossary",
            shortcut: "",
            params: r#"{"en": string, "ko": string}"#,
            mutates: false,
            enabled: has_bilingual,
            run: cmd_glossary_ignore,
        },
        CommandSpec {
            id: "bilingual.toggleView",
            label: "Toggle Bilingual View Options",
            location: "Translate › View",
            shortcut: "",
            params: r#"{"sync_scroll"?: bool, "sync_selection"?: bool, "show_sent_ids"?: bool, "internal_provider_only"?: bool}"#,
            mutates: false,
            enabled: has_bilingual,
            run: cmd_toggle_view,
        },
        CommandSpec {
            id: "bilingual.switchSide",
            label: "Switch Active Language Side",
            location: "Translate › View",
            shortcut: "Mod+Tab",
            params: "{}",
            mutates: false,
            enabled: has_bilingual,
            run: cmd_switch_side,
        },
        CommandSpec {
            id: "bilingual.assistantPane",
            label: "Translation Assistant Pane",
            location: "Translate › Glossary",
            shortcut: "",
            params: r#"{"value"?: bool}"#,
            mutates: false,
            enabled: always,
            run: cmd_assistant_pane,
        },
        CommandSpec {
            id: "bilingual.translateSelection",
            label: "Translate Selected Paragraphs",
            location: "Translate",
            shortcut: "Mod+Enter",
            params: r#"{"async"?: bool, "provider"?: string}"#,
            mutates: true,
            enabled: has_bilingual,
            run: cmd_translate_selection,
        },
        CommandSpec {
            id: "bilingual.clearCache",
            label: "Clear Translation Cache",
            location: "Translate › Engine",
            shortcut: "",
            params: "{}",
            mutates: false,
            enabled: has_bilingual,
            run: cmd_clear_cache,
        },
        CommandSpec {
            id: "bilingual.glossaryExportCsv",
            label: "Export Glossary CSV",
            location: "Translate › Glossary",
            shortcut: "",
            params: r#"{"path": string, "scope"?: "all"|"document"|"global"}"#,
            mutates: false,
            enabled: has_bilingual,
            run: cmd_glossary_export_csv,
        },
        CommandSpec {
            id: "bilingual.glossaryImportCsv",
            label: "Import Glossary CSV",
            location: "Translate › Glossary",
            shortcut: "",
            params: r#"{"path": string, "scope"?: "document"|"global"}"#,
            mutates: false,
            enabled: has_bilingual,
            run: cmd_glossary_import_csv,
        },
    ]
}

fn always(_: &Session) -> Option<&'static str> {
    None
}

fn has_bilingual(s: &Session) -> Option<&'static str> {
    if s.bilingual.is_some() { None } else { Some("no bilingual pair is open") }
}

fn parse_lang(raw: &str) -> Result<Lang, CmdError> {
    match raw.to_ascii_lowercase().as_str() {
        "en" | "en-us" | "english" => Ok(Lang::En),
        "ko" | "kr" | "ko-kr" | "korean" => Ok(Lang::Ko),
        other => Err(CmdError::Params(format!("invalid lang `{other}` (expected \"en\" or \"ko\")"))),
    }
}

fn parse_para_id(v: &Value, key: &str) -> Result<ParaId, CmdError> {
    let raw = v.get(key).and_then(Value::as_str).ok_or_else(|| CmdError::Params(format!("missing string `{key}`")))?;
    Uuid::parse_str(raw).map_err(|e| CmdError::Params(format!("invalid `{key}` uuid: {e}")))
}

fn detect_lang(texts: &[String]) -> Lang {
    let mut hangul = 0usize;
    let mut latin = 0usize;
    for t in texts {
        for c in t.chars() {
            if ('\u{AC00}'..='\u{D7AF}').contains(&c) {
                hangul += 1;
            } else if c.is_ascii_alphabetic() {
                latin += 1;
            }
        }
    }
    if hangul > latin { Lang::Ko } else { Lang::En }
}

fn status_key(status: &ParaStatus) -> &'static str {
    match status {
        ParaStatus::Untranslated => "untranslated",
        ParaStatus::Synced => "synced",
        ParaStatus::Stale(_) => "stale",
        ParaStatus::Manual => "manual",
        ParaStatus::PendingEdit => "pending_edit",
    }
}

fn para_to_json(idx: usize, p: &Paragraph) -> Value {
    json!({
        "id": p.id.to_string(),
        "index": idx,
        "en": p.en,
        "ko": p.ko,
        "links": p.links,
        "status": p.status,
        "status_key": status_key(&p.status),
        "source": p.source,
        "reviewed": p.reviewed,
        "was_manual": p.was_manual,
        "is_toc": p.is_toc,
        "warnings": p.warnings,
        "pending_edit": p.pending_edit,
    })
}

fn cmd_init(s: &mut Session, p: &Value) -> CmdResult {
    let texts = collect_doc_paragraphs(&s.doc);
    let lang = match p.get("lang").and_then(Value::as_str) {
        Some(raw) => parse_lang(raw)?,
        None => detect_lang(&texts),
    };
    let doc = BilingualDoc::from_single_side(lang, &texts);
    let partner = build_empty_mirror(&s.doc);
    let count = doc.paragraphs.len();
    let counts = doc.counts();
    let mut state = BilingualState::new(doc, partner, lang);
    #[cfg(not(target_arch = "wasm32"))]
    state.attach_default_stores();
    s.bilingual = Some(state);
    s.view.bilingual_pane = true;
    Ok(json!({
        "lang": lang.code(),
        "paragraphs": count,
        "counts": counts,
    }))
}

#[cfg(not(target_arch = "wasm32"))]
fn cmd_open_pair(s: &mut Session, p: &Value) -> CmdResult {
    let raw_path = p.get("path").and_then(Value::as_str).ok_or_else(|| CmdError::Params("missing `path`".into()))?;
    crate::file_access::check_read(raw_path).map_err(CmdError::Failed)?;
    let opened = bilingual_io::open_pair(Path::new(raw_path), &bilingual_io::PairSuffixes::default()).map_err(|e| CmdError::Failed(e.to_string()))?;

    let count = opened.bilingual.paragraphs.len();
    let pair_id = opened.bilingual.pair_id.to_string();
    let en_path = opened.en_path.clone();
    let ko_path = opened.ko_path.clone();
    let unmatched_count = opened.unmatched.len();

    s.set_document(opened.en_doc);
    s.path = Some(en_path.clone());
    let mut state = BilingualState::new(opened.bilingual, opened.ko_doc, Lang::En);
    state.en_path = Some(en_path.clone());
    state.ko_path = Some(ko_path.clone());
    #[cfg(not(target_arch = "wasm32"))]
    state.attach_default_stores();
    s.bilingual = Some(state);
    s.view.bilingual_pane = true;

    Ok(json!({
        "pair_id": pair_id,
        "en_path": en_path.to_string_lossy(),
        "ko_path": ko_path.to_string_lossy(),
        "paragraphs": count,
        "unmatched": unmatched_count,
    }))
}

#[cfg(target_arch = "wasm32")]
fn cmd_open_pair(_s: &mut Session, _p: &Value) -> CmdResult {
    Err(CmdError::Disabled("bilingual.openPair is not supported on wasm".into()))
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn try_attach_opened_pair(s: &mut Session, path: &Path) -> bool {
    if !path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("docx")) {
        return false;
    }
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    let Ok(Some(sidecar)) = bilingual_io::read_sidecar(&bytes) else {
        return false;
    };
    let Ok(opened) = bilingual_io::open_pair(path, &bilingual_io::PairSuffixes::default()) else {
        return false;
    };

    let active_lang = sidecar.self_lang;
    let (active_doc, partner_doc, active_path) = match active_lang {
        Lang::En => (opened.en_doc, opened.ko_doc, opened.en_path.clone()),
        Lang::Ko => (opened.ko_doc, opened.en_doc, opened.ko_path.clone()),
    };
    s.set_document(active_doc);
    s.path = Some(active_path);
    let mut state = BilingualState::new(opened.bilingual, partner_doc, active_lang);
    state.en_path = Some(opened.en_path);
    state.ko_path = Some(opened.ko_path);
    state.attach_default_stores();
    s.bilingual = Some(state);
    s.view.bilingual_pane = true;
    true
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn save_pair_at(s: &mut Session, explicit_path: Option<&Path>) -> CmdResult {
    let Some(state) = s.bilingual.as_mut() else {
        return Err(CmdError::Disabled("no bilingual pair is open".into()));
    };
    let suffixes = bilingual_io::PairSuffixes::default();
    let (en_path, ko_path) = if let Some(raw_p) = explicit_path {
        bilingual_io::derive_pair_paths(raw_p, &suffixes)
    } else if let (Some(en), Some(ko)) = (state.en_path.clone(), state.ko_path.clone()) {
        (en, ko)
    } else if let Some(existing) = s.path.as_deref() {
        bilingual_io::derive_pair_paths(existing, &suffixes)
    } else {
        return Err(CmdError::Params("missing `path` and no pair path is stored".into()));
    };

    let en_str = en_path.to_string_lossy().into_owned();
    let ko_str = ko_path.to_string_lossy().into_owned();
    crate::file_access::check_write(&en_str).map_err(CmdError::Failed)?;
    crate::file_access::check_write(&ko_str).map_err(CmdError::Failed)?;

    let active_doc = &mut s.doc;
    let bilingual = state.doc.clone();
    let (en_doc, ko_doc) = state.docs_mut(active_doc);
    bilingual_io::save_pair_atomic(en_doc, ko_doc, &bilingual, &en_path, &ko_path).map_err(|e| CmdError::Failed(e.to_string()))?;

    let active_path = match state.active_lang {
        Lang::En => en_path.clone(),
        Lang::Ko => ko_path.clone(),
    };
    state.en_path = Some(en_path);
    state.ko_path = Some(ko_path);
    s.path = Some(active_path.clone());
    s.dirty = false;

    Ok(json!({
        "saved": true,
        "path": active_path.to_string_lossy(),
        "en_path": en_str,
        "ko_path": ko_str,
    }))
}

#[cfg(not(target_arch = "wasm32"))]
fn cmd_save_pair(s: &mut Session, p: &Value) -> CmdResult {
    save_pair_at(s, p.get("path").and_then(Value::as_str).map(Path::new))
}

#[cfg(target_arch = "wasm32")]
fn cmd_save_pair(_s: &mut Session, _p: &Value) -> CmdResult {
    Err(CmdError::Disabled("bilingual.savePair is not supported on wasm".into()))
}

fn cmd_get_paragraphs(s: &mut Session, p: &Value) -> CmdResult {
    let Some(state) = s.bilingual.as_ref() else {
        return Err(CmdError::Disabled("no bilingual pair is open".into()));
    };
    let status_filter = p.get("status").and_then(Value::as_str).map(str::to_ascii_lowercase);
    let (start, end) = match p.get("range").and_then(Value::as_array) {
        Some(arr) if arr.len() >= 2 => {
            let a = arr[0].as_u64().unwrap_or(0) as usize;
            let b = arr[1].as_u64().unwrap_or(usize::MAX as u64) as usize;
            (a, b)
        }
        _ => (0, usize::MAX),
    };

    let items: Vec<Value> = state
        .doc
        .paragraphs
        .iter()
        .enumerate()
        .filter(|(idx, para)| *idx >= start && *idx <= end && status_filter.as_deref().is_none_or(|f| status_key(&para.status) == f))
        .map(|(idx, para)| para_to_json(idx, para))
        .collect();
    Ok(json!({
        "pair_id": state.doc.pair_id.to_string(),
        "active_lang": state.active_lang.code(),
        "counts": state.doc.counts(),
        "paragraphs": items,
    }))
}

fn cmd_set_text(s: &mut Session, p: &Value) -> CmdResult {
    let id = parse_para_id(p, "para_id")?;
    let lang = parse_lang(p.get("lang").and_then(Value::as_str).ok_or_else(|| CmdError::Params("missing `lang`".into()))?)?;
    let new_text = if let Some(arr) = p.get("sentences").and_then(Value::as_array) {
        arr.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")
    } else if let Some(txt) = p.get("text").and_then(Value::as_str) {
        txt.to_string()
    } else {
        return Err(CmdError::Params("expected `sentences` array or `text` string".into()));
    };

    let Some(state) = s.bilingual.as_mut() else {
        return Err(CmdError::Disabled("no bilingual pair is open".into()));
    };
    let Some(idx) = state.doc.index_of(id) else {
        return Err(CmdError::Failed(format!("paragraph not found: {id}")));
    };

    let prev_text = state.doc.paragraphs[idx].side(lang).text.clone();
    let other_text = state.doc.paragraphs[idx].side(lang.other()).text.clone();
    let editing_translation =
        state.doc.paragraphs[idx].source == Some(lang.other()) && matches!(state.doc.paragraphs[idx].status, ParaStatus::Synced | ParaStatus::Manual);

    state.doc.paragraphs[idx].on_user_edit(lang, new_text, idx + 1);
    let full_text = state.doc.paragraphs[idx].side(lang).full_text();
    let status = state.doc.paragraphs[idx].status.clone();

    if editing_translation
        && !other_text.is_empty()
        && let Some(sug) = state.edit_tracker.record_edit(&other_text, &prev_text, &state.doc.paragraphs[idx].side(lang).text)
        && !state.pending_suggestions.iter().any(|x| x.en == sug.en && x.ko == sug.ko)
    {
        state.pending_suggestions.push(sug);
    }

    state.sync_wordcraft_para(&mut s.doc, idx, lang, &full_text);
    Ok(json!({
        "para_id": id.to_string(),
        "lang": lang.code(),
        "status": status,
        "text": full_text,
    }))
}

#[cfg(not(target_arch = "wasm32"))]
fn shared_runtime() -> Result<&'static tokio::runtime::Runtime, CmdError> {
    static RT: std::sync::OnceLock<Result<tokio::runtime::Runtime, String>> = std::sync::OnceLock::new();
    match RT.get_or_init(|| tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().map_err(|e| e.to_string())) {
        Ok(rt) => Ok(rt),
        Err(e) => Err(CmdError::Failed(format!("tokio runtime init failed: {e}"))),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn resolve_provider(state: &BilingualState, requested: Option<&str>, is_full: bool) -> Result<std::sync::Arc<dyn bilingual_llm::Provider>, CmdError> {
    if let Some(p) = state.provider_override.as_ref() {
        return Ok(std::sync::Arc::clone(p));
    }
    let cfg_path = bilingual_llm::AppConfig::default_config_path().ok_or_else(|| CmdError::Failed("cannot locate config.toml directory".into()))?;
    let cfg = bilingual_llm::AppConfig::load_from_path(&cfg_path).map_err(|e| CmdError::Failed(e.to_string()))?;
    let name = requested
        .filter(|s| !s.is_empty())
        .or_else(|| (!state.active_provider.is_empty()).then_some(state.active_provider.as_str()))
        .unwrap_or(if is_full { &cfg.routing.full } else { &cfg.routing.selection });
    let built = cfg.build_provider(name).map_err(|e| CmdError::Failed(e.to_string()))?;
    Ok(std::sync::Arc::from(built))
}

#[cfg(not(target_arch = "wasm32"))]
fn cmd_translate(s: &mut Session, p: &Value) -> CmdResult {
    let all = p.get("all").and_then(Value::as_bool).unwrap_or(false);
    let async_mode = p.get("async").and_then(Value::as_bool).unwrap_or(false);
    let requested_provider = p.get("provider").and_then(Value::as_str);
    let ids = parse_para_id_list(p.get("para_ids"))?;
    if !all && ids.is_empty() {
        return Err(CmdError::Params("pass `all: true` or non-empty `para_ids`".into()));
    }

    let Some(state) = s.bilingual.as_mut() else {
        return Err(CmdError::Disabled("no bilingual pair is open".into()));
    };
    if async_mode && state.active_job.is_some() {
        return Err(CmdError::Failed("a translation or AI edit job is already running".into()));
    }

    let provider = resolve_provider(state, requested_provider, all)?;
    let cache = state.cache.clone();
    let glossary = state.global_glossary.clone();

    if async_mode {
        let total = if all {
            state.doc.paragraphs.iter().filter(|p| p.translation_mode(true).is_some()).count()
        } else {
            ids.iter().filter(|id| state.doc.get(**id).is_some_and(|p| p.translation_mode(false).is_some())).count()
        };
        let completed = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let progress = std::sync::Arc::new(BilingualJobProgress {
            completed: std::sync::Arc::clone(&completed),
            total,
            provider: provider.name().to_string(),
            started_at: std::time::Instant::now(),
        });
        let mut doc_clone = state.doc.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let label = if all { "Translating All".to_string() } else { "Translating Selection".to_string() };
        std::thread::spawn(move || {
            let outcome = match shared_runtime() {
                Ok(rt) => {
                    let svc = bilingual_llm::TranslationService::new(provider, cache).with_progress(completed);
                    let res = if all {
                        rt.block_on(svc.translate_all(&mut doc_clone, &glossary))
                    } else {
                        rt.block_on(svc.translate_selection(&mut doc_clone, &ids, &glossary))
                    };
                    match res {
                        Ok(summary) => Ok((doc_clone, summary)),
                        Err(e) => Err(e.to_string()),
                    }
                }
                Err(e) => Err(e.to_string()),
            };
            let _ = tx.send(BilingualJobOutcome::Translate(outcome));
        });
        state.last_banner = None;
        state.active_job = Some(BilingualJob { label, progress, rx });
        return Ok(json!({ "started": true, "async": true }));
    }

    let svc = bilingual_llm::TranslationService::new(provider, cache);
    let rt = shared_runtime()?;
    let summary = if all {
        rt.block_on(svc.translate_all(&mut state.doc, &glossary))
    } else {
        rt.block_on(svc.translate_selection(&mut state.doc, &ids, &glossary))
    }
    .map_err(|e| CmdError::Failed(e.to_string()))?;

    sync_all_translated_paras(state, &mut s.doc);

    Ok(json!({
        "translated": summary.translated,
        "cached": summary.cached,
        "skipped": summary.skipped,
        "failed": summary.failed,
        "warnings": summary.warnings,
    }))
}

fn sync_all_translated_paras(state: &mut BilingualState, active_doc: &mut wordcraft_doc::Document) {
    for idx in 0..state.doc.paragraphs.len() {
        let tgt_lang = state.doc.paragraphs[idx].source.unwrap_or(Lang::En).other();
        let full = state.doc.paragraphs[idx].side(tgt_lang).full_text();
        if !full.is_empty() {
            state.sync_wordcraft_para(active_doc, idx, tgt_lang, &full);
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn cmd_translate(_s: &mut Session, _p: &Value) -> CmdResult {
    Err(CmdError::Disabled("bilingual.translate is not supported on wasm".into()))
}

#[cfg(not(target_arch = "wasm32"))]
fn cmd_edit(s: &mut Session, p: &Value) -> CmdResult {
    let ids = parse_para_id_list(p.get("para_ids"))?;
    if ids.is_empty() {
        return Err(CmdError::Params("expected non-empty `para_ids`".into()));
    }
    let instruction = p
        .get("instruction")
        .and_then(Value::as_str)
        .filter(|t| !t.trim().is_empty())
        .ok_or_else(|| CmdError::Params("missing non-empty `instruction`".into()))?
        .to_string();
    let async_mode = p.get("async").and_then(Value::as_bool).unwrap_or(false);
    let requested_provider = p.get("provider").and_then(Value::as_str);

    let Some(state) = s.bilingual.as_mut() else {
        return Err(CmdError::Disabled("no bilingual pair is open".into()));
    };
    if async_mode && state.active_job.is_some() {
        return Err(CmdError::Failed("a translation or AI edit job is already running".into()));
    }

    let provider = resolve_provider(state, requested_provider, false)?;
    let cache = state.cache.clone();
    let glossary = state.global_glossary.clone();

    if async_mode {
        let progress = std::sync::Arc::new(BilingualJobProgress {
            completed: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            total: ids.len(),
            provider: provider.name().to_string(),
            started_at: std::time::Instant::now(),
        });
        let mut doc_clone = state.doc.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let outcome = match shared_runtime() {
                Ok(rt) => {
                    let svc = bilingual_llm::TranslationService::new(provider, cache);
                    match rt.block_on(svc.ai_edit(&mut doc_clone, &ids, &instruction, &glossary)) {
                        Ok(staged) => {
                            let staged_ids: Vec<String> = ids
                                .iter()
                                .filter(|id| doc_clone.get(**id).is_some_and(|para| para.status == ParaStatus::PendingEdit))
                                .map(Uuid::to_string)
                                .collect();
                            Ok((doc_clone, staged_ids, staged))
                        }
                        Err(e) => Err(e.to_string()),
                    }
                }
                Err(e) => Err(e.to_string()),
            };
            let _ = tx.send(BilingualJobOutcome::Edit(outcome));
        });
        state.last_banner = None;
        state.active_job = Some(BilingualJob { label: "AI Edit".to_string(), progress, rx });
        return Ok(json!({ "started": true, "async": true }));
    }

    let svc = bilingual_llm::TranslationService::new(provider, cache);
    let rt = shared_runtime()?;
    let staged = rt.block_on(svc.ai_edit(&mut state.doc, &ids, &instruction, &glossary)).map_err(|e| CmdError::Failed(e.to_string()))?;

    let staged_ids: Vec<String> =
        ids.iter().filter(|id| state.doc.get(**id).is_some_and(|para| para.status == ParaStatus::PendingEdit)).map(Uuid::to_string).collect();
    Ok(json!({
        "staged": staged,
        "para_ids": staged_ids,
        "status": "pending_edit",
    }))
}

#[cfg(target_arch = "wasm32")]
fn cmd_edit(_s: &mut Session, _p: &Value) -> CmdResult {
    Err(CmdError::Disabled("bilingual.edit is not supported on wasm".into()))
}

fn cmd_approve_edit(s: &mut Session, p: &Value) -> CmdResult {
    let id = parse_para_id(p, "para_id")?;
    let Some(state) = s.bilingual.as_mut() else {
        return Err(CmdError::Disabled("no bilingual pair is open".into()));
    };
    let Some(idx) = state.doc.index_of(id) else {
        return Err(CmdError::Failed(format!("paragraph not found: {id}")));
    };
    if !state.doc.paragraphs[idx].approve_pending_edit(idx + 1) {
        return Err(CmdError::Failed(format!("paragraph {id} has no pending edit")));
    }
    let en_full = state.doc.paragraphs[idx].en.full_text();
    let ko_full = state.doc.paragraphs[idx].ko.full_text();
    state.sync_wordcraft_para(&mut s.doc, idx, Lang::En, &en_full);
    state.sync_wordcraft_para(&mut s.doc, idx, Lang::Ko, &ko_full);

    Ok(json!({
        "para_id": id.to_string(),
        "status": "synced",
        "en": en_full,
        "ko": ko_full,
    }))
}

fn cmd_reject_edit(s: &mut Session, p: &Value) -> CmdResult {
    let id = parse_para_id(p, "para_id")?;
    let Some(state) = s.bilingual.as_mut() else {
        return Err(CmdError::Disabled("no bilingual pair is open".into()));
    };
    let Some(para) = state.doc.get_mut(id) else {
        return Err(CmdError::Failed(format!("paragraph not found: {id}")));
    };
    if !para.reject_pending_edit() {
        return Err(CmdError::Failed(format!("paragraph {id} has no pending edit")));
    }
    Ok(json!({ "para_id": id.to_string(), "status": status_key(&para.status) }))
}

fn cmd_mark_reviewed(s: &mut Session, p: &Value) -> CmdResult {
    let id = parse_para_id(p, "para_id")?;
    let Some(state) = s.bilingual.as_mut() else {
        return Err(CmdError::Disabled("no bilingual pair is open".into()));
    };
    let Some(para) = state.doc.get_mut(id) else {
        return Err(CmdError::Failed(format!("paragraph not found: {id}")));
    };
    if !para.mark_reviewed() {
        return Err(CmdError::Failed("only synced or manual paragraphs can be marked reviewed".into()));
    }
    Ok(json!({ "para_id": id.to_string(), "reviewed": true }))
}

fn cmd_list_pending(s: &mut Session, _p: &Value) -> CmdResult {
    let Some(state) = s.bilingual.as_ref() else {
        return Err(CmdError::Disabled("no bilingual pair is open".into()));
    };
    let items: Vec<Value> = state
        .doc
        .paragraphs
        .iter()
        .enumerate()
        .filter(|(_, para)| matches!(para.status, ParaStatus::PendingEdit | ParaStatus::Stale(_) | ParaStatus::Untranslated))
        .map(|(idx, para)| para_to_json(idx, para))
        .collect();
    Ok(json!({ "pending": items, "counts": state.doc.counts() }))
}

fn cmd_glossary_get(s: &mut Session, _p: &Value) -> CmdResult {
    let Some(state) = s.bilingual.as_ref() else {
        return Err(CmdError::Disabled("no bilingual pair is open".into()));
    };
    Ok(json!({
        "global": state.global_glossary.entries,
        "document": state.doc.doc_glossary,
        "suggestions": state.pending_suggestions,
    }))
}

fn cmd_glossary_suggest(s: &mut Session, p: &Value) -> CmdResult {
    let en = p
        .get("en")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| CmdError::Params("missing non-empty `en`".into()))?;
    let ko = p
        .get("ko")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| CmdError::Params("missing non-empty `ko`".into()))?;
    let Some(state) = s.bilingual.as_mut() else {
        return Err(CmdError::Disabled("no bilingual pair is open".into()));
    };
    if state.edit_tracker.is_ignored(en, ko) {
        return Ok(json!({ "suggested": false, "reason": "ignored" }));
    }
    if !state.pending_suggestions.iter().any(|x| x.en == en && x.ko == ko) {
        state.pending_suggestions.push(GlossarySuggestion { en: en.to_string(), ko: ko.to_string(), count: 1 });
    }
    Ok(json!({ "suggested": true, "en": en, "ko": ko }))
}

fn cmd_glossary_add(s: &mut Session, p: &Value) -> CmdResult {
    let en = p
        .get("en")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| CmdError::Params("missing non-empty `en`".into()))?;
    let ko = p
        .get("ko")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| CmdError::Params("missing non-empty `ko`".into()))?;
    let note = p.get("note").and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty());
    let case_sensitive = p.get("case_sensitive").and_then(Value::as_bool).unwrap_or(false);
    let scope = match p.get("scope").and_then(Value::as_str).unwrap_or("document") {
        "global" => Scope::Global,
        _ => Scope::Document,
    };
    let mut entry = GlossaryEntry::new(en, ko, scope).case_sensitive(case_sensitive);
    if let Some(n) = note {
        entry = entry.with_note(n);
    }

    let Some(state) = s.bilingual.as_mut() else {
        return Err(CmdError::Disabled("no bilingual pair is open".into()));
    };
    match scope {
        Scope::Global => {
            state.global_glossary.entries.push(entry.clone());
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(store) = state.glossary_store.as_ref()
                && let Ok(guard) = store.lock()
            {
                let _ = guard.upsert(&entry);
            }
        }
        Scope::Document => state.doc.doc_glossary.push(entry.clone()),
    }
    state.pending_suggestions.retain(|x| !(x.en == en && x.ko == ko));
    Ok(json!({ "added": true, "entry": entry }))
}

fn cmd_glossary_ignore(s: &mut Session, p: &Value) -> CmdResult {
    let en = p.get("en").and_then(Value::as_str).unwrap_or("").trim();
    let ko = p.get("ko").and_then(Value::as_str).unwrap_or("").trim();
    let Some(state) = s.bilingual.as_mut() else {
        return Err(CmdError::Disabled("no bilingual pair is open".into()));
    };
    state.edit_tracker.ignore(en, ko);
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(store) = state.glossary_store.as_ref()
        && let Ok(guard) = store.lock()
    {
        let _ = guard.mark_ignored(en, ko);
    }
    state.pending_suggestions.retain(|x| !(x.en == en && x.ko == ko));
    Ok(json!({ "ignored": true, "en": en, "ko": ko }))
}

fn cmd_toggle_view(s: &mut Session, p: &Value) -> CmdResult {
    let Some(state) = s.bilingual.as_mut() else {
        return Err(CmdError::Disabled("no bilingual pair is open".into()));
    };
    if let Some(v) = p.get("sync_scroll").and_then(Value::as_bool) {
        state.sync_scroll = v;
    }
    if let Some(v) = p.get("sync_selection").and_then(Value::as_bool) {
        state.sync_selection = v;
    }
    if let Some(v) = p.get("show_sent_ids").and_then(Value::as_bool) {
        state.show_sent_ids = v;
    }
    if let Some(v) = p.get("internal_provider_only").and_then(Value::as_bool) {
        state.doc.internal_provider_only = v;
    }
    if let Some(prov) = p.get("active_provider").and_then(Value::as_str) {
        state.active_provider = prov.to_string();
    }
    if p.get("dismiss_banner").and_then(Value::as_bool).unwrap_or(false) {
        state.last_banner = None;
    }
    Ok(json!({
        "sync_scroll": state.sync_scroll,
        "sync_selection": state.sync_selection,
        "show_sent_ids": state.show_sent_ids,
        "internal_provider_only": state.doc.internal_provider_only,
        "active_provider": state.active_provider,
    }))
}

fn cmd_switch_side(s: &mut Session, _p: &Value) -> CmdResult {
    let Some(state) = s.bilingual.as_mut() else {
        return Err(CmdError::Disabled("no bilingual pair is open".into()));
    };
    std::mem::swap(&mut s.doc, &mut state.partner_doc);
    state.active_lang = state.active_lang.other();
    state.partner_rev = state.partner_rev.wrapping_add(1);
    let active_lang = state.active_lang.code();
    let chars = count_chars(&s.doc.plain_text(StoryRef::Body));
    s.sel.anchor = s.doc.start_of(StoryRef::Body);
    s.sel.focus = s.sel.anchor.clone();
    s.touch();
    Ok(json!({ "active_lang": active_lang, "chars": chars }))
}

fn cmd_assistant_pane(s: &mut Session, p: &Value) -> CmdResult {
    s.view.bilingual_pane = p.get("value").and_then(Value::as_bool).unwrap_or(!s.view.bilingual_pane);
    Ok(json!({ "open": s.view.bilingual_pane }))
}

#[cfg(not(target_arch = "wasm32"))]
fn cmd_translate_selection(s: &mut Session, p: &Value) -> CmdResult {
    let ids: Vec<String> = {
        let Some(state) = s.bilingual.as_ref() else {
            return Err(CmdError::Disabled("no bilingual pair is open".into()));
        };
        let a_idx = flat_para_index(&s.doc, &s.sel.anchor);
        let f_idx = flat_para_index(&s.doc, &s.sel.focus);
        let (start, end) = match (a_idx, f_idx) {
            (Some(a), Some(f)) => (a.min(f), a.max(f)),
            (Some(i), None) | (None, Some(i)) => (i, i),
            (None, None) => return Err(CmdError::Failed("place the caret in a body paragraph to translate".into())),
        };
        (start..=end).filter_map(|i| state.doc.paragraphs.get(i).map(|para| para.id.to_string())).collect()
    };
    if ids.is_empty() {
        return Err(CmdError::Failed("no aligned paragraphs found in selection".into()));
    }
    let mut forwarded = json!({ "para_ids": ids });
    if let Some(a) = p.get("async").and_then(Value::as_bool) {
        forwarded["async"] = json!(a);
    }
    if let Some(prov) = p.get("provider").and_then(Value::as_str) {
        forwarded["provider"] = json!(prov);
    }
    cmd_translate(s, &forwarded)
}

#[cfg(target_arch = "wasm32")]
fn cmd_translate_selection(_s: &mut Session, _p: &Value) -> CmdResult {
    Err(CmdError::Disabled("bilingual.translateSelection is not supported on wasm".into()))
}

fn cmd_clear_cache(s: &mut Session, _p: &Value) -> CmdResult {
    let Some(state) = s.bilingual.as_mut() else {
        return Err(CmdError::Disabled("no bilingual pair is open".into()));
    };
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(cache) = state.cache.as_ref()
        && let Ok(guard) = cache.lock()
    {
        guard.clear().map_err(|e| CmdError::Failed(e.to_string()))?;
    }
    state.last_banner = Some(("Translation cache cleared".to_string(), false));
    Ok(json!({ "cleared": true }))
}

#[cfg(not(target_arch = "wasm32"))]
fn cmd_glossary_export_csv(s: &mut Session, p: &Value) -> CmdResult {
    let raw_path = p.get("path").and_then(Value::as_str).ok_or_else(|| CmdError::Params("missing `path`".into()))?;
    crate::file_access::check_write(raw_path).map_err(CmdError::Failed)?;
    let scope = p.get("scope").and_then(Value::as_str).unwrap_or("all");
    let Some(state) = s.bilingual.as_ref() else {
        return Err(CmdError::Disabled("no bilingual pair is open".into()));
    };
    let glossary = match scope {
        "document" => Glossary::new(state.doc.doc_glossary.clone()),
        "global" => state.global_glossary.clone(),
        _ => Glossary::merged(&state.global_glossary.entries, &state.doc.doc_glossary),
    };
    let count = glossary.entries.len();
    std::fs::write(raw_path, glossary.to_csv()).map_err(|e| CmdError::Failed(e.to_string()))?;
    Ok(json!({ "exported": count, "path": raw_path }))
}

#[cfg(target_arch = "wasm32")]
fn cmd_glossary_export_csv(_s: &mut Session, _p: &Value) -> CmdResult {
    Err(CmdError::Disabled("bilingual.glossaryExportCsv is not supported on wasm".into()))
}

#[cfg(not(target_arch = "wasm32"))]
fn cmd_glossary_import_csv(s: &mut Session, p: &Value) -> CmdResult {
    let raw_path = p.get("path").and_then(Value::as_str).ok_or_else(|| CmdError::Params("missing `path`".into()))?;
    crate::file_access::check_read(raw_path).map_err(CmdError::Failed)?;
    let scope = match p.get("scope").and_then(Value::as_str).unwrap_or("document") {
        "global" => Scope::Global,
        _ => Scope::Document,
    };
    let csv = std::fs::read_to_string(raw_path).map_err(|e| CmdError::Failed(e.to_string()))?;
    let parsed = Glossary::from_csv(&csv, scope).map_err(|e| CmdError::Failed(e.to_string()))?;
    let Some(state) = s.bilingual.as_mut() else {
        return Err(CmdError::Disabled("no bilingual pair is open".into()));
    };
    let mut imported = 0usize;
    for entry in parsed.entries {
        let target = match scope {
            Scope::Global => &mut state.global_glossary.entries,
            Scope::Document => &mut state.doc.doc_glossary,
        };
        if !target.iter().any(|e| e.en == entry.en && e.ko == entry.ko) {
            target.push(entry.clone());
            imported += 1;
            if scope == Scope::Global
                && let Some(store) = state.glossary_store.as_ref()
                && let Ok(guard) = store.lock()
            {
                let _ = guard.upsert(&entry);
            }
        }
    }
    Ok(json!({ "imported": imported, "scope": if scope == Scope::Global { "global" } else { "document" } }))
}

#[cfg(target_arch = "wasm32")]
fn cmd_glossary_import_csv(_s: &mut Session, _p: &Value) -> CmdResult {
    Err(CmdError::Disabled("bilingual.glossaryImportCsv is not supported on wasm".into()))
}

fn parse_para_id_list(v: Option<&Value>) -> Result<Vec<ParaId>, CmdError> {
    let Some(arr) = v.and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let raw = item.as_str().ok_or_else(|| CmdError::Params("expected string UUID in `para_ids`".into()))?;
        let id = Uuid::parse_str(raw).map_err(|e| CmdError::Params(format!("invalid para_id `{raw}`: {e}")))?;
        out.push(id);
    }
    Ok(out)
}

impl Session {
    /// Synchronize `BilingualState` after any mutating WordCraft canvas command.
    pub(crate) fn sync_bilingual_from_active_doc(&mut self) {
        if let Some(state) = self.bilingual.as_mut() {
            state.sync_from_active_doc(&self.doc, &self.sel.focus);
        }
    }

    /// Poll an in-flight background translation or AI edit job without blocking the UI thread.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn poll_bilingual_job(&mut self) -> Option<Result<Value, String>> {
        let outcome = {
            let state = self.bilingual.as_mut()?;
            let job = state.active_job.as_ref()?;
            match job.rx.try_recv() {
                Ok(out) => {
                    state.active_job = None;
                    out
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    state.active_job = None;
                    return Some(Err("bilingual background job terminated unexpectedly".to_string()));
                }
            }
        };

        match outcome {
            BilingualJobOutcome::Translate(Ok((updated_doc, summary))) => {
                self.checkpoint("Bilingual Translate");
                let msg = format!("Translated {} paragraph(s) ({} cached, {} failed)", summary.translated, summary.cached, summary.failed);
                if let Some(state) = self.bilingual.as_mut() {
                    state.doc = updated_doc;
                    sync_all_translated_paras(state, &mut self.doc);
                    state.last_banner = Some((msg, summary.failed > 0 && summary.translated == 0 && summary.cached == 0));
                }
                self.touch();
                Some(Ok(json!({
                    "kind": "translate",
                    "translated": summary.translated,
                    "cached": summary.cached,
                    "skipped": summary.skipped,
                    "failed": summary.failed,
                    "warnings": summary.warnings,
                })))
            }
            BilingualJobOutcome::Edit(Ok((updated_doc, staged_ids, staged))) => {
                let msg = format!("Staged AI edit for {staged} paragraph(s) — review in Translation Assistant");
                if let Some(state) = self.bilingual.as_mut() {
                    state.doc = updated_doc;
                    state.last_banner = Some((msg, false));
                }
                Some(Ok(json!({
                    "kind": "edit",
                    "staged": staged,
                    "para_ids": staged_ids,
                })))
            }
            BilingualJobOutcome::Translate(Err(e)) | BilingualJobOutcome::Edit(Err(e)) => {
                if let Some(state) = self.bilingual.as_mut() {
                    state.last_banner = Some((e.clone(), true));
                }
                Some(Err(e))
            }
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use bilingual_core::{Lang, ParaStatus};
    use bilingual_llm::MockProvider;
    use serde_json::json;
    use wordcraft_doc::{CharProps, Document, Paragraph as DocPara};

    use crate::Session;

    fn sample_session() -> Session {
        let mut doc = Document::new();
        doc.body = vec![
            Arc::new(wordcraft_doc::Block::Para(DocPara::with_text("1.1 Purpose of this agreement.", CharProps::default()))),
            Arc::new(wordcraft_doc::Block::Para(DocPara::with_text("2.1 Confidential information shall be kept secret.", CharProps::default()))),
            Arc::new(wordcraft_doc::Block::Para(DocPara::with_text("3.1 Payment is due within 30 days.", CharProps::default()))),
        ];
        Session::new(doc)
    }

    #[test]
    fn bilingual_ai_edit_approve_and_single_undo_reverts_both_sides() {
        let mut s = sample_session();
        s.run("bilingual.init", &json!({"lang": "en"})).unwrap();

        let p3_id = s.bilingual.as_ref().unwrap().doc.paragraphs[2].id.to_string();
        let mock = Arc::new(MockProvider::new("foundry", "mini", true));
        mock.push_json(
            json!({
                "paragraphs": [{
                    "id": p3_id,
                    "en": [{ "sid": "3.1", "text": "Payment is due within 45 days." }],
                    "ko": [{ "sid": "3.1", "text": "대금 지급 기한은 45일 이내로 한다." }]
                }]
            })
            .to_string(),
        );
        s.bilingual.as_mut().unwrap().provider_override = Some(mock);

        // Edit Korean side first ("3장 한국어 수정분을 영어에 반영해줘").
        s.run("bilingual.setText", &json!({"para_id": p3_id, "lang": "ko", "text": "3.1 대금 지급 기한은 45일 이내로 한다."})).unwrap();
        let en_before = s.bilingual.as_ref().unwrap().doc.paragraphs[2].en.text.clone();
        assert_eq!(en_before, "Payment is due within 30 days.");

        s.run("bilingual.edit", &json!({"para_ids": [p3_id], "instruction": "3장 한국어 수정분을 영어에 반영해줘"})).unwrap();
        let pending = s.run("bilingual.listPending", &json!({})).unwrap();
        assert!(pending["pending"].as_array().unwrap().iter().any(|x| x["id"] == p3_id && x["status_key"] == "pending_edit"));

        // Approve applies to BOTH EN and KO documents in one undo step.
        s.run("bilingual.approveEdit", &json!({"para_id": p3_id})).unwrap();
        assert_eq!(s.bilingual.as_ref().unwrap().doc.paragraphs[2].status, ParaStatus::Synced);
        assert_eq!(s.bilingual.as_ref().unwrap().doc.paragraphs[2].en.text, "Payment is due within 45 days.");
        assert_eq!(s.bilingual.as_ref().unwrap().doc.paragraphs[2].ko.text, "대금 지급 기한은 45일 이내로 한다.");

        // ONE undo reverts BOTH EN and KO documents atomically.
        assert!(s.undo());
        assert_eq!(s.bilingual.as_ref().unwrap().doc.paragraphs[2].status, ParaStatus::PendingEdit);
        assert_eq!(s.bilingual.as_ref().unwrap().doc.paragraphs[2].en.text, "Payment is due within 30 days.");
        let en_doc_para = s.doc.body[2].as_para().unwrap().plain_text();
        assert_eq!(en_doc_para, "3.1 Payment is due within 30 days.");
    }

    #[test]
    fn glossary_suggest_does_not_add_until_human_approves() {
        let mut s = sample_session();
        s.run("bilingual.init", &json!({"lang": "en"})).unwrap();
        s.run("bilingual.glossarySuggest", &json!({"en": "shall", "ko": "하여야 한다"})).unwrap();
        let g = s.run("bilingual.glossaryGet", &json!({})).unwrap();
        assert!(g["document"].as_array().unwrap().is_empty());
        assert_eq!(g["suggestions"].as_array().unwrap().len(), 1);

        s.run("bilingual.glossaryAdd", &json!({"en": "shall", "ko": "하여야 한다", "scope": "document"})).unwrap();
        let g2 = s.run("bilingual.glossaryGet", &json!({})).unwrap();
        assert_eq!(g2["document"].as_array().unwrap().len(), 1);
        assert!(g2["suggestions"].as_array().unwrap().is_empty());
    }

    #[test]
    fn save_pair_respects_automation_roots() {
        let dir = std::env::temp_dir().join(format!("naranhi_engine_roots_{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = sample_session();
        s.run("bilingual.init", &json!({"lang": "en"})).unwrap();

        let roots = crate::file_access::AutomationRoots::new(Some(&dir), Some(&dir)).unwrap().unwrap();
        let outside = std::env::temp_dir().join("outside_naranhi_test.docx");
        let inside = dir.join("Contract.docx");
        crate::file_access::confine(Some(&roots), || {
            assert!(s.run("bilingual.savePair", &json!({"path": outside.to_string_lossy()})).is_err());
            let saved = s.run("bilingual.savePair", &json!({"path": inside.to_string_lossy()})).unwrap();
            assert!(Path::new(saved["en_path"].as_str().unwrap()).exists());
            assert!(Path::new(saved["ko_path"].as_str().unwrap()).exists());
            assert_eq!(s.bilingual.as_ref().unwrap().active_lang, Lang::En);
        });

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn canvas_edits_sync_bilingual_stale_and_newline_mirroring() {
        let mut s = sample_session();
        s.run("bilingual.init", &json!({"lang": "en"})).unwrap();
        let p1_id = s.bilingual.as_ref().unwrap().doc.paragraphs[0].id.to_string();
        // Translate paragraph 0 so it enters `Synced` state.
        let mock = Arc::new(MockProvider::new("foundry", "mini", true));
        mock.push_json(
            json!({
                "paragraphs": [{
                    "id": p1_id,
                    "target": [{ "sid": "1.1", "text": "본 계약의 목적." }]
                }]
            })
            .to_string(),
        );
        s.bilingual.as_mut().unwrap().provider_override = Some(mock);
        s.run("bilingual.translate", &json!({"para_ids": [p1_id]})).unwrap();
        assert_eq!(s.bilingual.as_ref().unwrap().doc.paragraphs[0].status, ParaStatus::Synced);

        // Type directly into the active WordCraft canvas via `text.insert`.
        s.run("text.insert", &json!({"text": "Updated "})).unwrap();
        assert_eq!(s.bilingual.as_ref().unwrap().doc.paragraphs[0].status, ParaStatus::Stale(Lang::En));

        // Insert a new paragraph via `text.newParagraph` and verify both BilingualDoc and partner_doc mirror it.
        let before_count = s.bilingual.as_ref().unwrap().doc.paragraphs.len();
        s.run("text.newParagraph", &json!({})).unwrap();
        let state = s.bilingual.as_ref().unwrap();
        assert_eq!(state.doc.paragraphs.len(), before_count + 1);
        assert_eq!(state.partner_doc.body.len(), before_count + 1);
    }

    #[test]
    fn glossary_store_persists_global_entries_and_ignored_suggestions() {
        let store = Arc::new(std::sync::Mutex::new(bilingual_llm::GlossaryStore::open_in_memory().unwrap()));
        let mut s = sample_session();
        s.run("bilingual.init", &json!({"lang": "en"})).unwrap();
        s.bilingual.as_mut().unwrap().attach_stores(None, Some(Arc::clone(&store)));

        s.run("bilingual.glossaryAdd", &json!({"en": "Indemnify", "ko": "면책하다", "scope": "global"})).unwrap();
        s.run("bilingual.glossaryIgnore", &json!({"en": "Party", "ko": "당사자"})).unwrap();

        let listed = store.lock().unwrap().list().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].en, "Indemnify");
        assert!(store.lock().unwrap().is_ignored("Party", "당사자").unwrap());
    }

    #[test]
    fn async_translate_completes_via_poll_bilingual_job() {
        let mut s = sample_session();
        s.run("bilingual.init", &json!({"lang": "en"})).unwrap();
        let p1_id = s.bilingual.as_ref().unwrap().doc.paragraphs[0].id.to_string();

        let mock = Arc::new(MockProvider::new("foundry", "mini", true));
        mock.push_json(
            json!({
                "paragraphs": [{
                    "id": p1_id,
                    "target": [{ "sid": "1.1", "text": "본 계약의 목적." }]
                }]
            })
            .to_string(),
        );
        s.bilingual.as_mut().unwrap().provider_override = Some(mock);

        let started = s.run("bilingual.translate", &json!({"para_ids": [p1_id], "async": true})).unwrap();
        assert_eq!(started["started"], json!(true));

        let mut polled = None;
        for _ in 0..100 {
            if let Some(res) = s.poll_bilingual_job() {
                polled = Some(res);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let res = polled.expect("async job finished").unwrap();
        assert_eq!(res["translated"], json!(1));
        assert_eq!(s.bilingual.as_ref().unwrap().doc.paragraphs[0].status, ParaStatus::Synced);
        assert_eq!(s.bilingual.as_ref().unwrap().doc.paragraphs[0].ko.text, "본 계약의 목적.");
    }

    #[test]
    fn file_open_and_ctrl_s_auto_pair_roundtrip() {
        let dir = std::env::temp_dir().join(format!("naranhi_auto_pair_{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = sample_session();
        s.run("bilingual.init", &json!({"lang": "en"})).unwrap();
        let base_path = dir.join("Master_Agreement.docx");

        let saved = s.run("file.save", &json!({"path": base_path.to_string_lossy()})).unwrap();
        assert_eq!(saved["saved"], json!(true));
        let ko_path = saved["ko_path"].as_str().unwrap().to_string();
        assert!(Path::new(saved["en_path"].as_str().unwrap()).exists());
        assert!(Path::new(&ko_path).exists());

        let mut s2 = Session::new(Document::new());
        s2.run("file.open", &json!({"path": ko_path})).unwrap();
        let bi = s2.bilingual.as_ref().expect("file.open auto-attaches bilingual pair");
        assert_eq!(bi.active_lang, Lang::Ko);
        assert_eq!(bi.doc.paragraphs.len(), 3);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn translate_selection_and_glossary_csv_and_clear_cache() {
        let dir = std::env::temp_dir().join(format!("naranhi_csv_cache_{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = sample_session();
        s.run("bilingual.init", &json!({"lang": "en"})).unwrap();
        let cache = Arc::new(std::sync::Mutex::new(bilingual_llm::TranslationCache::open_in_memory().unwrap()));
        s.bilingual.as_mut().unwrap().attach_stores(Some(cache), None);

        let p1_id = s.bilingual.as_ref().unwrap().doc.paragraphs[0].id.to_string();
        let mock = Arc::new(MockProvider::new("foundry", "mini", true));
        mock.push_json(
            json!({
                "paragraphs": [{
                    "id": p1_id,
                    "target": [{ "sid": "1.1", "text": "본 계약의 목적." }]
                }]
            })
            .to_string(),
        );
        s.bilingual.as_mut().unwrap().provider_override = Some(mock);

        // Caret is at paragraph 0 by default -> translateSelection translates paragraph 0.
        let tr = s.run("bilingual.translateSelection", &json!({})).unwrap();
        assert_eq!(tr["translated"], json!(1));
        assert_eq!(s.bilingual.as_ref().unwrap().doc.paragraphs[0].ko.text, "본 계약의 목적.");

        // Glossary CSV export & re-import into a fresh session.
        s.run("bilingual.glossaryAdd", &json!({"en": "Confidential", "ko": "기밀", "scope": "document"})).unwrap();
        let csv_path = dir.join("glossary.csv");
        let exp = s.run("bilingual.glossaryExportCsv", &json!({"path": csv_path.to_string_lossy()})).unwrap();
        assert_eq!(exp["exported"], json!(1));

        let mut s2 = sample_session();
        s2.run("bilingual.init", &json!({"lang": "en"})).unwrap();
        let imp = s2.run("bilingual.glossaryImportCsv", &json!({"path": csv_path.to_string_lossy(), "scope": "document"})).unwrap();
        assert_eq!(imp["imported"], json!(1));

        // Clear cache succeeds cleanly.
        let clr = s.run("bilingual.clearCache", &json!({})).unwrap();
        assert_eq!(clr["cleared"], json!(true));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn active_para_range_and_para_path_at_roundtrip() {
        let s = sample_session();
        let (p0, _) = crate::bilingual::para_path_at(&s.doc, 0).expect("para 0");
        let (p2, p2_len) = crate::bilingual::para_path_at(&s.doc, 2).expect("para 2");
        let sel = crate::doc_state::Selection {
            anchor: wordcraft_doc::Pos::new(wordcraft_doc::StoryRef::Body, p2.clone(), p2_len),
            focus: wordcraft_doc::Pos::new(wordcraft_doc::StoryRef::Body, p0.clone(), 0),
        };
        assert_eq!(crate::bilingual::active_para_range(&s.doc, &sel), Some((0, 2)));
        assert_eq!(crate::bilingual::flat_para_index(&s.doc, &sel.focus), Some(0));
        assert_eq!(crate::bilingual::flat_para_index(&s.doc, &sel.anchor), Some(2));
    }

    #[test]
    fn sync_from_active_doc_and_bookmark_preservation() {
        let mut s = sample_session();
        s.run("bilingual.init", &json!({"lang": "en"})).unwrap();
        let p0_id = s.bilingual.as_ref().unwrap().doc.paragraphs[0].id.to_string();
        let p2_id = s.bilingual.as_ref().unwrap().doc.paragraphs[2].id.to_string();

        // Embed a bookmark on paragraph 0, then replace text via bilingual.setText -> bookmark must survive.
        let p0_para = std::sync::Arc::make_mut(&mut s.doc.body[0]);
        if let wordcraft_doc::Block::Para(p) = p0_para {
            p.objects = vec![
                wordcraft_doc::InlineObject::BookmarkStart { name: "_bw_keep".into() },
                wordcraft_doc::InlineObject::BookmarkEnd { name: "_bw_keep".into() },
            ];
            p.text = format!("{}1.1 Purpose of this agreement.{}", wordcraft_doc::para::OBJ, wordcraft_doc::para::OBJ);
            p.runs = vec![
                wordcraft_doc::Run { len: wordcraft_doc::para::OBJ.len_utf8(), props: p.mark.clone() },
                wordcraft_doc::Run { len: "1.1 Purpose of this agreement.".len(), props: p.mark.clone() },
                wordcraft_doc::Run { len: wordcraft_doc::para::OBJ.len_utf8(), props: p.mark.clone() },
            ];
            p.touch();
        }
        s.run("bilingual.setText", &json!({"para_id": p0_id, "lang": "en", "text": "1.1 Updated purpose."})).unwrap();
        let kept = s.doc.body[0]
            .as_para()
            .unwrap()
            .objects
            .iter()
            .any(|o| matches!(o, wordcraft_doc::InlineObject::BookmarkStart { name } if name == "_bw_keep"));
        assert!(kept, "bookmark must be preserved across bilingual.setText");

        // Remove paragraph 1 directly in active doc (not at caret 0) -> p0 and p2 IDs stay aligned.
        s.doc.body.remove(1);
        s.sync_bilingual_from_active_doc();
        let ids: Vec<String> = s.bilingual.as_ref().unwrap().doc.paragraphs.iter().map(|p| p.id.to_string()).collect();
        assert_eq!(ids, vec![p0_id, p2_id]);
    }
}
