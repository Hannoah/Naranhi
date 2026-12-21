use std::sync::Arc;

use wordcraft_doc::{Block, Blocks, Document, InlineObject, Paragraph};

/// Metric-compatible open-source font substitutes for common contract fonts.
pub const FONT_SUBSTITUTES: &[(&str, &str)] =
    &[("Calibri", "Carlito"), ("Cambria", "Caladea"), ("Arial", "Liberation Sans"), ("Times New Roman", "Liberation Serif")];

pub const DEFAULT_KOREAN_FONT: &str = "Malgun Gothic";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontResolution {
    Installed(String),
    Substituted { requested: String, substitute: String },
    Missing(String),
}

/// Resolve a requested font family against installed names and metric-compatible substitutes.
pub fn resolve_font(requested: &str, installed_families: &[String]) -> FontResolution {
    if installed_families.iter().any(|f| f.eq_ignore_ascii_case(requested)) {
        return FontResolution::Installed(requested.to_string());
    }
    for (orig, sub) in FONT_SUBSTITUTES {
        if orig.eq_ignore_ascii_case(requested) {
            return FontResolution::Substituted { requested: requested.to_string(), substitute: (*sub).to_string() };
        }
    }
    FontResolution::Missing(requested.to_string())
}

/// Ensure Korean document runs carry an East Asian font and `ko-KR` language tag.
pub fn apply_korean_defaults(doc: &mut Document, ea_font: &str) {
    apply_ea_in_blocks(&mut doc.body, ea_font);
}

fn apply_ea_in_blocks(blocks: &mut Blocks, ea_font: &str) {
    for block_arc in blocks.iter_mut() {
        let block = Arc::make_mut(block_arc);
        match block {
            Block::Para(p) => {
                if p.mark.font_ea.is_none() {
                    p.mark.font_ea = Some(ea_font.to_string());
                }
                if p.mark.lang_ea.is_none() {
                    p.mark.lang_ea = Some("ko-KR".to_string());
                }
                for run in &mut p.runs {
                    if run.props.font_ea.is_none() {
                        run.props.font_ea = Some(ea_font.to_string());
                    }
                    if run.props.lang_ea.is_none() {
                        run.props.lang_ea = Some("ko-KR".to_string());
                    }
                }
                p.touch();
            }
            Block::Table(t) => {
                for row in &mut t.rows {
                    for cell in &mut row.cells {
                        apply_ea_in_blocks(&mut cell.blocks, ea_font);
                    }
                }
            }
        }
    }
}

/// Synchronize numbering definitions, heading styles, and paragraph numbering references
/// from `source` to `target` so clause numbers (e.g. 3.2) stay aligned across EN/KR.
pub fn sync_structure(source: &Document, target: &mut Document) {
    target.numbering = Arc::clone(&source.numbering);
    target.styles = Arc::clone(&source.styles);
    target.last_section = source.last_section.clone();

    let mut src_meta: Vec<(Option<String>, Option<wordcraft_doc::props::NumRef>)> = Vec::new();
    collect_para_structure(&source.body, &mut src_meta);
    let mut idx = 0usize;
    apply_para_structure(&mut target.body, &src_meta, &mut idx);
}

fn collect_para_structure(blocks: &Blocks, out: &mut Vec<(Option<String>, Option<wordcraft_doc::props::NumRef>)>) {
    for b in blocks {
        match b.as_ref() {
            Block::Para(p) => out.push((p.props.style.clone(), p.props.numbering)),
            Block::Table(t) => {
                for row in &t.rows {
                    for cell in &row.cells {
                        collect_para_structure(&cell.blocks, out);
                    }
                }
            }
        }
    }
}

fn apply_para_structure(blocks: &mut Blocks, meta: &[(Option<String>, Option<wordcraft_doc::props::NumRef>)], idx: &mut usize) {
    for block_arc in blocks.iter_mut() {
        let block = Arc::make_mut(block_arc);
        match block {
            Block::Para(p) => {
                if let Some((style, num)) = meta.get(*idx) {
                    if p.props.style.is_none() {
                        p.props.style = style.clone();
                    }
                    if p.props.numbering.is_none() {
                        p.props.numbering = *num;
                    }
                }
                *idx += 1;
            }
            Block::Table(t) => {
                for row in &mut t.rows {
                    for cell in &mut row.cells {
                        apply_para_structure(&mut cell.blocks, meta, idx);
                    }
                }
            }
        }
    }
}

/// Detect whether a paragraph is part of a Table of Contents (style or `TOC` field code).
pub fn is_toc_paragraph(para: &Paragraph) -> bool {
    if let Some(style) = para.props.style.as_deref()
        && style.to_ascii_lowercase().starts_with("toc")
    {
        return true;
    }
    para.objects.iter().any(|o| match o {
        InlineObject::Field { instr, .. } => instr.trim_start().to_ascii_uppercase().starts_with("TOC"),
        _ => false,
    })
}

/// Collect `is_toc` flags across all body and table cell paragraphs in deterministic order.
pub fn collect_toc_flags(doc: &Document) -> Vec<bool> {
    let mut out = Vec::new();
    collect_toc_in_blocks(&doc.body, &mut out);
    out
}

fn collect_toc_in_blocks(blocks: &Blocks, out: &mut Vec<bool>) {
    for b in blocks {
        match b.as_ref() {
            Block::Para(p) => out.push(is_toc_paragraph(p)),
            Block::Table(t) => {
                for row in &t.rows {
                    for cell in &row.cells {
                        collect_toc_in_blocks(&cell.blocks, out);
                    }
                }
            }
        }
    }
}
