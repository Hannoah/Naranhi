//! Atomic `_EN.docx`/`_KR.docx` pair I/O, hidden bookmarks, `customXml/biword.xml` sidecar, and font/structure helpers.

pub mod bookmarks;
pub mod error;
pub mod fonts;
pub mod naming;
pub mod pair;
pub mod sidecar;

pub use bookmarks::{bookmark_name, collect_paragraph_texts, embed_bookmarks, extract_bookmarks, parse_bookmark_prefix};
pub use error::IoError;
pub use fonts::{
    DEFAULT_KOREAN_FONT, FONT_SUBSTITUTES, FontResolution, apply_korean_defaults, collect_toc_flags, is_toc_paragraph, resolve_font, sync_structure,
};
pub use naming::{PairSuffixes, derive_pair_paths, detect_lang_from_filename};
pub use pair::{OpenedPair, UnmatchedPara, open_pair, save_pair_atomic};
pub use sidecar::{BiwordSidecar, SIDECAR_PART, SidecarPara, inject_sidecar, read_sidecar};

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use bilingual_core::{BilingualDoc, GlossaryEntry, Lang, ParaStatus, Paragraph, ProposedSentence, Scope};
    use wordcraft_doc::{Block, CharProps, Document, Paragraph as DocPara};

    use crate::bookmarks::{bookmark_name, extract_bookmarks};
    use crate::fonts::{FontResolution, resolve_font};
    use crate::naming::{PairSuffixes, derive_pair_paths};
    use crate::pair::{open_pair, save_pair_atomic};
    use crate::sidecar::read_sidecar;

    fn make_doc(lines: &[&str]) -> Document {
        let mut doc = Document::new();
        doc.body = lines.iter().map(|l| Arc::new(Block::Para(DocPara::with_text(l, CharProps::default())))).collect();
        doc
    }

    #[test]
    fn atomic_pair_save_and_reload_from_either_side() {
        let dir = std::env::temp_dir().join(format!("naranhi_io_test_{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let (en_path, ko_path) = derive_pair_paths(&dir.join("Service_Agreement.docx"), &PairSuffixes::default());
        assert!(en_path.ends_with("Service_Agreement_EN.docx"));
        assert!(ko_path.ends_with("Service_Agreement_KR.docx"));

        let mut en_doc = make_doc(&["1.1 The Client shall pay USD 100.", "1.2 Confidentiality survives for 5 years."]);
        let mut ko_doc = make_doc(&["1.1 고객은 미화 100달러를 지급하여야 한다.", "1.2 비밀유지 의무는 5년간 존속한다."]);

        let mut bilingual = BilingualDoc::new();
        let mut p1 = Paragraph::from_source(Lang::En, "1.1 The Client shall pay USD 100.".into(), 1);
        p1.apply_translation(
            Lang::Ko,
            &[ProposedSentence { sid: "1.1".into(), text: "고객은 미화 100달러를 지급하여야 한다.".into(), split: false }],
            1,
        );
        let p2 = Paragraph::from_both("1.2 Confidentiality survives for 5 years.".into(), "1.2 비밀유지 의무는 5년간 존속한다.".into(), 2);
        let id1 = p1.id;
        bilingual.paragraphs = vec![p1, p2];
        bilingual.doc_glossary = vec![GlossaryEntry::new("Client", "고객", Scope::Document)];

        save_pair_atomic(&mut en_doc, &mut ko_doc, &bilingual, &en_path, &ko_path).unwrap();
        assert!(en_path.exists());
        assert!(ko_path.exists());

        // Check sidecar XML and hidden bookmarks inside raw bytes.
        let en_bytes = std::fs::read(&en_path).unwrap();
        let sidecar = read_sidecar(&en_bytes).unwrap().expect("sidecar present");
        assert_eq!(sidecar.pair_id, bilingual.pair_id);
        assert_eq!(sidecar.doc_glossary.len(), 1);

        let bms = extract_bookmarks(&en_doc);
        assert_eq!(bms[0].as_deref(), bookmark_name(id1).strip_prefix("_bw_"));

        // Reload from the KR side and verify pairing.
        let opened = open_pair(&ko_path, &PairSuffixes::default()).unwrap();
        assert_eq!(opened.bilingual.pair_id, bilingual.pair_id);
        assert_eq!(opened.bilingual.paragraphs.len(), 2);
        assert_eq!(opened.bilingual.paragraphs[0].status, ParaStatus::Synced);
        assert_eq!(opened.bilingual.doc_glossary.len(), 1);
        assert!(opened.unmatched.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn simulated_external_word_edit_marks_stale_even_without_bookmark() {
        let dir = std::env::temp_dir().join(format!("naranhi_io_edit_{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let en_path = dir.join("NDA_EN.docx");
        let ko_path = dir.join("NDA_KR.docx");

        let mut en_doc = make_doc(&["2.1 Term is 3 years."]);
        let mut ko_doc = make_doc(&["2.1 기간은 3년이다."]);
        let mut bilingual = BilingualDoc::new();
        bilingual.paragraphs.push(Paragraph::from_both("2.1 Term is 3 years.".into(), "2.1 기간은 3년이다.".into(), 1));
        save_pair_atomic(&mut en_doc, &mut ko_doc, &bilingual, &en_path, &ko_path).unwrap();

        // Simulate Word editing EN paragraph text and stripping bookmark while preserving customXml.
        let orig_bytes = std::fs::read(&en_path).unwrap();
        let sidecar = read_sidecar(&orig_bytes).unwrap().unwrap();
        let edited_en = make_doc(&["2.1 Term is 5 years."]);
        let edited_raw = wordcraft_docx::write(&edited_en).unwrap();
        let edited_with_sidecar = crate::sidecar::inject_sidecar(&edited_raw, &sidecar).unwrap();
        std::fs::write(&en_path, edited_with_sidecar).unwrap();

        let reopened = open_pair(&en_path, &PairSuffixes::default()).unwrap();
        assert_eq!(reopened.bilingual.paragraphs[0].status, ParaStatus::Stale(Lang::En));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unpaired_plain_docx_opens_with_mirrored_empty_partner() {
        let dir = std::env::temp_dir().join(format!("naranhi_io_single_{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let src_path = dir.join("Plain.docx");
        let doc = make_doc(&["1. Purpose", "This agreement governs confidentiality."]);
        std::fs::write(&src_path, wordcraft_docx::write(&doc).unwrap()).unwrap();

        let opened = open_pair(&src_path, &PairSuffixes::default()).unwrap();
        assert_eq!(opened.bilingual.paragraphs.len(), 2);
        assert!(opened.bilingual.paragraphs.iter().all(|p| p.status == ParaStatus::Untranslated));
        assert!(opened.en_path.ends_with("Plain_EN.docx"));
        assert!(opened.ko_path.ends_with("Plain_KR.docx"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn font_substitution_matches_design_spec() {
        assert_eq!(resolve_font("Calibri", &[]), FontResolution::Substituted { requested: "Calibri".into(), substitute: "Carlito".into() });
        assert_eq!(resolve_font("Arial", &["Arial".into()]), FontResolution::Installed("Arial".into()));
        assert_eq!(resolve_font("UnknownContractFont", &[]), FontResolution::Missing("UnknownContractFont".into()));
    }

    #[test]
    fn real_contract_pair_save_for_word_verification() {
        let src = std::path::Path::new("../../verification/phase1_contracts/01_mutual_nda_en.docx");
        if !src.exists() {
            return;
        }
        let mut opened = open_pair(src, &PairSuffixes::default()).unwrap();
        let out_dir = std::env::var_os("NARANHI_VERIFY_PAIR_OUT")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::env::temp_dir().join(format!("naranhi_real_pair_{}", uuid::Uuid::new_v4().simple())));
        std::fs::create_dir_all(&out_dir).unwrap();
        let en_path = out_dir.join("pair_verify_EN.docx");
        let ko_path = out_dir.join("pair_verify_KR.docx");
        save_pair_atomic(&mut opened.en_doc, &mut opened.ko_doc, &opened.bilingual, &en_path, &ko_path).unwrap();
        let reloaded = open_pair(&en_path, &PairSuffixes::default()).unwrap();
        assert_eq!(reloaded.bilingual.pair_id, opened.bilingual.pair_id);
        assert!(reloaded.unmatched.is_empty());
        if std::env::var_os("NARANHI_VERIFY_PAIR_OUT").is_none() {
            let _ = std::fs::remove_dir_all(&out_dir);
        }
    }

    #[test]
    fn two_phase_save_rolls_back_en_when_ko_rename_fails() {
        let dir = std::env::temp_dir().join(format!("naranhi_io_rollback_{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let en_path = dir.join("Doc_EN.docx");
        let ko_path = dir.join("Doc_KR.docx");
        std::fs::write(&en_path, b"original-en-bytes").unwrap();
        // Create a directory at `ko_path` so `rename(ko_tmp, ko_path)` fails.
        std::fs::create_dir_all(&ko_path).unwrap();

        let err = crate::pair::write_pair_two_phase(&en_path, b"new-en-bytes", &ko_path, b"new-ko-bytes");
        assert!(err.is_err());
        assert_eq!(std::fs::read(&en_path).unwrap(), b"original-en-bytes");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sidecar_rejects_traversal_and_parses_xml_entities() {
        let dir = std::env::temp_dir().join(format!("naranhi_io_sec_{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let en_path = dir.join("Sec_EN.docx");
        let doc = make_doc(&["1.1 Hello."]);
        let raw = wordcraft_docx::write(&doc).unwrap();
        let sidecar = crate::sidecar::BiwordSidecar {
            version: 1,
            pair_id: uuid::Uuid::new_v4(),
            self_lang: Lang::En,
            partner_relative_path: "../outside.docx".into(),
            internal_provider_only: false,
            paragraphs: Vec::new(),
            doc_glossary: Vec::new(),
        };
        let injected = crate::sidecar::inject_sidecar(&raw, &sidecar).unwrap();
        std::fs::write(&en_path, injected).unwrap();
        assert!(open_pair(&en_path, &PairSuffixes::default()).is_err());

        // Verify quick-xml entity decoding (&apos;, &quot;, &#65;).
        let xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
<bw:biword xmlns:bw=\"urn:naranhi:biword:v1\" version=\"1\">{{\"version\":1,\"pair_id\":\"{}\",\"self_lang\":\"en\",\"partner_relative_path\":\"&#65;_KR.docx\",\"internal_provider_only\":false,\"paragraphs\":[],\"doc_glossary\":[]}}</bw:biword>",
            uuid::Uuid::new_v4()
        );
        let parsed = crate::sidecar::BiwordSidecar::from_xml(&xml).unwrap();
        assert_eq!(parsed.partner_relative_path, "A_KR.docx");

        // Verify unmatched paragraph count mismatch preserves existing bookmarks on save.
        let mut en_mismatch = make_doc(&["Unmatched intro", "1.1 Keep me"]);
        let p = Paragraph::from_both("1.1 Keep me".into(), "1.1 유지".into(), 1);
        let pid = p.id;
        let mut bilingual = BilingualDoc::new();
        bilingual.paragraphs.push(p);
        let mut ko_doc = make_doc(&["1.1 유지"]);
        let ko_path = dir.join("Sec_KR.docx");
        save_pair_atomic(&mut en_mismatch, &mut ko_doc, &bilingual, &en_path, &ko_path).unwrap();
        let en_bms = extract_bookmarks(&en_mismatch);
        let ko_bms = extract_bookmarks(&ko_doc);
        assert!(en_bms.iter().all(Option::is_none));
        assert_eq!(ko_bms[0].as_deref(), bookmark_name(pid).strip_prefix("_bw_"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
