use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;

use crate::model::ParaWarning;

static NUMBER_RE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\d{1,3}(?:,\d{3})+(?:\.\d+)?|\d+(?:\.\d+)?").ok());

/// Extract normalized numeric tokens (stripping thousand separators and trailing `.0+`).
pub fn extract_numbers(text: &str) -> Vec<String> {
    let Some(re) = NUMBER_RE.as_ref() else {
        return Vec::new();
    };
    re.find_iter(text).map(|m| normalize_number(m.as_str())).collect()
}

fn normalize_number(raw: &str) -> String {
    let cleaned = raw.replace(',', "");
    if let Some((int_part, frac_part)) = cleaned.split_once('.') {
        let trimmed_frac = frac_part.trim_end_matches('0');
        if trimmed_frac.is_empty() { int_part.to_string() } else { format!("{int_part}.{trimmed_frac}") }
    } else {
        cleaned
    }
}

/// Compare numeric multiset between source and target text.
/// Returns `Some(ParaWarning::NumberMismatch { .. })` when counts differ.
pub fn check_numeric_consistency(source: &str, target: &str) -> Option<ParaWarning> {
    let mut expected_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut found_counts: BTreeMap<String, usize> = BTreeMap::new();

    for n in extract_numbers(source) {
        *expected_counts.entry(n).or_insert(0) += 1;
    }
    for n in extract_numbers(target) {
        *found_counts.entry(n).or_insert(0) += 1;
    }

    if expected_counts == found_counts {
        return None;
    }
    let expected: Vec<String> = expand_counts(&expected_counts);
    let found: Vec<String> = expand_counts(&found_counts);
    Some(ParaWarning::NumberMismatch { expected, found })
}

fn expand_counts(counts: &BTreeMap<String, usize>) -> Vec<String> {
    let mut out = Vec::new();
    for (num, count) in counts {
        for _ in 0..*count {
            out.push(num.clone());
        }
    }
    out
}
