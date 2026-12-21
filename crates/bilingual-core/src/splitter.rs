use std::sync::LazyLock;

use regex::Regex;
use unicode_segmentation::UnicodeSegmentation;

use crate::model::{Lang, SentId, Sentence, Side};

const CONTRACT_ABBREVIATIONS: &[&str] = &[
    "inc.", "ltd.", "corp.", "co.", "llc.", "llp.", "no.", "nos.", "art.", "sec.", "ch.", "para.", "cl.", "fig.", "vol.", "p.", "pp.", "e.g.",
    "i.e.", "etc.", "vs.", "v.", "dr.", "mr.", "mrs.", "ms.", "u.s.", "u.k.", "st.", "jr.", "sr.",
];

static EN_PREFIX_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"^(?:(?:Article|Section|Clause)\s+\d+(?:\.\d+)*\.?\s+|\d+(?:\.\d+)+\.?\s+|\d+\.\s+|\([a-zA-Z0-9]+\)\s+|[a-zA-Z]\)\s+|[①②③④⑤⑥⑦⑧⑨⑩⑪⑫⑬⑭⑮⑯⑰⑱⑲⑳]\s*)")
        .ok()
});

static KO_PREFIX_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"^(?:제\s*\d+\s*조(?:의\s*\d+)?\s*(?:\([^)]*\))?\s*|\d+(?:\.\d+)+\.?\s+|\d+\.\s+|\(\d+\)\s+|[가-하]\.\s+|[①②③④⑤⑥⑦⑧⑨⑩⑪⑫⑬⑭⑮⑯⑰⑱⑲⑳]\s*)")
        .ok()
});

static DOTTED_NUM_RE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\d+(?:\.\d+)+$").ok());

/// Split a leading clause/auto-numbering prefix from translatable body text.
pub fn extract_prefix(text: &str, lang: Lang) -> (&str, &str) {
    let re = match lang {
        Lang::En => EN_PREFIX_RE.as_ref(),
        Lang::Ko => KO_PREFIX_RE.as_ref(),
    };
    if let Some(m) = re.and_then(|r| r.find(text))
        && m.start() == 0
        && m.end() < text.len()
    {
        return (&text[..m.end()], &text[m.end()..]);
    }
    ("", text)
}

fn ends_with_abbreviation(segment: &str) -> bool {
    let trimmed = segment.trim_end();
    if trimmed.is_empty() {
        return false;
    }
    let last_token = trimmed.split_whitespace().last().unwrap_or(trimmed).trim_matches(|c: char| matches!(c, '(' | '[' | '"' | '\'' | '“' | '”'));
    let lower = last_token.to_ascii_lowercase();
    if CONTRACT_ABBREVIATIONS.contains(&lower.as_str()) {
        return true;
    }
    if DOTTED_NUM_RE.as_ref().is_some_and(|r| r.is_match(trimmed)) {
        return true;
    }
    // Single uppercase initial followed by a period (e.g. "J. Smith").
    let chars: Vec<char> = last_token.chars().collect();
    chars.len() == 2 && chars[0].is_ascii_uppercase() && chars[1] == '.'
}

fn should_merge_with_next(current: &str, next: &str) -> bool {
    if ends_with_abbreviation(current) {
        return true;
    }
    let curr_trim = current.trim_end();
    let next_trim = next.trim_start();
    // Avoid splitting right after a bare clause number like "2.1" before the clause text.
    if curr_trim.ends_with('.') {
        let before_dot = curr_trim.trim_end_matches('.');
        if !before_dot.is_empty()
            && before_dot.chars().all(|c| c.is_ascii_digit() || c == '.')
            && next_trim.chars().next().is_some_and(|c| c.is_alphabetic() || ('가'..='힣').contains(&c))
        {
            return true;
        }
    }
    false
}

/// Split paragraph text into a [`Side`] with clause prefix separated and contract exceptions applied.
pub fn split_sentences(text: &str, lang: Lang, para_num: usize) -> Side {
    let (prefix, body) = extract_prefix(text, lang);
    if body.trim().is_empty() {
        return Side { prefix: prefix.to_string(), text: body.to_string(), sentences: Vec::new() };
    }

    let raw_bounds: Vec<(usize, &str)> = body.split_sentence_bound_indices().collect();
    let mut merged: Vec<(usize, usize)> = Vec::new();

    for (i, (start, slice)) in raw_bounds.iter().enumerate() {
        let end = start + slice.len();
        if let Some(prev) = merged.last_mut() {
            let prev_slice = &body[prev.0..prev.1];
            let next_slice = raw_bounds.get(i + 1).map(|(_, s)| *s).unwrap_or("");
            if should_merge_with_next(prev_slice, slice) || (slice.trim().is_empty() && !prev_slice.is_empty()) {
                let _ = next_slice;
                prev.1 = end;
                continue;
            }
        }
        merged.push((*start, end));
    }

    let mut sentences = Vec::with_capacity(merged.len());
    for (start, end) in merged {
        let raw = &body[start..end];
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let lead = raw.len() - raw.trim_start().len();
        let trim_start = start + lead;
        let trim_end = trim_start + trimmed.len();
        let sid = format!("{para_num}.{}", sentences.len() + 1);
        sentences.push(Sentence { id: sid, text: trimmed.to_string(), byte_range: trim_start..trim_end });
    }

    Side { prefix: prefix.to_string(), text: body.to_string(), sentences }
}

/// Assign split sentence IDs: count == 1 -> `[base_sid]`, count > 1 -> `["3.1a", "3.1b", ...]`.
pub fn assign_split_ids(base_sid: &str, count: usize) -> Vec<SentId> {
    if count <= 1 {
        return vec![base_sid.to_string()];
    }
    (0..count)
        .map(|i| {
            let suffix = split_suffix(i);
            format!("{base_sid}{suffix}")
        })
        .collect()
}

fn split_suffix(index: usize) -> String {
    let mut n = index;
    let mut chars = Vec::new();
    loop {
        let rem = (n % 26) as u8;
        chars.push((b'a' + rem) as char);
        if n < 26 {
            break;
        }
        n = (n / 26) - 1;
    }
    chars.into_iter().rev().collect()
}
