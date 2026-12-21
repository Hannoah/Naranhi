use std::ops::Range;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub type ParaId = Uuid;
pub type SentId = String;

/// Editing language side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    En,
    Ko,
}

impl Lang {
    pub fn other(self) -> Self {
        match self {
            Self::En => Self::Ko,
            Self::Ko => Self::En,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Ko => "ko",
        }
    }

    pub fn bcp47(self) -> &'static str {
        match self {
            Self::En => "en-US",
            Self::Ko => "ko-KR",
        }
    }
}

/// Configurable language pair metadata so the data model is not locked to EN/KO.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LangPair {
    pub source: String,
    pub target: String,
}

impl Default for LangPair {
    fn default() -> Self {
        Self { source: "en".to_string(), target: "ko".to_string() }
    }
}

/// A single translatable sentence within a paragraph side.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sentence {
    pub id: SentId,
    pub text: String,
    /// Byte offset range inside `Side::text`.
    pub byte_range: Range<usize>,
}

/// One language side of an aligned paragraph.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Side {
    /// Leading clause/auto-numbering prefix excluded from translation (e.g. "2.1 ", "제1조 ").
    pub prefix: String,
    /// Full paragraph text excluding `prefix`.
    pub text: String,
    pub sentences: Vec<Sentence>,
}

impl Side {
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn full_text(&self) -> String {
        if self.prefix.is_empty() { self.text.clone() } else { format!("{}{}", self.prefix, self.text) }
    }

    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
    }
}

/// Sentence alignment link supporting 1:1, 1:2, and 2:1 mappings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SentLink {
    pub en: Vec<SentId>,
    pub ko: Vec<SentId>,
}

/// Lifecycle state of an aligned paragraph pair.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ParaStatus {
    /// One side is empty.
    Untranslated,
    /// Both sides match their last-translated hashes.
    Synced,
    /// The given language side was modified after the last translation.
    Stale(Lang),
    /// A human directly edited the translation side; skipped by full translate.
    Manual,
    /// An AI edit proposal awaits human approval.
    PendingEdit,
}

/// Non-blocking validation warnings attached to a paragraph.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ParaWarning {
    NumberMismatch { expected: Vec<String>, found: Vec<String> },
    MissingGlossaryTerm { en: String, expected_ko: String },
    TranslationError(String),
}

/// Proposed sentence returned by translation or AI edit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposedSentence {
    pub sid: SentId,
    pub text: String,
    #[serde(default)]
    pub split: bool,
}

/// Pending AI edit staged for human approval on both sides.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingEdit {
    pub instruction: String,
    pub en: Vec<ProposedSentence>,
    pub ko: Vec<ProposedSentence>,
    pub prev_status: Box<ParaStatus>,
}

/// Aligned EN/KO paragraph pair.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Paragraph {
    pub id: ParaId,
    pub en: Side,
    pub ko: Side,
    pub links: Vec<SentLink>,
    pub status: ParaStatus,
    pub source: Option<Lang>,
    pub hash_en: u64,
    pub hash_ko: u64,
    pub reviewed: bool,
    /// True when the paragraph was previously manually edited as a translation,
    /// so subsequent source edits retranslate strictly in `MinimalEdit` mode.
    #[serde(default)]
    pub was_manual: bool,
    /// Table-of-contents paragraphs are excluded from translation.
    #[serde(default)]
    pub is_toc: bool,
    #[serde(default)]
    pub pending_edit: Option<PendingEdit>,
    #[serde(default)]
    pub warnings: Vec<ParaWarning>,
}

impl Paragraph {
    pub fn side(&self, lang: Lang) -> &Side {
        match lang {
            Lang::En => &self.en,
            Lang::Ko => &self.ko,
        }
    }

    pub fn side_mut(&mut self, lang: Lang) -> &mut Side {
        match lang {
            Lang::En => &mut self.en,
            Lang::Ko => &mut self.ko,
        }
    }

    pub fn hash_for(&self, lang: Lang) -> u64 {
        match lang {
            Lang::En => self.hash_en,
            Lang::Ko => self.hash_ko,
        }
    }

    pub fn set_hash(&mut self, lang: Lang, hash: u64) {
        match lang {
            Lang::En => self.hash_en = hash,
            Lang::Ko => self.hash_ko = hash,
        }
    }
}

/// Deterministic 64-bit FNV-1a hash (stable across platforms and Rust versions).
pub fn content_hash(text: &str) -> u64 {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0100_0000_01b3;
    let mut hash = OFFSET_BASIS;
    for byte in text.trim().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}
