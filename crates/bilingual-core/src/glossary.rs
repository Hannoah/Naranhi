use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::CoreError;
use crate::model::{Lang, ParaWarning, content_hash};

/// Whether a glossary term applies globally or only to the current document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scope {
    Global,
    Document,
}

/// A single enforced terminology entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlossaryEntry {
    pub id: Uuid,
    pub en: String,
    pub ko: String,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub case_sensitive: bool,
    pub scope: Scope,
}

impl GlossaryEntry {
    pub fn new(en: impl Into<String>, ko: impl Into<String>, scope: Scope) -> Self {
        Self { id: Uuid::new_v4(), en: en.into(), ko: ko.into(), note: None, case_sensitive: false, scope }
    }

    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    pub fn case_sensitive(mut self, flag: bool) -> Self {
        self.case_sensitive = flag;
        self
    }
}

/// Combined terminology collection.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Glossary {
    pub entries: Vec<GlossaryEntry>,
}

impl Glossary {
    pub fn new(entries: Vec<GlossaryEntry>) -> Self {
        Self { entries }
    }

    /// Merge document entries over global entries (document scope wins on duplicate terms).
    pub fn merged(global: &[GlossaryEntry], doc: &[GlossaryEntry]) -> Self {
        let mut out: Vec<GlossaryEntry> = Vec::with_capacity(global.len() + doc.len());
        let doc_keys: BTreeSet<String> = doc.iter().map(|e| e.en.to_lowercase()).collect();
        for g in global {
            if !doc_keys.contains(&g.en.to_lowercase()) {
                out.push(g.clone());
            }
        }
        out.extend(doc.iter().cloned());
        Self { entries: out }
    }

    /// Deterministic hash over entries so translation caching invalidates on glossary changes.
    pub fn hash(&self) -> u64 {
        let mut items: Vec<String> = self.entries.iter().map(|e| format!("{}\0{}\0{}", e.en, e.ko, e.case_sensitive)).collect();
        items.sort();
        content_hash(&items.join("\n"))
    }

    /// Return only entries that actually appear in `text`.
    pub fn matching_for_text(&self, text: &str, from: Lang) -> Vec<GlossaryEntry> {
        self.entries.iter().filter(|entry| term_present(text, entry, from)).cloned().collect()
    }

    /// Verify that every matching glossary entry's expected translation appears in `target`.
    pub fn check_compliance(&self, source: &str, target: &str, from: Lang) -> Vec<ParaWarning> {
        let mut warnings = Vec::new();
        for entry in self.matching_for_text(source, from) {
            let expected = match from {
                Lang::En => &entry.ko,
                Lang::Ko => &entry.en,
            };
            let ok = match from {
                Lang::En => target.contains(expected.as_str()),
                Lang::Ko => contains_en_term(target, expected, entry.case_sensitive),
            };
            if !ok {
                warnings.push(ParaWarning::MissingGlossaryTerm { en: entry.en, expected_ko: entry.ko });
            }
        }
        warnings
    }

    /// Export entries as CSV (`en,ko,note`).
    pub fn to_csv(&self) -> String {
        let mut out = String::from("en,ko,note\n");
        for e in &self.entries {
            let note = e.note.as_deref().unwrap_or("");
            out.push_str(&csv_escape(&e.en));
            out.push(',');
            out.push_str(&csv_escape(&e.ko));
            out.push(',');
            out.push_str(&csv_escape(note));
            out.push('\n');
        }
        out
    }

    /// Import entries from CSV (`en,ko,note`). Header row is optional and quoted multiline fields are supported.
    pub fn from_csv(input: &str, scope: Scope) -> Result<Self, CoreError> {
        let mut entries = Vec::new();
        for (record_idx, (line_no, fields)) in parse_csv_records(input)?.into_iter().enumerate() {
            if fields.iter().all(|f| f.trim().is_empty()) {
                continue;
            }
            if record_idx == 0
                && fields.first().is_some_and(|s| s.trim().eq_ignore_ascii_case("en"))
                && fields.get(1).is_some_and(|s| s.trim().eq_ignore_ascii_case("ko"))
            {
                continue;
            }
            if fields.len() < 2 || fields[0].trim().is_empty() || fields[1].trim().is_empty() {
                return Err(CoreError::InvalidGlossaryCsv { line: line_no, message: "expected at least en,ko columns".to_string() });
            }
            let note = fields.get(2).map(|s| s.trim()).filter(|s| !s.is_empty()).map(str::to_owned);
            let mut entry = GlossaryEntry::new(fields[0].trim(), fields[1].trim(), scope);
            entry.note = note;
            entries.push(entry);
        }
        Ok(Self { entries })
    }
}

fn term_present(text: &str, entry: &GlossaryEntry, from: Lang) -> bool {
    match from {
        Lang::En => contains_en_term(text, &entry.en, entry.case_sensitive),
        Lang::Ko => text.contains(&entry.ko),
    }
}

fn contains_en_term(haystack: &str, needle: &str, case_sensitive: bool) -> bool {
    if needle.is_empty() {
        return false;
    }
    let (h, n) = if case_sensitive { (haystack.to_string(), needle.to_string()) } else { (haystack.to_lowercase(), needle.to_lowercase()) };
    let mut start = 0;
    while let Some(pos) = h[start..].find(&n) {
        let abs = start + pos;
        let end = abs + n.len();
        let before_ok = h[..abs].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
        let after_ok = h[end..].chars().next().is_none_or(|c| !c.is_alphanumeric());
        if before_ok && after_ok {
            return true;
        }
        start = abs + n.chars().next().map_or(1, char::len_utf8);
    }
    false
}

fn csv_escape(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() }
}

fn parse_csv_records(input: &str) -> Result<Vec<(usize, Vec<String>)>, CoreError> {
    let mut records = Vec::new();
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut chars = input.chars().peekable();
    let mut in_quotes = false;
    let mut line_no = 1usize;
    let mut record_line = 1usize;

    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    current.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                if c == '\n' {
                    line_no += 1;
                } else if c == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                    line_no += 1;
                    current.push('\n');
                    continue;
                }
                current.push(c);
            }
        } else if c == '"' && current.is_empty() {
            in_quotes = true;
        } else if c == ',' {
            fields.push(std::mem::take(&mut current));
        } else if c == '\n' || c == '\r' {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            fields.push(std::mem::take(&mut current));
            records.push((record_line, std::mem::take(&mut fields)));
            line_no += 1;
            record_line = line_no;
        } else {
            current.push(c);
        }
    }
    if in_quotes {
        return Err(CoreError::InvalidGlossaryCsv { line: record_line, message: "unterminated quoted field".to_string() });
    }
    if !fields.is_empty() || !current.is_empty() {
        fields.push(current);
        records.push((record_line, fields));
    }
    Ok(records)
}

/// Proposal surfaced in the assistant pane after 3 identical user corrections.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlossarySuggestion {
    pub en: String,
    pub ko: String,
    pub count: usize,
}

/// Records human edits to translations and proposes glossary entries at threshold 3.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct EditHistoryTracker {
    counts: BTreeMap<(String, String), usize>,
    ignored: BTreeSet<(String, String)>,
}

impl EditHistoryTracker {
    pub const THRESHOLD: usize = 3;

    pub fn new() -> Self {
        Self::default()
    }

    /// Record `(source_phrase, before, after)` and return a suggestion once count hits 3.
    pub fn record_edit(&mut self, source_phrase: &str, before: &str, after: &str) -> Option<GlossarySuggestion> {
        let en = source_phrase.trim();
        let ko = after.trim();
        if en.is_empty() || ko.is_empty() || before.trim() == ko {
            return None;
        }
        let key = (en.to_string(), ko.to_string());
        if self.ignored.contains(&key) {
            return None;
        }
        let count = self.counts.entry(key).or_insert(0);
        *count += 1;
        if *count >= Self::THRESHOLD { Some(GlossarySuggestion { en: en.to_string(), ko: ko.to_string(), count: *count }) } else { None }
    }

    /// Permanently suppress future suggestions for this `(en, ko)` pair.
    pub fn ignore(&mut self, en: &str, ko: &str) {
        self.ignored.insert((en.trim().to_string(), ko.trim().to_string()));
    }

    pub fn is_ignored(&self, en: &str, ko: &str) -> bool {
        self.ignored.contains(&(en.trim().to_string(), ko.trim().to_string()))
    }
}
