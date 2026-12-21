use serde::{Deserialize, Serialize};
use similar::{ChangeTag, TextDiff};

/// A single diff segment for rendering pending AI edits inline.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiffSegment {
    Equal(String),
    Delete(String),
    Insert(String),
}

/// Compute a word-level inline diff between `old` and `new`.
pub fn diff_sentences(old: &str, new: &str) -> Vec<DiffSegment> {
    let diff = TextDiff::from_words(old, new);
    let mut out: Vec<DiffSegment> = Vec::new();
    for change in diff.iter_all_changes() {
        let value = change.value();
        match change.tag() {
            ChangeTag::Equal => push_or_append_equal(&mut out, value),
            ChangeTag::Delete => push_or_append_delete(&mut out, value),
            ChangeTag::Insert => push_or_append_insert(&mut out, value),
        }
    }
    out
}

fn push_or_append_equal(out: &mut Vec<DiffSegment>, value: &str) {
    if let Some(DiffSegment::Equal(s)) = out.last_mut() {
        s.push_str(value);
    } else {
        out.push(DiffSegment::Equal(value.to_string()));
    }
}

fn push_or_append_delete(out: &mut Vec<DiffSegment>, value: &str) {
    if let Some(DiffSegment::Delete(s)) = out.last_mut() {
        s.push_str(value);
    } else {
        out.push(DiffSegment::Delete(value.to_string()));
    }
}

fn push_or_append_insert(out: &mut Vec<DiffSegment>, value: &str) {
    if let Some(DiffSegment::Insert(s)) = out.last_mut() {
        s.push_str(value);
    } else {
        out.push(DiffSegment::Insert(value.to_string()));
    }
}
