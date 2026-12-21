use std::collections::BTreeMap;

use uuid::Uuid;

use crate::model::{Lang, ParaStatus, Paragraph, PendingEdit, ProposedSentence, SentId, SentLink, Sentence, Side, content_hash};
use crate::splitter::{assign_split_ids, split_sentences};

/// Translation execution mode passed to the LLM layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranslateMode {
    Fresh,
    MinimalEdit,
}

impl TranslateMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fresh => "fresh",
            Self::MinimalEdit => "minimal_edit",
        }
    }
}

impl Paragraph {
    /// Construct a new aligned paragraph from source text on one side; the partner is empty.
    pub fn from_source(lang: Lang, text: String, para_num: usize) -> Self {
        let side = split_sentences(&text, lang, para_num);
        let h = content_hash(&side.text);
        let (en, ko, hash_en, hash_ko) = match lang {
            Lang::En => (side, Side::empty(), h, 0),
            Lang::Ko => (Side::empty(), side, 0, h),
        };
        Self {
            id: Uuid::new_v4(),
            en,
            ko,
            links: Vec::new(),
            status: ParaStatus::Untranslated,
            source: Some(lang),
            hash_en,
            hash_ko,
            reviewed: false,
            was_manual: false,
            is_toc: false,
            pending_edit: None,
            warnings: Vec::new(),
        }
    }

    /// Construct a paragraph from both sides already populated.
    pub fn from_both(en_text: String, ko_text: String, para_num: usize) -> Self {
        let en = split_sentences(&en_text, Lang::En, para_num);
        let ko = split_sentences(&ko_text, Lang::Ko, para_num);
        let hash_en = content_hash(&en.text);
        let hash_ko = content_hash(&ko.text);
        let status = if en.is_empty() || ko.is_empty() { ParaStatus::Untranslated } else { ParaStatus::Synced };
        let mut links = Vec::new();
        if status == ParaStatus::Synced && en.sentences.len() == ko.sentences.len() {
            for (e, k) in en.sentences.iter().zip(ko.sentences.iter()) {
                links.push(SentLink { en: vec![e.id.clone()], ko: vec![k.id.clone()] });
            }
        }
        Self {
            id: Uuid::new_v4(),
            en,
            ko,
            links,
            status,
            source: Some(Lang::En),
            hash_en,
            hash_ko,
            reviewed: false,
            was_manual: false,
            is_toc: false,
            pending_edit: None,
            warnings: Vec::new(),
        }
    }

    /// Rule 1 & Rule 3: User edits the source side.
    /// Hash changes, status becomes `Stale(lang)` (or `Untranslated` if partner is empty).
    /// If previously `Manual`, `was_manual` is preserved so retranslation uses `MinimalEdit`.
    pub fn edit_as_source(&mut self, lang: Lang, new_text: String, para_num: usize) {
        let old_prefix = self.side(lang).prefix.clone();
        let mut updated = split_sentences(&new_text, lang, para_num);
        if updated.prefix.is_empty() && !old_prefix.is_empty() {
            updated.prefix = old_prefix;
        }
        let new_hash = content_hash(&updated.text);
        if new_hash == self.hash_for(lang) && updated.text == self.side(lang).text {
            return;
        }
        if matches!(self.status, ParaStatus::Manual) {
            self.was_manual = true;
        }
        *self.side_mut(lang) = updated;
        self.set_hash(lang, new_hash);
        self.source = Some(lang);
        self.reviewed = false;
        self.pending_edit = None;
        self.status = if self.side(lang.other()).is_empty() { ParaStatus::Untranslated } else { ParaStatus::Stale(lang) };
    }

    /// Rule 2: User directly edits the translation side.
    /// Status becomes `Manual` so full translation skips overwriting it.
    pub fn edit_as_translation(&mut self, lang: Lang, new_text: String, para_num: usize) {
        let old_prefix = self.side(lang).prefix.clone();
        let mut updated = split_sentences(&new_text, lang, para_num);
        if updated.prefix.is_empty() && !old_prefix.is_empty() {
            updated.prefix = old_prefix;
        }
        let new_hash = content_hash(&updated.text);
        *self.side_mut(lang) = updated;
        self.set_hash(lang, new_hash);
        self.status = ParaStatus::Manual;
        self.was_manual = true;
        self.reviewed = false;
        self.pending_edit = None;
    }

    /// Dispatch a user edit based on which side is currently treated as the source.
    pub fn on_user_edit(&mut self, edited_lang: Lang, new_text: String, para_num: usize) {
        let editing_translation = self.source == Some(edited_lang.other()) && matches!(self.status, ParaStatus::Synced | ParaStatus::Manual);
        if editing_translation {
            self.edit_as_translation(edited_lang, new_text, para_num);
        } else {
            self.edit_as_source(edited_lang, new_text, para_num);
        }
    }

    /// Determine whether and how this paragraph should be translated.
    pub fn translation_mode(&self, full_translate: bool) -> Option<TranslateMode> {
        if self.is_toc {
            return None;
        }
        match self.status {
            ParaStatus::Untranslated => Some(TranslateMode::Fresh),
            ParaStatus::Stale(_) => {
                if self.was_manual {
                    Some(TranslateMode::MinimalEdit)
                } else {
                    Some(TranslateMode::Fresh)
                }
            }
            ParaStatus::Manual => {
                if full_translate {
                    None
                } else {
                    Some(TranslateMode::MinimalEdit)
                }
            }
            ParaStatus::Synced => {
                if full_translate {
                    None
                } else {
                    Some(TranslateMode::Fresh)
                }
            }
            ParaStatus::PendingEdit => None,
        }
    }

    /// Rule 4: Apply translated sentences returned by the LLM, handling `split: true` (`3.1a`, `3.1b`).
    pub fn apply_translation(&mut self, target_lang: Lang, target_sents: &[ProposedSentence], _para_num: usize) {
        let prefix = self.target_prefix_for(target_lang);
        let (side, links) = build_side_and_links(target_lang, prefix, &self.side(target_lang.other()).sentences, target_sents);
        *self.side_mut(target_lang) = side;
        self.links = links;
        self.hash_en = content_hash(&self.en.text);
        self.hash_ko = content_hash(&self.ko.text);
        self.status = ParaStatus::Synced;
        self.reviewed = false;
        self.was_manual = false;
        self.pending_edit = None;
    }

    /// Mark paragraph reviewed when it is in a settled state (`Synced` or `Manual`).
    pub fn mark_reviewed(&mut self) -> bool {
        if matches!(self.status, ParaStatus::Synced | ParaStatus::Manual) {
            self.reviewed = true;
            true
        } else {
            false
        }
    }

    /// Stage an AI edit proposal for human approval.
    pub fn stage_pending_edit(&mut self, edit: PendingEdit) {
        self.pending_edit = Some(edit);
        self.status = ParaStatus::PendingEdit;
        self.reviewed = false;
    }

    /// Approve and apply a staged AI edit to both sides.
    pub fn approve_pending_edit(&mut self, _para_num: usize) -> bool {
        let Some(edit) = self.pending_edit.take() else {
            return false;
        };
        let en_prefix = self.en.prefix.clone();
        let ko_prefix = self.ko.prefix.clone();
        let (en_side, en_ids_by_base) = build_side_from_proposed(en_prefix, &edit.en);
        let (ko_side, ko_ids_by_base) = build_side_from_proposed(ko_prefix, &edit.ko);
        let links = pair_base_id_maps(en_ids_by_base, ko_ids_by_base);
        self.en = en_side;
        self.ko = ko_side;
        self.links = links;
        self.hash_en = content_hash(&self.en.text);
        self.hash_ko = content_hash(&self.ko.text);
        self.status = ParaStatus::Synced;
        self.reviewed = false;
        self.was_manual = false;
        true
    }

    /// Reject and discard a staged AI edit, restoring the previous status.
    pub fn reject_pending_edit(&mut self) -> bool {
        let Some(edit) = self.pending_edit.take() else {
            return false;
        };
        self.status = *edit.prev_status;
        true
    }

    fn target_prefix_for(&self, target_lang: Lang) -> String {
        let existing = self.side(target_lang).prefix.clone();
        if !existing.is_empty() { existing } else { self.side(target_lang.other()).prefix.clone() }
    }
}

fn build_side_from_proposed(prefix: String, proposed: &[ProposedSentence]) -> (Side, BTreeMap<SentId, Vec<SentId>>) {
    // Group consecutive or matching base `sid`s so splits get `a`, `b`, ... suffixes.
    let mut counts: BTreeMap<SentId, usize> = BTreeMap::new();
    for p in proposed {
        *counts.entry(p.sid.clone()).or_insert(0) += 1;
    }

    let mut assigned_by_base: BTreeMap<SentId, Vec<SentId>> = BTreeMap::new();
    for (base, count) in &counts {
        assigned_by_base.insert(base.clone(), assign_split_ids(base, *count));
    }

    let mut used_idx: BTreeMap<SentId, usize> = BTreeMap::new();
    let mut full_text = String::new();
    let mut sentences = Vec::with_capacity(proposed.len());

    for p in proposed {
        let trimmed = p.text.trim();
        if !full_text.is_empty() {
            full_text.push(' ');
        }
        let start = full_text.len();
        full_text.push_str(trimmed);
        let end = full_text.len();

        let idx = used_idx.entry(p.sid.clone()).or_insert(0);
        let final_id = assigned_by_base.get(&p.sid).and_then(|v| v.get(*idx)).cloned().unwrap_or_else(|| p.sid.clone());
        *idx += 1;

        sentences.push(Sentence { id: final_id, text: trimmed.to_string(), byte_range: start..end });
    }

    (Side { prefix, text: full_text, sentences }, assigned_by_base)
}

fn build_side_and_links(target_lang: Lang, prefix: String, source_sents: &[Sentence], proposed: &[ProposedSentence]) -> (Side, Vec<SentLink>) {
    let (side, assigned_by_base) = build_side_from_proposed(prefix, proposed);
    let mut links = Vec::new();
    for src in source_sents {
        let tgt_ids = assigned_by_base.get(&src.id).cloned().unwrap_or_default();
        if !tgt_ids.is_empty() {
            let link = match target_lang {
                Lang::Ko => SentLink { en: vec![src.id.clone()], ko: tgt_ids },
                Lang::En => SentLink { en: tgt_ids, ko: vec![src.id.clone()] },
            };
            links.push(link);
        }
    }
    (side, links)
}

fn pair_base_id_maps(en_map: BTreeMap<SentId, Vec<SentId>>, ko_map: BTreeMap<SentId, Vec<SentId>>) -> Vec<SentLink> {
    let mut links = Vec::new();
    for (base, en_ids) in en_map {
        let ko_ids = ko_map.get(&base).cloned().unwrap_or_default();
        if !ko_ids.is_empty() {
            links.push(SentLink { en: en_ids, ko: ko_ids });
        }
    }
    links
}
