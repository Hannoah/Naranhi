use std::io::{Cursor, Read, Write};

use bilingual_core::{GlossaryEntry, Lang, ParaId, ParaStatus, SentLink};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use crate::error::IoError;

pub const SIDECAR_PART: &str = "customXml/biword.xml";
pub const SIDECAR_PROPS_PART: &str = "customXml/biwordProps.xml";
pub const SIDECAR_RELS_PART: &str = "customXml/_rels/biword.xml.rels";
pub const SIDECAR_REL_ID: &str = "rIdBiwordSidecar1";
pub const SIDECAR_SCHEMA_URI: &str = "urn:naranhi:biword:v1";

const CUSTOM_XML_REL_TYPE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/customXml";
const CUSTOM_XML_PROPS_REL_TYPE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/customXmlProps";
const CUSTOM_XML_PROPS_CONTENT_TYPE: &str = "application/vnd.openxmlformats-officedocument.customXmlProperties+xml";

/// Per-paragraph metadata persisted in `customXml/biword.xml`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidecarPara {
    pub id: ParaId,
    pub status: ParaStatus,
    pub source: Option<Lang>,
    pub hash_en: u64,
    pub hash_ko: u64,
    pub reviewed: bool,
    #[serde(default)]
    pub was_manual: bool,
    #[serde(default)]
    pub is_toc: bool,
    pub prefix_en: String,
    pub prefix_ko: String,
    pub links: Vec<SentLink>,
}

/// Companion metadata stored inside `customXml/biword.xml` so Microsoft Word preserves it cleanly.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BiwordSidecar {
    pub version: u32,
    pub pair_id: Uuid,
    pub self_lang: Lang,
    pub partner_relative_path: String,
    pub internal_provider_only: bool,
    pub paragraphs: Vec<SidecarPara>,
    #[serde(default)]
    pub doc_glossary: Vec<GlossaryEntry>,
}

impl BiwordSidecar {
    pub fn to_xml(&self) -> Result<String, IoError> {
        let json = serde_json::to_string(self).map_err(|e| IoError::Sidecar(e.to_string()))?;
        let escaped = escape_xml(&json);
        Ok(format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<biword xmlns=\"{SIDECAR_SCHEMA_URI}\" version=\"{}\">{escaped}</biword>",
            self.version
        ))
    }

    pub fn from_xml(xml: &str) -> Result<Self, IoError> {
        use quick_xml::Reader;
        use quick_xml::events::Event;

        let mut reader = Reader::from_str(xml);
        let mut inside = false;
        let mut found = false;
        let mut json = String::new();

        loop {
            match reader.read_event().map_err(|e| IoError::Sidecar(format!("biword.xml parse error: {e}")))? {
                Event::Start(ref e) if e.local_name().as_ref() == b"biword" => {
                    inside = true;
                    found = true;
                }
                Event::End(ref e) if e.local_name().as_ref() == b"biword" => break,
                Event::Text(ref t) if inside => {
                    json.push_str(&t.decode().map_err(|e| IoError::Sidecar(e.to_string()))?);
                }
                Event::CData(ref t) if inside => {
                    json.push_str(&t.decode().map_err(|e| IoError::Sidecar(e.to_string()))?);
                }
                Event::GeneralRef(ref g) if inside => match g.resolve_char_ref() {
                    Ok(Some(ch)) => json.push(ch),
                    Ok(None) => {
                        let name: &[u8] = g.as_ref();
                        match name {
                            b"amp" => json.push('&'),
                            b"lt" => json.push('<'),
                            b"gt" => json.push('>'),
                            b"quot" => json.push('"'),
                            b"apos" => json.push('\''),
                            other => {
                                let name = String::from_utf8_lossy(other);
                                return Err(IoError::Sidecar(format!("unknown XML entity &{name}; in biword.xml")));
                            }
                        }
                    }
                    Err(e) => return Err(IoError::Sidecar(format!("invalid char ref in biword.xml: {e}"))),
                },
                Event::Eof => break,
                _ => {}
            }
        }
        if !found {
            return Err(IoError::Sidecar("missing <biword> element".to_string()));
        }
        serde_json::from_str(&json).map_err(|e| IoError::Sidecar(e.to_string()))
    }
}

fn escape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Inject or replace `customXml/biword.xml` and its OOXML relationships/content-type entries.
pub fn inject_sidecar(docx_bytes: &[u8], sidecar: &BiwordSidecar) -> Result<Vec<u8>, IoError> {
    let sidecar_xml = sidecar.to_xml()?;
    let props_xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<ds:datastoreItem ds:itemID=\"{{{}}}\" xmlns:ds=\"http://schemas.openxmlformats.org/officeDocument/2006/customXml\">\
<ds:schemaRefs><ds:schemaRef ds:uri=\"{SIDECAR_SCHEMA_URI}\"/></ds:schemaRefs></ds:datastoreItem>",
        sidecar.pair_id
    );
    let sidecar_rels = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"{CUSTOM_XML_PROPS_REL_TYPE}\" Target=\"biwordProps.xml\"/></Relationships>"
    );

    let mut reader = ZipArchive::new(Cursor::new(docx_bytes))?;
    let mut out_buf = Cursor::new(Vec::new());
    let mut writer = ZipWriter::new(&mut out_buf);
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    let mut saw_content_types = false;
    let mut saw_doc_rels = false;

    for i in 0..reader.len() {
        let mut entry = reader.by_index(i)?;
        let name = entry.name().to_string();
        if matches!(name.as_str(), SIDECAR_PART | SIDECAR_PROPS_PART | SIDECAR_RELS_PART) {
            continue;
        }
        let mut data = Vec::new();
        entry.read_to_end(&mut data)?;

        if name == "[Content_Types].xml" {
            saw_content_types = true;
            let text = String::from_utf8(data).map_err(|e| IoError::Sidecar(format!("content types utf8: {e}")))?;
            data = ensure_content_type(&text).into_bytes();
        } else if name == "word/_rels/document.xml.rels" {
            saw_doc_rels = true;
            let text = String::from_utf8(data).map_err(|e| IoError::Sidecar(format!("document rels utf8: {e}")))?;
            data = ensure_doc_rel(&text).into_bytes();
        }

        writer.start_file(&name, opts)?;
        writer.write_all(&data)?;
    }

    if !saw_content_types {
        return Err(IoError::Sidecar("missing [Content_Types].xml in docx".to_string()));
    }
    if !saw_doc_rels {
        return Err(IoError::Sidecar("missing word/_rels/document.xml.rels in docx".to_string()));
    }

    writer.start_file(SIDECAR_PART, opts)?;
    writer.write_all(sidecar_xml.as_bytes())?;
    writer.start_file(SIDECAR_PROPS_PART, opts)?;
    writer.write_all(props_xml.as_bytes())?;
    writer.start_file(SIDECAR_RELS_PART, opts)?;
    writer.write_all(sidecar_rels.as_bytes())?;

    writer.finish()?;
    Ok(out_buf.into_inner())
}

/// Read `customXml/biword.xml` from a `.docx` package if present.
pub fn read_sidecar(docx_bytes: &[u8]) -> Result<Option<BiwordSidecar>, IoError> {
    let mut reader = ZipArchive::new(Cursor::new(docx_bytes))?;
    let mut file = match reader.by_name(SIDECAR_PART) {
        Ok(f) => f,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(IoError::Zip(e)),
    };
    let mut xml = String::new();
    file.read_to_string(&mut xml)?;
    BiwordSidecar::from_xml(&xml).map(Some)
}

fn ensure_content_type(xml: &str) -> String {
    if xml.contains("/customXml/biwordProps.xml") {
        return xml.to_string();
    }
    let override_tag = format!("<Override PartName=\"/customXml/biwordProps.xml\" ContentType=\"{CUSTOM_XML_PROPS_CONTENT_TYPE}\"/>");
    if let Some(pos) = xml.rfind("</Types>") { format!("{}{override_tag}{}", &xml[..pos], &xml[pos..]) } else { xml.to_string() }
}

fn ensure_doc_rel(xml: &str) -> String {
    if xml.contains("../customXml/biword.xml") {
        return xml.to_string();
    }
    let rel_tag = format!("<Relationship Id=\"{SIDECAR_REL_ID}\" Type=\"{CUSTOM_XML_REL_TYPE}\" Target=\"../customXml/biword.xml\"/>");
    if let Some(pos) = xml.rfind("</Relationships>") { format!("{}{rel_tag}{}", &xml[..pos], &xml[pos..]) } else { xml.to_string() }
}
