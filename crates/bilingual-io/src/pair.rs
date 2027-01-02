use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use bilingual_core::{BilingualDoc, Lang, ParaStatus, Paragraph, content_hash, extract_prefix, split_sentences};
use wordcraft_doc::{Block, Blocks, Document, Paragraph as DocParagraph};

use crate::bookmarks::{bookmark_name, collect_paragraph_texts, embed_bookmarks, extract_bookmarks};
use crate::error::IoError;
use crate::fonts::{DEFAULT_KOREAN_FONT, apply_korean_defaults, collect_toc_flags, sync_structure};
use crate::naming::{PairSuffixes, derive_pair_paths, detect_lang_from_filename};
use crate::sidecar::{BiwordSidecar, SidecarPara, inject_sidecar, read_sidecar};

/// An unmatched paragraph reported when an external Word edit removed bookmarks or added/deleted lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnmatchedPara {
    pub lang: Lang,
    pub index: usize,
    pub text: String,
}

/// Complete state returned by [`open_pair`].
pub struct OpenedPair {
    pub en_doc: Document,
    pub ko_doc: Document,
    pub bilingual: BilingualDoc,
    pub en_path: PathBuf,
    pub ko_path: PathBuf,
    pub unmatched: Vec<UnmatchedPara>,
}

/// Atomically save both `_EN.docx` and `_KR.docx` with hidden bookmarks and `customXml/biword.xml`.
/// Writes both to sibling temp files first; only renames once both succeed.
pub fn save_pair_atomic(
    en_doc: &mut Document,
    ko_doc: &mut Document,
    bilingual: &BilingualDoc,
    en_path: &Path,
    ko_path: &Path,
) -> Result<(), IoError> {
    let para_ids: Vec<_> = bilingual.paragraphs.iter().map(|p| p.id).collect();
    // Only rewrite positional bookmarks when paragraph counts match so unmatched Word edits never shift IDs.
    if collect_paragraph_texts(en_doc).len() == para_ids.len() {
        embed_bookmarks(en_doc, &para_ids);
    }
    if collect_paragraph_texts(ko_doc).len() == para_ids.len() {
        embed_bookmarks(ko_doc, &para_ids);
    }
    apply_korean_defaults(ko_doc, DEFAULT_KOREAN_FONT);

    let en_rel = file_name_string(en_path)?;
    let ko_rel = file_name_string(ko_path)?;

    let en_sidecar = build_sidecar(bilingual, Lang::En, ko_rel);
    let ko_sidecar = build_sidecar(bilingual, Lang::Ko, en_rel);

    let en_raw = wordcraft_docx::write(en_doc).map_err(|e| IoError::Docx(e.to_string()))?;
    let ko_raw = wordcraft_docx::write(ko_doc).map_err(|e| IoError::Docx(e.to_string()))?;

    let en_final = inject_sidecar(&en_raw, &en_sidecar)?;
    let ko_final = inject_sidecar(&ko_raw, &ko_sidecar)?;

    write_pair_two_phase(en_path, &en_final, ko_path, &ko_final)
}

pub(crate) fn write_pair_two_phase(en_path: &Path, en_bytes: &[u8], ko_path: &Path, ko_bytes: &[u8]) -> Result<(), IoError> {
    let en_tmp = temp_sibling(en_path)?;
    let ko_tmp = temp_sibling(ko_path)?;

    if let Err(e) = write_and_sync(&en_tmp, en_bytes) {
        let _ = std::fs::remove_file(&en_tmp);
        return Err(e);
    }
    if let Err(e) = write_and_sync(&ko_tmp, ko_bytes) {
        let _ = std::fs::remove_file(&en_tmp);
        let _ = std::fs::remove_file(&ko_tmp);
        return Err(e);
    }

    let en_bak = if en_path.exists() {
        let bak = temp_sibling(en_path)?;
        if let Err(e) = std::fs::rename(en_path, &bak) {
            let _ = std::fs::remove_file(&en_tmp);
            let _ = std::fs::remove_file(&ko_tmp);
            return Err(IoError::Io(e));
        }
        Some(bak)
    } else {
        None
    };

    if let Err(e) = std::fs::rename(&en_tmp, en_path) {
        let _ = std::fs::remove_file(&en_tmp);
        let _ = std::fs::remove_file(&ko_tmp);
        if let Some(bak) = en_bak {
            let _ = std::fs::rename(bak, en_path);
        }
        return Err(IoError::Io(e));
    }
    if let Err(e) = std::fs::rename(&ko_tmp, ko_path) {
        let _ = std::fs::remove_file(&ko_tmp);
        if let Some(bak) = en_bak {
            let _ = std::fs::remove_file(en_path);
            let _ = std::fs::rename(bak, en_path);
        } else {
            let _ = std::fs::remove_file(en_path);
        }
        return Err(IoError::Io(e));
    }
    if let Some(bak) = en_bak {
        let _ = std::fs::remove_file(bak);
    }
    Ok(())
}

fn write_and_sync(path: &Path, bytes: &[u8]) -> Result<(), IoError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

fn temp_sibling(path: &Path) -> Result<PathBuf, IoError> {
    let name = file_name_string(path)?;
    let tmp_name = format!(".{name}.{}.tmp", uuid::Uuid::new_v4().simple());
    Ok(path.parent().unwrap_or_else(|| Path::new("")).join(tmp_name))
}

fn file_name_string(path: &Path) -> Result<String, IoError> {
    path.file_name().and_then(|s| s.to_str()).map(str::to_owned).ok_or_else(|| IoError::InvalidPath(path.display().to_string()))
}

fn validate_partner_filename(rel: &str) -> Result<&Path, IoError> {
    use std::path::Component;
    let p = Path::new(rel);
    let mut comps = p.components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => Ok(p),
        _ => Err(IoError::InvalidPath(format!("unsafe sidecar partner path: {rel}"))),
    }
}

fn build_sidecar(bilingual: &BilingualDoc, self_lang: Lang, partner_rel: String) -> BiwordSidecar {
    let paragraphs = bilingual
        .paragraphs
        .iter()
        .map(|p| SidecarPara {
            id: p.id,
            status: p.status.clone(),
            source: p.source,
            hash_en: p.hash_en,
            hash_ko: p.hash_ko,
            reviewed: p.reviewed,
            was_manual: p.was_manual,
            is_toc: p.is_toc,
            prefix_en: p.en.prefix.clone(),
            prefix_ko: p.ko.prefix.clone(),
            links: p.links.clone(),
        })
        .collect();
    BiwordSidecar {
        version: 1,
        pair_id: bilingual.pair_id,
        self_lang,
        partner_relative_path: partner_rel,
        internal_provider_only: bilingual.internal_provider_only,
        paragraphs,
        doc_glossary: bilingual.doc_glossary.clone(),
    }
}

/// Open either file of a paired `_EN`/`_KR` contract, or an unpaired plain `.docx`.
pub fn open_pair(path: &Path, suffixes: &PairSuffixes) -> Result<OpenedPair, IoError> {
    let primary_bytes = std::fs::read(path)?;
    let sidecar_opt = read_sidecar(&primary_bytes)?;
    let primary_doc = wordcraft_docx::read(&primary_bytes).map_err(|e| IoError::Docx(e.to_string()))?;

    if let Some(sidecar) = sidecar_opt {
        let partner_name = validate_partner_filename(&sidecar.partner_relative_path)?;
        let partner_path = path.parent().unwrap_or_else(|| Path::new("")).join(partner_name);
        if partner_path.exists() {
            let partner_bytes = std::fs::read(&partner_path)?;
            let partner_doc = wordcraft_docx::read(&partner_bytes).map_err(|e| IoError::Docx(e.to_string()))?;
            let (en_doc, ko_doc, en_path, ko_path) = match sidecar.self_lang {
                Lang::En => (primary_doc, partner_doc, path.to_path_buf(), partner_path),
                Lang::Ko => (partner_doc, primary_doc, partner_path, path.to_path_buf()),
            };
            let (bilingual, unmatched) = reconstruct_bilingual(&sidecar, &en_doc, &ko_doc);
            return Ok(OpenedPair { en_doc, ko_doc, bilingual, en_path, ko_path, unmatched });
        }
    }

    // Unpaired plain DOCX: detect dominant language and mirror an empty partner document.
    let texts = collect_paragraph_texts(&primary_doc);
    let toc_flags = collect_toc_flags(&primary_doc);
    let lang = detect_lang_from_filename(path, suffixes).unwrap_or_else(|| detect_dominant_lang(&texts));
    let mut bilingual = BilingualDoc::from_single_side(lang, &texts);
    for (p, is_toc) in bilingual.paragraphs.iter_mut().zip(toc_flags) {
        p.is_toc = is_toc;
    }

    let mut partner_doc = build_empty_mirror(&primary_doc);
    sync_structure(&primary_doc, &mut partner_doc);
    let (en_path, ko_path) = derive_pair_paths(path, suffixes);
    let (en_doc, ko_doc) = match lang {
        Lang::En => {
            apply_korean_defaults(&mut partner_doc, DEFAULT_KOREAN_FONT);
            (primary_doc, partner_doc)
        }
        Lang::Ko => (partner_doc, primary_doc),
    };

    Ok(OpenedPair { en_doc, ko_doc, bilingual, en_path, ko_path, unmatched: Vec::new() })
}

fn reconstruct_bilingual(sidecar: &BiwordSidecar, en_doc: &Document, ko_doc: &Document) -> (BilingualDoc, Vec<UnmatchedPara>) {
    let en_texts = collect_paragraph_texts(en_doc);
    let ko_texts = collect_paragraph_texts(ko_doc);
    let en_bms = extract_bookmarks(en_doc);
    let ko_bms = extract_bookmarks(ko_doc);

    let mut unmatched = Vec::new();
    let mut paragraphs = Vec::with_capacity(sidecar.paragraphs.len());

    let mut used_en = vec![false; en_texts.len()];
    let mut used_ko = vec![false; ko_texts.len()];

    for (idx, meta) in sidecar.paragraphs.iter().enumerate() {
        let short = bookmark_name(meta.id);
        let short_hex = short.strip_prefix("_bw_").unwrap_or("");

        let en_idx = find_matching_para_idx(short_hex, idx, &meta.prefix_en, &en_bms, &en_texts, &used_en);
        let ko_idx = find_matching_para_idx(short_hex, idx, &meta.prefix_ko, &ko_bms, &ko_texts, &used_ko);

        let en_text = en_idx
            .map(|i| {
                used_en[i] = true;
                en_texts[i].clone()
            })
            .unwrap_or_default();
        let ko_text = ko_idx
            .map(|i| {
                used_ko[i] = true;
                ko_texts[i].clone()
            })
            .unwrap_or_default();

        let en_side = split_sentences(&en_text, Lang::En, idx + 1);
        let ko_side = split_sentences(&ko_text, Lang::Ko, idx + 1);
        let cur_en = content_hash(&en_side.text);
        let cur_ko = content_hash(&ko_side.text);

        let status = reconcile_status(meta, cur_en, cur_ko, en_side.is_empty(), ko_side.is_empty());
        let reviewed = meta.reviewed && status == meta.status;

        paragraphs.push(Paragraph {
            id: meta.id,
            en: en_side,
            ko: ko_side,
            links: meta.links.clone(),
            status,
            source: meta.source,
            hash_en: cur_en,
            hash_ko: cur_ko,
            reviewed,
            was_manual: meta.was_manual,
            is_toc: meta.is_toc,
            pending_edit: None,
            warnings: Vec::new(),
        });
    }

    for (i, used) in used_en.into_iter().enumerate() {
        if !used {
            unmatched.push(UnmatchedPara { lang: Lang::En, index: i, text: en_texts[i].clone() });
        }
    }
    for (i, used) in used_ko.into_iter().enumerate() {
        if !used {
            unmatched.push(UnmatchedPara { lang: Lang::Ko, index: i, text: ko_texts[i].clone() });
        }
    }

    let bilingual = BilingualDoc {
        pair_id: sidecar.pair_id,
        lang_pair: Default::default(),
        internal_provider_only: sidecar.internal_provider_only,
        paragraphs,
        doc_glossary: sidecar.doc_glossary.clone(),
    };
    (bilingual, unmatched)
}

fn find_matching_para_idx(
    target_hex: &str,
    order_idx: usize,
    expected_prefix: &str,
    bookmarks: &[Option<String>],
    texts: &[String],
    used: &[bool],
) -> Option<usize> {
    // 1. Exact hidden bookmark match.
    if let Some(pos) = bookmarks.iter().enumerate().position(|(i, bm)| !used[i] && bm.as_deref() == Some(target_hex)) {
        return Some(pos);
    }
    // 2. Fallback when Word stripped a bookmark: match same clause prefix among unused paragraphs.
    if !expected_prefix.trim().is_empty()
        && let Some(pos) = texts
            .iter()
            .enumerate()
            .position(|(i, t)| !used[i] && (extract_prefix(t, Lang::En).0 == expected_prefix || extract_prefix(t, Lang::Ko).0 == expected_prefix))
    {
        return Some(pos);
    }
    // 3. Fallback by document order.
    if order_idx < texts.len() && !used[order_idx] { Some(order_idx) } else { None }
}

fn reconcile_status(meta: &SidecarPara, cur_en: u64, cur_ko: u64, en_empty: bool, ko_empty: bool) -> ParaStatus {
    if en_empty || ko_empty {
        return ParaStatus::Untranslated;
    }
    let en_changed = cur_en != meta.hash_en;
    let ko_changed = cur_ko != meta.hash_ko;
    if !en_changed && !ko_changed {
        return meta.status.clone();
    }
    if en_changed && !ko_changed {
        ParaStatus::Stale(Lang::En)
    } else if ko_changed && !en_changed {
        ParaStatus::Stale(Lang::Ko)
    } else {
        ParaStatus::Stale(meta.source.unwrap_or(Lang::En))
    }
}

fn detect_dominant_lang(texts: &[String]) -> Lang {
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

fn build_empty_mirror(source: &Document) -> Document {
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
