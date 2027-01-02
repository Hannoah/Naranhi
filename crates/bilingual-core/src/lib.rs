//! Core data model and domain logic for the Naranhi bilingual contract editor.

pub mod diff;
pub mod doc;
pub mod error;
pub mod glossary;
pub mod model;
pub mod splitter;
pub mod state;
pub mod validate;

pub use diff::{DiffSegment, diff_sentences};
pub use doc::{BilingualDoc, ScrollSyncTarget, SelectionSyncResult, StatusCounts};
pub use error::CoreError;
pub use glossary::{EditHistoryTracker, Glossary, GlossaryEntry, GlossarySuggestion, Scope};
pub use model::{
    Lang, LangPair, ParaId, ParaStatus, ParaWarning, Paragraph, PendingEdit, ProposedSentence, SentId, SentLink, Sentence, Side, content_hash,
};
pub use splitter::{assign_split_ids, extract_prefix, split_sentences};
pub use state::TranslateMode;

#[cfg(test)]
mod tests {
    use crate::diff::{DiffSegment, diff_sentences};
    use crate::doc::BilingualDoc;
    use crate::glossary::{EditHistoryTracker, Glossary, GlossaryEntry, Scope};
    use crate::model::{Lang, ParaStatus, ParaWarning, Paragraph, PendingEdit, ProposedSentence, SentLink, content_hash};
    use crate::splitter::{assign_split_ids, split_sentences};
    use crate::state::TranslateMode;
    use crate::validate::check_numeric_consistency;

    #[test]
    fn state_rule_1_source_edit_marks_stale_and_clears_reviewed() {
        let mut p = Paragraph::from_both("The Client shall pay within 30 days.".into(), "고객은 30일 이내에 지급하여야 한다.".into(), 1);
        assert_eq!(p.status, ParaStatus::Synced);
        assert!(p.mark_reviewed());
        assert!(p.reviewed);

        p.edit_as_source(Lang::En, "The Client shall pay within 45 days.".into(), 1);
        assert_eq!(p.status, ParaStatus::Stale(Lang::En));
        assert!(!p.reviewed);
        assert_eq!(p.translation_mode(true), Some(TranslateMode::Fresh));
    }

    #[test]
    fn state_rule_2_manual_translation_edit_skipped_by_full_translate() {
        let mut p = Paragraph::from_both("The Client shall pay.".into(), "고객은 지급하여야 한다.".into(), 1);
        p.on_user_edit(Lang::Ko, "고객은 대금을 지급하여야 한다.".into(), 1);
        assert_eq!(p.status, ParaStatus::Manual);
        assert!(p.was_manual);
        assert_eq!(p.translation_mode(true), None);
        assert_eq!(p.translation_mode(false), Some(TranslateMode::MinimalEdit));
    }

    #[test]
    fn state_rule_3_source_edit_on_manual_keeps_minimal_edit_mode() {
        let mut p = Paragraph::from_both("The Client shall pay within 30 days.".into(), "고객은 30일 내로 지급한다.".into(), 1);
        p.on_user_edit(Lang::Ko, "발주사는 30일 이내에 지급하여야 한다.".into(), 1);
        assert_eq!(p.status, ParaStatus::Manual);

        p.edit_as_source(Lang::En, "The Client shall pay within 45 days.".into(), 1);
        assert_eq!(p.status, ParaStatus::Stale(Lang::En));
        assert_eq!(p.translation_mode(true), Some(TranslateMode::MinimalEdit));
        assert_eq!(p.translation_mode(false), Some(TranslateMode::MinimalEdit));
    }

    #[test]
    fn state_rule_4_apply_translation_syncs_hashes_and_splits_1_to_2() {
        let mut p = Paragraph::from_source(Lang::En, "3.1 Alpha Technologies Inc. shall deliver the report and notify the Client.".into(), 3);
        let first_sid = p.en.sentences[0].id.clone();
        assert_eq!(p.en.prefix, "3.1 ");
        assert_eq!(first_sid, "3.1");

        let proposed = vec![
            ProposedSentence { sid: "3.1".into(), text: "알파 테크놀로지스는 보고서를 인도하여야 한다.".into(), split: true },
            ProposedSentence { sid: "3.1".into(), text: "또한 고객에게 통지하여야 한다.".into(), split: true },
        ];
        p.apply_translation(Lang::Ko, &proposed, 3);
        assert_eq!(p.status, ParaStatus::Synced);
        assert_eq!(p.hash_en, content_hash(&p.en.text));
        assert_eq!(p.hash_ko, content_hash(&p.ko.text));
        assert_eq!(p.ko.sentences.len(), 2);
        assert_eq!(p.ko.sentences[0].id, "3.1a");
        assert_eq!(p.ko.sentences[1].id, "3.1b");
        assert_eq!(p.links[0].ko, vec!["3.1a", "3.1b"]);
        assert!(p.mark_reviewed());
    }

    #[test]
    fn pending_edit_stage_approve_and_reject() {
        let mut p = Paragraph::from_both("Payment is due in 30 days.".into(), "지급 기한은 30일이다.".into(), 1);
        let edit = PendingEdit {
            instruction: "Change to 45 days".into(),
            en: vec![ProposedSentence { sid: "1.1".into(), text: "Payment is due in 45 days.".into(), split: false }],
            ko: vec![ProposedSentence { sid: "1.1".into(), text: "지급 기한은 45일이다.".into(), split: false }],
            prev_status: Box::new(ParaStatus::Synced),
        };
        p.stage_pending_edit(edit.clone());
        assert_eq!(p.status, ParaStatus::PendingEdit);
        assert!(p.reject_pending_edit());
        assert_eq!(p.status, ParaStatus::Synced);

        p.stage_pending_edit(edit);
        assert!(p.approve_pending_edit(1));
        assert_eq!(p.status, ParaStatus::Synced);
        assert_eq!(p.en.text, "Payment is due in 45 days.");
        assert_eq!(p.ko.text, "지급 기한은 45일이다.");
    }

    #[test]
    fn splitter_handles_contract_abbreviations_and_korean_clauses() {
        let en = split_sentences("2.1 Alpha Inc. and Beta Ltd. signed Agreement No. 42. Notice is given under Art. 5.", Lang::En, 2);
        assert_eq!(en.prefix, "2.1 ");
        assert_eq!(en.sentences.len(), 2);
        assert!(en.sentences[0].text.contains("Alpha Inc."));
        assert!(en.sentences[0].text.contains("No. 42."));
        assert!(en.sentences[1].text.contains("Art. 5."));

        let ko = split_sentences("제1조 (목적) 본 계약은 양 당사자의 권리를 정한다. 단서 조항은 별첨에 따른다.", Lang::Ko, 1);
        assert_eq!(ko.prefix, "제1조 (목적) ");
        assert_eq!(ko.sentences.len(), 2);

        let circled = split_sentences("① 수급사는 업무를 수행한다.", Lang::Ko, 4);
        assert_eq!(circled.prefix, "① ");
        assert_eq!(circled.sentences.len(), 1);
        assert_eq!(assign_split_ids("3.1", 3), vec!["3.1a", "3.1b", "3.1c"]);
    }

    #[test]
    fn selection_and_scroll_sync_support_1_to_2_and_2_to_1_and_word_fallback() {
        let mut doc = BilingualDoc::new();
        let mut p = Paragraph::from_both("First sentence. Second sentence.".into(), "하나로 합친 문장이다.".into(), 1);
        p.links = vec![SentLink { en: vec!["1.1".into(), "1.2".into()], ko: vec!["1.1".into()] }];
        let id = p.id;
        doc.paragraphs.push(p);

        // Selecting a word inside first EN sentence -> whole sentence fallback to 1.1 KO
        let word_sync = doc.selection_sync(id, Lang::En, 0..5).unwrap();
        assert_eq!(word_sync.target_sids, vec!["1.1"]);
        assert!(word_sync.whole_sentence_fallback);

        // Selecting the merged KO sentence -> maps back to both EN sentences (2:1)
        let ko_len = doc.get(id).unwrap().ko.text.len();
        let merged_sync = doc.selection_sync(id, Lang::Ko, 0..ko_len).unwrap();
        assert_eq!(merged_sync.target_sids, vec!["1.1", "1.2"]);
        assert!(!merged_sync.whole_sentence_fallback);

        let scroll = doc.scroll_sync(id, 1.8).unwrap();
        assert_eq!(scroll.ratio, 1.0);
    }

    #[test]
    fn glossary_matching_csv_compliance_and_3x_suggestion() {
        let mut g = Glossary::new(vec![
            GlossaryEntry::new("shall", "하여야 한다", Scope::Global).with_note("의무"),
            GlossaryEntry::new("Confidential Information", "비밀정보", Scope::Document).case_sensitive(true),
        ]);
        let matched = g.matching_for_text("The Party shall protect Confidential Information.", Lang::En);
        assert_eq!(matched.len(), 2);
        let lower_only = g.matching_for_text("confidential information", Lang::En);
        assert!(lower_only.is_empty());

        let warnings = g.check_compliance("The Party shall protect Confidential Information.", "당사자는 기밀을 보호한다.", Lang::En);
        assert_eq!(warnings.len(), 2);

        let csv = g.to_csv();
        let reparsed = Glossary::from_csv(&csv, Scope::Global).unwrap();
        assert_eq!(reparsed.entries.len(), 2);
        assert_eq!(reparsed.entries[0].note.as_deref(), Some("의무"));

        let multiline = Glossary::new(vec![GlossaryEntry::new("Force Majeure", "불가항력", Scope::Global).with_note("Line 1\n\"Line 2\", note")]);
        let multiline_reparsed = Glossary::from_csv(&multiline.to_csv(), Scope::Global).unwrap();
        assert_eq!(multiline_reparsed.entries.len(), 1);
        assert_eq!(multiline_reparsed.entries[0].note.as_deref(), Some("Line 1\n\"Line 2\", note"));
        g.entries.clear();

        let mut tracker = EditHistoryTracker::new();
        assert!(tracker.record_edit("shall", "할 수 있다", "하여야 한다").is_none());
        assert!(tracker.record_edit("shall", "한다", "하여야 한다").is_none());
        let sug = tracker.record_edit("shall", "해야 한다", "하여야 한다").unwrap();
        assert_eq!(sug.count, 3);
        tracker.ignore("shall", "하여야 한다");
        assert!(tracker.record_edit("shall", "한다", "하여야 한다").is_none());
    }

    #[test]
    fn numeric_validation_and_diff_segments() {
        assert!(check_numeric_consistency("Pay USD 1,200.00 within 30 days (10%).", "30일 이내에 미화 1200달러(10%)를 지급한다.").is_none());
        let mismatch = check_numeric_consistency("Pay within 30 days.", "45일 이내에 지급한다.");
        assert!(matches!(mismatch, Some(ParaWarning::NumberMismatch { .. })));

        let diff = diff_sentences("within 30 days", "within 45 days");
        assert!(diff.iter().any(|s| matches!(s, DiffSegment::Delete(t) if t.contains("30"))));
        assert!(diff.iter().any(|s| matches!(s, DiffSegment::Insert(t) if t.contains("45"))));
    }
}
