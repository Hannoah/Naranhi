//! LLM translation and AI editing layer for Naranhi.

pub mod cache;
pub mod config;
pub mod error;
pub mod prompt;
pub mod provider;
pub mod translator;

pub use cache::{CacheKey, GlossaryStore, TranslationCache};
pub use config::{AppConfig, ProviderConfig, RoutingConfig, resolve_api_key, store_api_key};
pub use error::LlmError;
pub use prompt::{
    ContextWindow, EDIT_SYSTEM_PROMPT, EditPayload, EditResponse, GlossaryPair, SentPayload, TRANSLATE_SYSTEM_PROMPT, TranslatePayload,
    TranslateResponse, parse_json_with_fallback, validate_edit_response, validate_translate_response,
};
pub use provider::{AnthropicProvider, Caps, ChatMessage, ChatRequest, ChatResponse, CliProvider, MockProvider, OpenAiCompatibleProvider, Provider};
pub use translator::{BATCH_SIZE, TranslateSummary, TranslationService};

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use bilingual_core::{BilingualDoc, Glossary, GlossaryEntry, Lang, ParaStatus, ParaWarning, Paragraph, Scope};
    use serde_json::json;

    use crate::cache::{GlossaryStore, TranslationCache};
    use crate::config::{AppConfig, resolve_api_key};
    use crate::error::LlmError;
    use crate::prompt::TranslatePayload;
    use crate::provider::{Caps, ChatRequest, ChatResponse, MockProvider, Provider};
    use crate::translator::TranslationService;

    struct EchoTranslator {
        calls: AtomicUsize,
    }

    #[async_trait]
    impl Provider for EchoTranslator {
        async fn complete(&self, req: ChatRequest) -> Result<ChatResponse, LlmError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let payload: TranslatePayload = serde_json::from_str(&req.user).unwrap();
            let paras: Vec<_> = payload
                .paragraphs
                .iter()
                .map(|p| {
                    let target: Vec<_> = p
                        .source
                        .iter()
                        .map(|s| json!({ "sid": s.sid, "text": format!("고객은 30일 이내에 미화 지급하여야 한다 ({}).", s.sid) }))
                        .collect();
                    json!({ "id": p.id, "target": target })
                })
                .collect();
            Ok(ChatResponse { content: json!({ "paragraphs": paras }).to_string(), model: "mock-mini".into() })
        }
        fn caps(&self) -> Caps {
            Caps::default()
        }
        fn name(&self) -> &str {
            "mock-internal"
        }
        fn model(&self) -> &str {
            "mock-mini"
        }
        fn is_internal(&self) -> bool {
            true
        }
    }

    #[tokio::test]
    async fn full_translate_20_paragraphs_skips_manual_and_hits_cache() {
        let mut doc = BilingualDoc::new();
        for i in 1..=20 {
            let text = format!("Section {i}. The Client shall pay USD {i}00 within 30 days.");
            let mut p = Paragraph::from_source(Lang::En, text, i);
            if i == 5 {
                p.edit_as_translation(Lang::Ko, "사용자가 직접 수정한 보호 문단이다.".into(), i);
            }
            doc.paragraphs.push(p);
        }
        let manual_id = doc.paragraphs[4].id;
        let glossary = Glossary::new(vec![GlossaryEntry::new("shall", "하여야 한다", Scope::Global)]);
        let cache = Arc::new(Mutex::new(TranslationCache::open_in_memory().unwrap()));
        let mock = Arc::new(EchoTranslator { calls: AtomicUsize::new(0) });

        let svc = TranslationService::new(mock.clone(), Some(cache.clone()));
        let summary = svc.translate_all(&mut doc, &glossary).await.unwrap();
        assert_eq!(summary.translated, 19);
        assert_eq!(summary.skipped, 1);
        assert_eq!(summary.failed, 0);
        assert_eq!(doc.get(manual_id).unwrap().status, ParaStatus::Manual);
        assert_eq!(doc.get(manual_id).unwrap().ko.text, "사용자가 직접 수정한 보호 문단이다.");
        // 19 translatable paragraphs -> 3 parallel batches (8, 8, 3).
        assert_eq!(mock.calls.load(Ordering::SeqCst), 3);

        // Reset one paragraph to Untranslated and confirm SQLite cache serves it with 0 LLM calls.
        doc.paragraphs[0].status = ParaStatus::Untranslated;
        let cached_summary = svc.translate_all(&mut doc, &glossary).await.unwrap();
        assert_eq!(cached_summary.cached, 1);
        assert_eq!(mock.calls.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn retry_recovers_from_wrapped_malformed_json_and_attaches_warnings() {
        let mut doc = BilingualDoc::new();
        let p = Paragraph::from_source(Lang::En, "The Client shall pay $500.".into(), 1);
        let id = p.id;
        doc.paragraphs.push(p);

        let glossary = Glossary::new(vec![GlossaryEntry::new("shall", "하여야 한다", Scope::Global)]);
        let mock = Arc::new(MockProvider::new("mock-internal", "mock-mini", true));
        // First response: invalid JSON missing closing structure.
        mock.push_json("sorry cannot comply");
        // Second response: prose around valid JSON, wrong number (400 instead of 500) and missing glossary term.
        mock.push_json(
            format!(
                "Here is the JSON:\n{{\"paragraphs\":[{{\"id\":\"{id}\",\"target\":[{{\"sid\":\"1.1\",\"text\":\"고객은 400달러를 지급한다.\"}}]}}]}}\nDone."
            ),
        );

        let svc = TranslationService::new(mock.clone(), None);
        let summary = svc.translate_all(&mut doc, &glossary).await.unwrap();
        assert_eq!(summary.translated, 1);
        assert_eq!(mock.call_count(), 2);
        let warnings = &doc.paragraphs[0].warnings;
        assert!(warnings.iter().any(|w| matches!(w, ParaWarning::NumberMismatch { .. })));
        assert!(warnings.iter().any(|w| matches!(w, ParaWarning::MissingGlossaryTerm { .. })));
    }

    #[tokio::test]
    async fn internal_provider_only_blocks_external_provider() {
        let mut doc = BilingualDoc::new();
        doc.internal_provider_only = true;
        doc.paragraphs.push(Paragraph::from_source(Lang::En, "Confidential clause.".into(), 1));

        let external = Arc::new(MockProvider::new("external-openai", "gpt-x", false));
        let svc = TranslationService::new(external.clone(), None);
        let err = svc.translate_all(&mut doc, &Glossary::default()).await.unwrap_err();
        assert!(matches!(err, LlmError::InternalProviderOnlyViolation(_)));
        assert_eq!(external.call_count(), 0);
    }

    #[tokio::test]
    async fn ai_edit_stages_pending_edit_on_both_sides() {
        let mut doc = BilingualDoc::new();
        let p = Paragraph::from_both("Payment is due in 30 days.".into(), "지급 기한은 30일이다.".into(), 1);
        let id = p.id;
        doc.paragraphs.push(p);

        let mock = Arc::new(MockProvider::new("foundry", "mini", true));
        mock.push_json(
            json!({
                "paragraphs": [{
                    "id": id.to_string(),
                    "en": [{ "sid": "1.1", "text": "Payment is due in 45 days." }],
                    "ko": [{ "sid": "1.1", "text": "지급 기한은 45일이다." }]
                }]
            })
            .to_string(),
        );
        let svc = TranslationService::new(mock, None);
        let staged = svc.ai_edit(&mut doc, &[id], "Change to 45 days", &Glossary::default()).await.unwrap();
        assert_eq!(staged, 1);
        assert_eq!(doc.paragraphs[0].status, ParaStatus::PendingEdit);
        assert!(doc.paragraphs[0].approve_pending_edit(1));
        assert_eq!(doc.paragraphs[0].en.text, "Payment is due in 45 days.");
        assert_eq!(doc.paragraphs[0].ko.text, "지급 기한은 45일이다.");
    }

    #[test]
    fn config_rejects_plaintext_key_and_glossary_store_roundtrips() {
        let cfg = AppConfig::load_from_str(
            r#"
[provider.foundry]
kind = "openai_compatible"
base_url = "https://example.openai.azure.com/openai/v1"
model = "gpt-mini"
api_key_ref = "keychain:naranhi-foundry"
internal = true

[routing]
full = "foundry"
selection = "foundry"
"#,
        )
        .unwrap();
        assert!(cfg.provider["foundry"].internal);
        assert!(resolve_api_key("sk-plaintext-not-allowed").is_err());

        let store = GlossaryStore::open_in_memory().unwrap();
        let entry = GlossaryEntry::new("indemnify", "면책하다", Scope::Global);
        store.upsert(&entry).unwrap();
        assert_eq!(store.list().unwrap().len(), 1);
        assert!(!store.is_ignored("shall", "해야 한다").unwrap());
        store.mark_ignored("shall", "해야 한다").unwrap();
        assert!(store.is_ignored("shall", "해야 한다").unwrap());
    }

    #[test]
    fn cli_provider_configs_build_cleanly() {
        let cfg = AppConfig::load_from_str(
            r#"
[provider.claude_cli]
kind = "claude_cli"
model = "sonnet"

[provider.copilot_cli]
kind = "copilot_cli"

[provider.codex_cli]
kind = "codex_cli"

[provider.custom_cli]
kind = "cli"
command = "my-llm"
args = ["--json"]

[routing]
full = "claude_cli"
selection = "claude_cli"
"#,
        )
        .unwrap();
        assert_eq!(cfg.provider_names(), vec!["claude_cli", "codex_cli", "copilot_cli", "custom_cli"]);
        assert_eq!(cfg.build_provider("claude_cli").unwrap().model(), "sonnet");
        assert_eq!(cfg.build_provider("copilot_cli").unwrap().model(), "copilot-cli");
        assert_eq!(cfg.build_provider("codex_cli").unwrap().model(), "codex-cli");
        assert_eq!(cfg.build_provider("custom_cli").unwrap().name(), "custom_cli");
    }

    #[tokio::test]
    async fn batch_groups_by_mode_merges_glossary_and_remaps_cached_sids() {
        let mut doc = BilingualDoc::new();
        let p1 = Paragraph::from_source(Lang::En, "Alpha clause.".into(), 1);
        let mut p2 = Paragraph::from_both("Beta clause.".into(), "기존 번역이다.".into(), 2);
        p2.on_user_edit(Lang::Ko, "수동 수정 번역이다.".into(), 2);
        p2.edit_as_source(Lang::En, "Beta clause updated with Force Majeure.".into(), 2);
        // Identical text to p1 at a different paragraph index (3) -> must share cache AND keep valid links.
        let p3 = Paragraph::from_source(Lang::En, "Alpha clause.".into(), 3);
        let p4 = Paragraph::from_source(Lang::En, "Gamma clause with Force Majeure.".into(), 4);
        let (p1_id, p2_id, p3_id, p4_id) = (p1.id, p2.id, p3.id, p4.id);
        doc.paragraphs = vec![p1, p2, p3, p4];

        let glossary = Glossary::new(vec![GlossaryEntry::new("Force Majeure", "불가항력", Scope::Global)]);
        let cache = Arc::new(Mutex::new(TranslationCache::open_in_memory().unwrap()));
        let mock = Arc::new(EchoTranslator { calls: AtomicUsize::new(0) });
        let svc = TranslationService::new(mock.clone(), Some(cache.clone()));
        let summary = svc.translate_all(&mut doc, &glossary).await.unwrap();
        assert_eq!(summary.translated, 4);
        assert_eq!(summary.failed, 0);
        // Fresh batch (p1, p4) and MinimalEdit batch (p2) must be split into separate calls.
        assert!(mock.calls.load(Ordering::SeqCst) >= 2);
        assert!(!doc.get(p1_id).unwrap().links.is_empty());
        assert!(!doc.get(p2_id).unwrap().links.is_empty());
        assert!(!doc.get(p4_id).unwrap().links.is_empty());

        // Reset p3 to Untranslated and verify cache hit remaps sid to 3.1 so links are populated.
        doc.get_mut(p3_id).unwrap().status = ParaStatus::Untranslated;
        doc.get_mut(p3_id).unwrap().links.clear();
        let before_calls = mock.calls.load(Ordering::SeqCst);
        let cached = svc.translate_selection(&mut doc, &[p3_id], &glossary).await.unwrap();
        assert_eq!(cached.cached, 1);
        assert_eq!(mock.calls.load(Ordering::SeqCst), before_calls);
        assert_eq!(doc.get(p3_id).unwrap().links.len(), 1);
        assert_eq!(doc.get(p3_id).unwrap().links[0].en, vec!["3.1"]);
        assert_eq!(doc.get(p3_id).unwrap().links[0].ko, vec!["3.1"]);

        // Batch glossary merge check: first paragraph has no glossary term, second does.
        let recorder = Arc::new(MockProvider::new("mock", "m1", true));
        let mut gdoc = BilingualDoc::new();
        let gp1 = Paragraph::from_source(Lang::En, "Plain intro.".into(), 1);
        let gp2 = Paragraph::from_source(Lang::En, "Force Majeure applies.".into(), 2);
        let (gid1, gid2) = (gp1.id, gp2.id);
        gdoc.paragraphs = vec![gp1, gp2];
        recorder.push_json(
            json!({
                "paragraphs": [
                    { "id": gid1.to_string(), "target": [{ "sid": "1.1", "text": "서문." }] },
                    { "id": gid2.to_string(), "target": [{ "sid": "2.1", "text": "불가항력이 적용된다." }] }
                ]
            })
            .to_string(),
        );
        let gsvc = TranslationService::new(recorder.clone(), None);
        gsvc.translate_all(&mut gdoc, &glossary).await.unwrap();
        let sent_req: TranslatePayload = serde_json::from_str(&recorder.recorded_requests()[0].user).unwrap();
        assert_eq!(sent_req.glossary.len(), 1);
        assert_eq!(sent_req.glossary[0].en, "Force Majeure");
    }
}
