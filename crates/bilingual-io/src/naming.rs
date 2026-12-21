use std::path::{Path, PathBuf};

use bilingual_core::Lang;

/// Configurable filename suffixes for paired DOCX files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairSuffixes {
    pub en: String,
    pub ko: String,
}

impl Default for PairSuffixes {
    fn default() -> Self {
        Self { en: "_EN".to_string(), ko: "_KR".to_string() }
    }
}

/// Detect whether a filename already carries the EN or KO suffix.
pub fn detect_lang_from_filename(path: &Path, suffixes: &PairSuffixes) -> Option<Lang> {
    let stem = path.file_stem()?.to_str()?;
    let upper = stem.to_ascii_uppercase();
    if upper.ends_with(&suffixes.en.to_ascii_uppercase()) {
        Some(Lang::En)
    } else if upper.ends_with(&suffixes.ko.to_ascii_uppercase()) {
        Some(Lang::Ko)
    } else {
        None
    }
}

/// Derive `(en_path, ko_path)` from either an already-suffixed pair file or a base `.docx` path.
pub fn derive_pair_paths(path: &Path, suffixes: &PairSuffixes) -> (PathBuf, PathBuf) {
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("document");
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("docx");

    let base = strip_suffix_ci(stem, &suffixes.en).or_else(|| strip_suffix_ci(stem, &suffixes.ko)).unwrap_or(stem);

    let en_path = parent.join(format!("{base}{}.{ext}", suffixes.en));
    let ko_path = parent.join(format!("{base}{}.{ext}", suffixes.ko));
    (en_path, ko_path)
}

fn strip_suffix_ci<'a>(text: &'a str, suffix: &str) -> Option<&'a str> {
    if text.len() < suffix.len() {
        return None;
    }
    let split = text.len() - suffix.len();
    if text.is_char_boundary(split) && text[split..].eq_ignore_ascii_case(suffix) { Some(&text[..split]) } else { None }
}
