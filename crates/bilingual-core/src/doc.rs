use std::collections::BTreeSet;
use std::ops::Range;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::glossary::GlossaryEntry;
use crate::model::{Lang, LangPair, ParaId, ParaStatus, Paragraph, SentId};

/// Summary counts displayed in the status bar.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusCounts {
    pub total: usize,
    pub untranslated: usize,
    pub synced: usize,
    pub stale: usize,
    pub manual: usize,
    pub pending_edit: usize,
    pub reviewed: usize,
    pub warnings: usize,
}

/// Result of mapping a selection on one side to its aligned partner sentences.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectionSyncResult {
    pub para_id: ParaId,
    pub source_sids: Vec<SentId>,
    pub target_sids: Vec<SentId>,
    /// True when the selection lies strictly inside a single sentence (word-level),
    /// so the UI highlights the entire corresponding partner sentence faintly.
    pub whole_sentence_fallback: bool,
}

/// Scroll sync target computed from the top visible paragraph and intra-paragraph ratio.
#[derive(Clone, Debug, PartialEq)]
pub struct ScrollSyncTarget {
    pub para_id: ParaId,
    pub ratio: f32,
}

/// Full aligned bilingual document state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BilingualDoc {
    pub pair_id: Uuid,
    pub lang_pair: LangPair,
    #[serde(default)]
    pub internal_provider_only: bool,
    pub paragraphs: Vec<Paragraph>,
    #[serde(default)]
    pub doc_glossary: Vec<GlossaryEntry>,
}

impl Default for BilingualDoc {
    fn default() -> Self {
        Self::new()
    }
}

impl BilingualDoc {
    pub fn new() -> Self {
        Self {
            pair_id: Uuid::new_v4(),
            lang_pair: LangPair::default(),
            internal_provider_only: false,
            paragraphs: Vec::new(),
            doc_glossary: Vec::new(),
        }
    }

    /// Build a bilingual document from a single un-paired source document.
    pub fn from_single_side(lang: Lang, texts: &[String]) -> Self {
        let mut doc = Self::new();
        for (idx, text) in texts.iter().enumerate() {
            doc.paragraphs.push(Paragraph::from_source(lang, text.clone(), idx + 1));
        }
        doc
    }

    pub fn get(&self, id: ParaId) -> Option<&Paragraph> {
        self.paragraphs.iter().find(|p| p.id == id)
    }

    pub fn get_mut(&mut self, id: ParaId) -> Option<&mut Paragraph> {
        self.paragraphs.iter_mut().find(|p| p.id == id)
    }

    pub fn index_of(&self, id: ParaId) -> Option<usize> {
        self.paragraphs.iter().position(|p| p.id == id)
    }

    /// Insert a new paragraph pair at `index`, creating an empty `Untranslated` partner.
    pub fn insert_paragraph_at(&mut self, index: usize, lang: Lang, text: String) -> ParaId {
        let pos = index.min(self.paragraphs.len());
        let p = Paragraph::from_source(lang, text, pos + 1);
        let id = p.id;
        self.paragraphs.insert(pos, p);
        id
    }

    /// Remove a paragraph pair from both sides simultaneously.
    pub fn remove_paragraph(&mut self, id: ParaId) -> Option<Paragraph> {
        let idx = self.index_of(id)?;
        Some(self.paragraphs.remove(idx))
    }

    /// Map a byte selection inside `lang` of `para_id` to aligned sentence IDs on the other side.
    pub fn selection_sync(&self, para_id: ParaId, lang: Lang, byte_range: Range<usize>) -> Option<SelectionSyncResult> {
        let para = self.get(para_id)?;
        let side = para.side(lang);
        let mut source_sids = Vec::new();
        let mut whole_sentence_fallback = false;

        for sent in &side.sentences {
            let overlaps = if byte_range.start == byte_range.end {
                byte_range.start >= sent.byte_range.start && byte_range.start <= sent.byte_range.end
            } else {
                byte_range.start < sent.byte_range.end && byte_range.end > sent.byte_range.start
            };
            if overlaps {
                source_sids.push(sent.id.clone());
                let fully_covered = byte_range.start <= sent.byte_range.start && byte_range.end >= sent.byte_range.end;
                if !fully_covered {
                    whole_sentence_fallback = true;
                }
            }
        }

        if source_sids.is_empty() {
            return None;
        }
        // Only treat as sub-sentence word fallback when a single sentence is partially selected.
        if source_sids.len() > 1 {
            whole_sentence_fallback = false;
        }

        let src_set: BTreeSet<&str> = source_sids.iter().map(String::as_str).collect();
        let mut target_set: BTreeSet<SentId> = BTreeSet::new();
        for link in &para.links {
            let (from_ids, to_ids) = match lang {
                Lang::En => (&link.en, &link.ko),
                Lang::Ko => (&link.ko, &link.en),
            };
            if from_ids.iter().any(|id| src_set.contains(id.as_str())) {
                for tid in to_ids {
                    target_set.insert(tid.clone());
                }
            }
        }

        Some(SelectionSyncResult { para_id, source_sids, target_sids: target_set.into_iter().collect(), whole_sentence_fallback })
    }

    /// Compute proportional scroll sync position anchored to the top visible paragraph ID.
    pub fn scroll_sync(&self, top_para: ParaId, ratio: f32) -> Option<ScrollSyncTarget> {
        self.get(top_para)?;
        Some(ScrollSyncTarget { para_id: top_para, ratio: ratio.clamp(0.0, 1.0) })
    }

    /// Count paragraph states for the status bar.
    pub fn counts(&self) -> StatusCounts {
        let mut c = StatusCounts { total: self.paragraphs.len(), ..StatusCounts::default() };
        for p in &self.paragraphs {
            match p.status {
                ParaStatus::Untranslated => c.untranslated += 1,
                ParaStatus::Synced => c.synced += 1,
                ParaStatus::Stale(_) => c.stale += 1,
                ParaStatus::Manual => c.manual += 1,
                ParaStatus::PendingEdit => c.pending_edit += 1,
            }
            if p.reviewed {
                c.reviewed += 1;
            }
            if !p.warnings.is_empty() {
                c.warnings += 1;
            }
        }
        c
    }
}
