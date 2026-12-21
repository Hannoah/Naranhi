use std::sync::Arc;

use bilingual_core::ParaId;
use wordcraft_doc::para::OBJ;
use wordcraft_doc::{Block, Blocks, CharProps, Document, InlineObject, Paragraph, Run};

pub const BOOKMARK_PREFIX: &str = "_bw_";

/// Hidden Word bookmark name (`_bw_<first 16 lowercase hex chars of ParaId>`).
/// Leading underscore hides the bookmark by default in Microsoft Word.
pub fn bookmark_name(id: ParaId) -> String {
    let hex = id.simple().to_string();
    let short: String = hex.chars().take(16).collect();
    format!("{BOOKMARK_PREFIX}{short}")
}

/// Extract the 16-char hex prefix if `name` is a Naranhi/BiWord hidden bookmark.
pub fn parse_bookmark_prefix(name: &str) -> Option<&str> {
    name.strip_prefix(BOOKMARK_PREFIX)
}

/// Collect paragraph references across the body and nested tables in deterministic document order.
pub fn collect_paragraph_texts(doc: &Document) -> Vec<String> {
    let mut out = Vec::new();
    collect_texts_in_blocks(&doc.body, &mut out);
    out
}

fn collect_texts_in_blocks(blocks: &Blocks, out: &mut Vec<String>) {
    for block in blocks {
        match block.as_ref() {
            Block::Para(p) => out.push(p.plain_text()),
            Block::Table(t) => {
                for row in &t.rows {
                    for cell in &row.cells {
                        collect_texts_in_blocks(&cell.blocks, out);
                    }
                }
            }
        }
    }
}

/// Extract the `_bw_*` bookmark prefix (if present) for each paragraph in deterministic traversal order.
pub fn extract_bookmarks(doc: &Document) -> Vec<Option<String>> {
    let mut out = Vec::new();
    extract_in_blocks(&doc.body, &mut out);
    out
}

fn extract_in_blocks(blocks: &Blocks, out: &mut Vec<Option<String>>) {
    for block in blocks {
        match block.as_ref() {
            Block::Para(p) => {
                let found = p.objects.iter().find_map(|obj| match obj {
                    InlineObject::BookmarkStart { name } => parse_bookmark_prefix(name).map(str::to_owned),
                    _ => None,
                });
                out.push(found);
            }
            Block::Table(t) => {
                for row in &t.rows {
                    for cell in &row.cells {
                        extract_in_blocks(&cell.blocks, out);
                    }
                }
            }
        }
    }
}

/// Idempotently embed hidden `_bw_<prefix>` BookmarkStart/BookmarkEnd pairs on every paragraph
/// in deterministic document order (body and table cells).
pub fn embed_bookmarks(doc: &mut Document, para_ids: &[ParaId]) {
    let mut idx = 0usize;
    embed_in_blocks(&mut doc.body, para_ids, &mut idx);
}

fn embed_in_blocks(blocks: &mut Blocks, para_ids: &[ParaId], idx: &mut usize) {
    for block_arc in blocks.iter_mut() {
        let block = Arc::make_mut(block_arc);
        match block {
            Block::Para(p) => {
                strip_bw_bookmarks(p);
                if let Some(id) = para_ids.get(*idx) {
                    let name = bookmark_name(*id);
                    insert_bookmark_pair(p, &name);
                }
                *idx += 1;
            }
            Block::Table(t) => {
                for row in &mut t.rows {
                    for cell in &mut row.cells {
                        embed_in_blocks(&mut cell.blocks, para_ids, idx);
                    }
                }
            }
        }
    }
}

fn strip_bw_bookmarks(para: &mut Paragraph) {
    let mut new_text = String::with_capacity(para.text.len());
    let mut new_objs = Vec::with_capacity(para.objects.len());
    let mut run_bytes = expand_runs(&para.runs, para.text.len());
    let mut kept_props: Vec<CharProps> = Vec::with_capacity(para.text.len());

    let mut obj_idx = 0usize;
    let mut byte_pos = 0usize;
    for ch in para.text.chars() {
        let len = ch.len_utf8();
        let drop_obj = if ch == OBJ {
            let is_bw = para.objects.get(obj_idx).is_some_and(|o| match o {
                InlineObject::BookmarkStart { name } | InlineObject::BookmarkEnd { name } => name.starts_with(BOOKMARK_PREFIX),
                _ => false,
            });
            if !is_bw && let Some(o) = para.objects.get(obj_idx) {
                new_objs.push(o.clone());
            }
            obj_idx += 1;
            is_bw
        } else {
            false
        };
        if !drop_obj {
            new_text.push(ch);
            for b in 0..len {
                kept_props.push(run_bytes.get(byte_pos + b).cloned().unwrap_or_default());
            }
        }
        byte_pos += len;
    }

    run_bytes.clear();
    para.text = new_text;
    para.objects = new_objs;
    para.runs = compress_runs(&kept_props);
    para.touch();
}

fn insert_bookmark_pair(para: &mut Paragraph, name: &str) {
    let obj_len = OBJ.len_utf8();
    let start_obj = InlineObject::BookmarkStart { name: name.to_string() };
    let end_obj = InlineObject::BookmarkEnd { name: name.to_string() };

    let mut text = String::with_capacity(para.text.len() + obj_len * 2);
    text.push(OBJ);
    text.push_str(&para.text);
    text.push(OBJ);

    let mut objs = Vec::with_capacity(para.objects.len() + 2);
    objs.push(start_obj);
    objs.extend(std::mem::take(&mut para.objects));
    objs.push(end_obj);

    let mut runs = Vec::with_capacity(para.runs.len() + 2);
    let edge_props = para.mark.clone();
    runs.push(Run { len: obj_len, props: edge_props.clone() });
    runs.extend(std::mem::take(&mut para.runs));
    runs.push(Run { len: obj_len, props: edge_props });

    para.text = text;
    para.objects = objs;
    para.runs = runs;
    para.touch();
}

fn expand_runs(runs: &[Run], total_len: usize) -> Vec<CharProps> {
    let mut out = Vec::with_capacity(total_len);
    for r in runs {
        for _ in 0..r.len {
            out.push(r.props.clone());
        }
    }
    out.resize(total_len, CharProps::default());
    out
}

fn compress_runs(bytes: &[CharProps]) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    for props in bytes {
        if let Some(last) = runs.last_mut()
            && last.props == *props
        {
            last.len += 1;
            continue;
        }
        runs.push(Run { len: 1, props: props.clone() });
    }
    runs
}
