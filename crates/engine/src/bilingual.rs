//! Bilingual EN/KR alignment state held alongside the active WordCraft editing session.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::AtomicUsize;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Mutex, mpsc};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;

use bilingual_core::{BilingualDoc, EditHistoryTracker, Glossary, GlossarySuggestion, Lang, ParaStatus, extract_prefix};
use wordcraft_doc::para::OBJ;
use wordcraft_doc::{Block, Blocks, Document, Paragraph as DocParagraph, Pos, Run, StoryRef};

use crate::doc_state::Selection;

/// Snapshot of bilingual state captured inside `Undo` so approving a dual-language AI edit
/// reverts BOTH English and Korean documents in a single Undo step.
#[derive(Clone)]
pub struct BilingualSnapshot {
    pub doc: BilingualDoc,
    pub partner_doc: Document,
    pub active_lang: Lang,
}

#[cfg(not(target_arch = "wasm32"))]
pub enum BilingualJobOutcome {
    Translate(Result<(BilingualDoc, bilingual_llm::TranslateSummary), String>),
    Edit(Result<(BilingualDoc, Vec<String>, usize), String>),
}

#[cfg(not(target_arch = "wasm32"))]
pub struct BilingualJobProgress {
    pub completed: Arc<AtomicUsize>,
    pub total: usize,
    pub provider: String,
    pub started_at: Instant,
}

#[cfg(not(target_arch = "wasm32"))]
pub struct BilingualJob {
    pub label: String,
    pub progress: Arc<BilingualJobProgress>,
    pub rx: mpsc::Receiver<BilingualJobOutcome>,
}

/// Live bilingual state for a paired contract document.
pub struct BilingualState {
    pub doc: BilingualDoc,
    /// The document NOT currently mounted in `Session::doc`.
    pub partner_doc: Document,
    /// Monotonic revision bumped whenever `partner_doc` changes so UI page textures re-render only on change.
    pub partner_rev: u64,
    /// Which language side is currently mounted in `Session::doc`.
    pub active_lang: Lang,
    pub en_path: Option<PathBuf>,
    pub ko_path: Option<PathBuf>,
    pub global_glossary: Glossary,
    pub edit_tracker: EditHistoryTracker,
    pub pending_suggestions: Vec<GlossarySuggestion>,
    pub sync_scroll: bool,
    pub sync_selection: bool,
    pub show_sent_ids: bool,
    pub active_provider: String,
    pub available_providers: Vec<String>,
    pub last_banner: Option<(String, bool)>,
    #[cfg(not(target_arch = "wasm32"))]
    pub provider_override: Option<Arc<dyn bilingual_llm::Provider>>,
    #[cfg(not(target_arch = "wasm32"))]
    pub cache: Option<Arc<Mutex<bilingual_llm::TranslationCache>>>,
    #[cfg(not(target_arch = "wasm32"))]
    pub glossary_store: Option<Arc<Mutex<bilingual_llm::GlossaryStore>>>,
    #[cfg(not(target_arch = "wasm32"))]
    pub active_job: Option<BilingualJob>,
}

impl BilingualState {
    pub fn new(doc: BilingualDoc, partner_doc: Document, active_lang: Lang) -> Self {
        Self {
            doc,
            partner_doc,
            partner_rev: 1,
            active_lang,
            en_path: None,
            ko_path: None,
            global_glossary: Glossary::default(),
            edit_tracker: EditHistoryTracker::new(),
            pending_suggestions: Vec::new(),
            sync_scroll: true,
            sync_selection: true,
            show_sent_ids: false,
            active_provider: String::new(),
            available_providers: Vec::new(),
            last_banner: None,
            #[cfg(not(target_arch = "wasm32"))]
            provider_override: None,
            #[cfg(not(target_arch = "wasm32"))]
            cache: None,
            #[cfg(not(target_arch = "wasm32"))]
            glossary_store: None,
            #[cfg(not(target_arch = "wasm32"))]
            active_job: None,
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn attach_stores(
        &mut self,
        cache: Option<Arc<Mutex<bilingual_llm::TranslationCache>>>,
        glossary_store: Option<Arc<Mutex<bilingual_llm::GlossaryStore>>>,
    ) {
        self.cache = cache;
        if let Some(store) = glossary_store.as_ref()
            && let Ok(guard) = store.lock()
        {
            if let Ok(entries) = guard.list() {
                for entry in entries {
                    if !self.global_glossary.entries.iter().any(|e| e.en == entry.en && e.ko == entry.ko) {
                        self.global_glossary.entries.push(entry);
                    }
                }
            }
            for sug in &self.pending_suggestions {
                if guard.is_ignored(&sug.en, &sug.ko).unwrap_or(false) {
                    self.edit_tracker.ignore(&sug.en, &sug.ko);
                }
            }
            self.pending_suggestions.retain(|s| !self.edit_tracker.is_ignored(&s.en, &s.ko));
        }
        self.glossary_store = glossary_store;
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn attach_default_stores(&mut self) {
        if cfg!(test) {
            return;
        }
        if let Some(cfg_path) = bilingual_llm::AppConfig::default_config_path()
            && cfg_path.exists()
            && let Ok(cfg) = bilingual_llm::AppConfig::load_from_path(&cfg_path)
        {
            self.available_providers = cfg.provider_names();
            if self.active_provider.is_empty() {
                self.active_provider =
                    if !cfg.routing.full.is_empty() { cfg.routing.full } else { self.available_providers.first().cloned().unwrap_or_default() };
            }
        }
        let Some(dir) = bilingual_llm::AppConfig::default_data_dir() else {
            return;
        };
        let cache = match bilingual_llm::TranslationCache::open(&dir.join("cache.sqlite")) {
            Ok(c) => Some(Arc::new(Mutex::new(c))),
            Err(e) => {
                log::warn!("failed to open translation cache: {e}");
                None
            }
        };
        let glossary_store = match bilingual_llm::GlossaryStore::open(&dir.join("glossary.sqlite")) {
            Ok(g) => Some(Arc::new(Mutex::new(g))),
            Err(e) => {
                log::warn!("failed to open glossary store: {e}");
                None
            }
        };
        self.attach_stores(cache, glossary_store);
    }

    pub fn snapshot(&self) -> Arc<BilingualSnapshot> {
        Arc::new(BilingualSnapshot { doc: self.doc.clone(), partner_doc: self.partner_doc.clone(), active_lang: self.active_lang })
    }

    pub fn restore_snapshot(&mut self, snap: BilingualSnapshot) {
        self.doc = snap.doc;
        self.partner_doc = snap.partner_doc;
        self.partner_rev = self.partner_rev.wrapping_add(1);
        self.active_lang = snap.active_lang;
    }

    /// Reconcile `BilingualDoc` and `partner_doc` after a mutating WordCraft edit on `active_doc`.
    pub fn sync_from_active_doc(&mut self, active_doc: &Document, caret: &Pos) {
        let lang = self.active_lang;
        let old_len = self.doc.paragraphs.len();

        // Fast path for normal typing (single-paragraph edits): avoid cloning every paragraph string on each keystroke.
        if count_doc_paragraphs(active_doc) == old_len
            && let Some(idx) = flat_para_index(active_doc, caret)
            && let Some(para_node) = active_doc.para(StoryRef::Body, &caret.path)
            && let Some(para) = self.doc.paragraphs.get(idx)
        {
            let new_text = para_node.plain_text();
            if para.side(lang).full_text() == new_text {
                return;
            }
            self.apply_single_para_edit(idx, lang, new_text);
            return;
        }

        let new_texts = collect_doc_paragraphs(active_doc);
        let new_len = new_texts.len();

        let mut prefix = 0usize;
        while prefix < old_len && prefix < new_len && self.doc.paragraphs[prefix].side(lang).full_text() == new_texts[prefix] {
            prefix += 1;
        }
        let mut old_end = old_len;
        let mut new_end = new_len;
        while old_end > prefix && new_end > prefix && self.doc.paragraphs[old_end - 1].side(lang).full_text() == new_texts[new_end - 1] {
            old_end -= 1;
            new_end -= 1;
        }

        let old_mid = old_end - prefix;
        let new_mid = new_end - prefix;

        if new_mid > old_mid {
            let insert_count = new_mid - old_mid;
            let insert_at = prefix + old_mid;
            for offset in 0..insert_count {
                let text = new_texts[insert_at + offset].clone();
                self.doc.insert_paragraph_at(insert_at + offset, lang, text);
            }
            if active_doc.body.len() > self.partner_doc.body.len() {
                let body_delta = active_doc.body.len() - self.partner_doc.body.len();
                let insert_pos = insert_at.min(self.partner_doc.body.len());
                for _ in 0..body_delta {
                    self.partner_doc.body.insert(insert_pos, Arc::new(Block::Para(DocParagraph::new())));
                }
                self.partner_rev = self.partner_rev.wrapping_add(1);
            }
        } else if old_mid > new_mid {
            let remove_count = old_mid - new_mid;
            let remove_at = prefix + new_mid;
            for _ in 0..remove_count {
                if remove_at < self.doc.paragraphs.len() {
                    self.doc.paragraphs.remove(remove_at);
                }
            }
            if self.partner_doc.body.len() > active_doc.body.len() {
                let body_delta = self.partner_doc.body.len() - active_doc.body.len();
                for _ in 0..body_delta {
                    let rm = remove_at.min(self.partner_doc.body.len().saturating_sub(1));
                    if rm < self.partner_doc.body.len() {
                        self.partner_doc.body.remove(rm);
                    }
                }
                self.partner_rev = self.partner_rev.wrapping_add(1);
            }
        }

        let overlap = old_mid.min(new_mid);
        for offset in 0..overlap {
            let idx = prefix + offset;
            let new_text = new_texts[idx].clone();
            if self.doc.paragraphs.get(idx).is_some_and(|p| p.side(lang).full_text() == new_text) {
                continue;
            }
            self.apply_single_para_edit(idx, lang, new_text);
        }
    }

    fn apply_single_para_edit(&mut self, idx: usize, lang: Lang, new_text: String) {
        let Some(para) = self.doc.paragraphs.get_mut(idx) else {
            return;
        };
        let prev_text = para.side(lang).text.clone();
        let other_text = para.side(lang.other()).text.clone();
        let editing_translation = para.source == Some(lang.other()) && matches!(para.status, ParaStatus::Synced | ParaStatus::Manual);
        para.on_user_edit(lang, new_text, idx + 1);
        if editing_translation
            && !other_text.is_empty()
            && let Some(sug) = self.edit_tracker.record_edit(&other_text, &prev_text, &para.side(lang).text)
            && !self.pending_suggestions.iter().any(|x| x.en == sug.en && x.ko == sug.ko)
        {
            let ignored_in_store = {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    self.glossary_store.as_ref().and_then(|s| s.lock().ok()).is_some_and(|g| g.is_ignored(&sug.en, &sug.ko).unwrap_or(false))
                }
                #[cfg(target_arch = "wasm32")]
                {
                    false
                }
            };
            if !ignored_in_store {
                self.pending_suggestions.push(sug);
            }
        }
    }

    /// Update the plain text of the paragraph at deterministic traversal index `para_idx`
    /// on the document corresponding to `lang` (preserving paragraph style, numbering, and mark).
    pub fn sync_wordcraft_para(&mut self, active_doc: &mut Document, para_idx: usize, lang: Lang, new_text: &str) -> bool {
        let is_partner = lang != self.active_lang;
        let target = if is_partner { &mut self.partner_doc } else { active_doc };
        let mut cursor = 0usize;
        let updated = replace_para_text_in_blocks(&mut target.body, para_idx, &mut cursor, new_text, lang);
        if updated && is_partner {
            self.partner_rev = self.partner_rev.wrapping_add(1);
        }
        updated
    }

    /// Return immutable references to `(en_doc, ko_doc)` without cloning.
    pub fn docs<'a>(&'a self, active_doc: &'a Document) -> (&'a Document, &'a Document) {
        match self.active_lang {
            Lang::En => (active_doc, &self.partner_doc),
            Lang::Ko => (&self.partner_doc, active_doc),
        }
    }

    /// Return mutable references to `(en_doc, ko_doc)`.
    pub fn docs_mut<'a>(&'a mut self, active_doc: &'a mut Document) -> (&'a mut Document, &'a mut Document) {
        match self.active_lang {
            Lang::En => (active_doc, &mut self.partner_doc),
            Lang::Ko => (&mut self.partner_doc, active_doc),
        }
    }
}

/// Count all paragraphs across body and nested tables without allocating strings.
pub fn count_doc_paragraphs(doc: &Document) -> usize {
    count_in_blocks(&doc.body)
}

fn count_in_blocks(blocks: &Blocks) -> usize {
    let mut n = 0usize;
    for b in blocks {
        match b.as_ref() {
            Block::Para(_) => n += 1,
            Block::Table(t) => {
                for row in &t.rows {
                    for cell in &row.cells {
                        n += count_in_blocks(&cell.blocks);
                    }
                }
            }
        }
    }
    n
}

/// Collect plain text of all paragraphs across body and nested tables in deterministic order.
pub fn collect_doc_paragraphs(doc: &Document) -> Vec<String> {
    let mut out = Vec::new();
    collect_in_blocks(&doc.body, &mut out);
    out
}

fn collect_in_blocks(blocks: &Blocks, out: &mut Vec<String>) {
    for b in blocks {
        match b.as_ref() {
            Block::Para(p) => out.push(p.plain_text()),
            Block::Table(t) => {
                for row in &t.rows {
                    for cell in &row.cells {
                        collect_in_blocks(&cell.blocks, out);
                    }
                }
            }
        }
    }
}

/// Build an empty mirrored WordCraft document preserving structure, styles, numbering, and sections.
pub fn build_empty_mirror(source: &Document) -> Document {
    let mut doc = Document::new();
    doc.body = empty_blocks(&source.body);
    doc.styles = Arc::clone(&source.styles);
    doc.numbering = Arc::clone(&source.numbering);
    doc.last_section = source.last_section.clone();
    doc
}

fn empty_blocks(blocks: &Blocks) -> Blocks {
    let mut out = Vec::with_capacity(blocks.len());
    for b in blocks {
        match b.as_ref() {
            Block::Para(p) => {
                let mut empty = DocParagraph::new();
                empty.props = p.props.clone();
                empty.mark = p.mark.clone();
                empty.section = p.section.clone();
                out.push(Arc::new(Block::Para(empty)));
            }
            Block::Table(t) => {
                let mut cloned = t.clone();
                for row in &mut cloned.rows {
                    for cell in &mut row.cells {
                        cell.blocks = empty_blocks(&cell.blocks);
                    }
                }
                out.push(Arc::new(Block::Table(cloned)));
            }
        }
    }
    out
}

/// Map a `StoryRef::Body` `Pos` to the deterministic flat paragraph index used by `BilingualDoc`.
pub fn flat_para_index(doc: &Document, pos: &Pos) -> Option<usize> {
    if pos.story != StoryRef::Body {
        return None;
    }
    let mut cursor = 0usize;
    let mut path_buf = Vec::new();
    find_flat_index_in_blocks(&doc.body, &pos.path.0, &mut path_buf, &mut cursor)
}

fn find_flat_index_in_blocks(blocks: &Blocks, target: &[u32], path_buf: &mut Vec<u32>, cursor: &mut usize) -> Option<usize> {
    for (bi, b) in blocks.iter().enumerate() {
        path_buf.push(bi as u32);
        match b.as_ref() {
            Block::Para(_) => {
                if path_buf.as_slice() == target {
                    path_buf.pop();
                    return Some(*cursor);
                }
                *cursor += 1;
            }
            Block::Table(t) => {
                for (ri, row) in t.rows.iter().enumerate() {
                    path_buf.push(ri as u32);
                    for (ci, cell) in row.cells.iter().enumerate() {
                        path_buf.push(ci as u32);
                        if let Some(found) = find_flat_index_in_blocks(&cell.blocks, target, path_buf, cursor) {
                            path_buf.pop();
                            path_buf.pop();
                            path_buf.pop();
                            return Some(found);
                        }
                        path_buf.pop();
                    }
                    path_buf.pop();
                }
            }
        }
        path_buf.pop();
    }
    None
}

/// Return `(start_para_idx, end_para_idx)` inclusive for the active body selection.
pub fn active_para_range(doc: &Document, sel: &Selection) -> Option<(usize, usize)> {
    if sel.focus.story != StoryRef::Body {
        return None;
    }
    let focus_idx = flat_para_index(doc, &sel.focus)?;
    let anchor_idx = if sel.anchor.story == StoryRef::Body { flat_para_index(doc, &sel.anchor).unwrap_or(focus_idx) } else { focus_idx };
    Some((anchor_idx.min(focus_idx), anchor_idx.max(focus_idx)))
}

/// Resolve deterministic flat paragraph index `target_idx` back to `(Path, plain_text_len)` in `doc.body`.
pub fn para_path_at(doc: &Document, target_idx: usize) -> Option<(wordcraft_doc::Path, usize)> {
    let mut cursor = 0usize;
    let mut path_buf = Vec::new();
    find_path_at_in_blocks(&doc.body, target_idx, &mut path_buf, &mut cursor)
}

fn find_path_at_in_blocks(blocks: &Blocks, target_idx: usize, path_buf: &mut Vec<u32>, cursor: &mut usize) -> Option<(wordcraft_doc::Path, usize)> {
    for (bi, b) in blocks.iter().enumerate() {
        path_buf.push(bi as u32);
        match b.as_ref() {
            Block::Para(p) => {
                if *cursor == target_idx {
                    let path = wordcraft_doc::Path(path_buf.clone());
                    let len = p.text.len();
                    path_buf.pop();
                    return Some((path, len));
                }
                *cursor += 1;
            }
            Block::Table(t) => {
                for (ri, row) in t.rows.iter().enumerate() {
                    path_buf.push(ri as u32);
                    for (ci, cell) in row.cells.iter().enumerate() {
                        path_buf.push(ci as u32);
                        if let Some(found) = find_path_at_in_blocks(&cell.blocks, target_idx, path_buf, cursor) {
                            path_buf.pop();
                            path_buf.pop();
                            path_buf.pop();
                            return Some(found);
                        }
                        path_buf.pop();
                    }
                    path_buf.pop();
                }
            }
        }
        path_buf.pop();
    }
    None
}

/// Return `(flat_para_index, body_byte_range)` for the active paragraph selection,
/// stripping leading clause prefixes and inline `OBJ` placeholders so offsets match `Side::text`.
pub fn active_para_selection(doc: &Document, sel: &Selection, active_lang: Lang) -> Option<(usize, Range<usize>)> {
    if sel.focus.story != StoryRef::Body {
        return None;
    }
    let idx = flat_para_index(doc, &sel.focus)?;
    let para = doc.para(StoryRef::Body, &sel.focus.path)?;
    let full = para.plain_text();
    let (prefix, body) = extract_prefix(&full, active_lang);
    let prefix_len = prefix.len();

    let focus_plain = plain_offset(&para.text, sel.focus.off);
    let anchor_plain =
        if sel.anchor.story == StoryRef::Body && sel.anchor.path == sel.focus.path { plain_offset(&para.text, sel.anchor.off) } else { focus_plain };
    let (raw_start, raw_end) = if anchor_plain <= focus_plain { (anchor_plain, focus_plain) } else { (focus_plain, anchor_plain) };
    let start = raw_start.saturating_sub(prefix_len).min(body.len());
    let end = raw_end.saturating_sub(prefix_len).min(body.len());
    Some((idx, start..end))
}

fn plain_offset(raw: &str, raw_byte_off: usize) -> usize {
    let clamped = raw_byte_off.min(raw.len());
    let mut plain = 0usize;
    for (byte_idx, ch) in raw.char_indices() {
        if byte_idx >= clamped {
            break;
        }
        if ch != OBJ {
            plain += ch.len_utf8();
        }
    }
    plain
}

fn replace_para_text_in_blocks(blocks: &mut Blocks, target_idx: usize, cursor: &mut usize, new_text: &str, lang: Lang) -> bool {
    use wordcraft_doc::InlineObject;

    for block_arc in blocks.iter_mut() {
        let block = Arc::make_mut(block_arc);
        match block {
            Block::Para(p) => {
                if *cursor == target_idx {
                    let clean: String = new_text.chars().filter(|c| *c != OBJ).collect();
                    let mut props = p.runs.first().map(|r| r.props.clone()).unwrap_or_else(|| p.mark.clone());
                    if lang == Lang::Ko {
                        if props.font_ea.is_none() {
                            props.font_ea = Some("Malgun Gothic".to_string());
                        }
                        if props.lang_ea.is_none() {
                            props.lang_ea = Some("ko-KR".to_string());
                        }
                    }
                    // Preserve bookmark wrapper objects (including hidden `_bw_*` alignment markers).
                    let mut starts = Vec::new();
                    let mut ends = Vec::new();
                    for obj in p.objects.drain(..) {
                        match obj {
                            InlineObject::BookmarkStart { .. } => starts.push(obj),
                            InlineObject::BookmarkEnd { .. } => ends.push(obj),
                            _ => {}
                        }
                    }
                    let obj_len = OBJ.len_utf8();
                    let mut text = String::with_capacity(clean.len() + (starts.len() + ends.len()) * obj_len);
                    let mut runs = Vec::new();
                    for _ in &starts {
                        text.push(OBJ);
                        runs.push(Run { len: obj_len, props: p.mark.clone() });
                    }
                    if !clean.is_empty() {
                        text.push_str(&clean);
                        runs.push(Run { len: clean.len(), props });
                    }
                    for _ in &ends {
                        text.push(OBJ);
                        runs.push(Run { len: obj_len, props: p.mark.clone() });
                    }
                    starts.extend(ends);
                    p.text = text;
                    p.runs = runs;
                    p.objects = starts;
                    p.touch();
                    return true;
                }
                *cursor += 1;
            }
            Block::Table(t) => {
                for row in &mut t.rows {
                    for cell in &mut row.cells {
                        if replace_para_text_in_blocks(&mut cell.blocks, target_idx, cursor, new_text, lang) {
                            return true;
                        }
                    }
                }
            }
        }
    }
    false
}
