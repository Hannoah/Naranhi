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
}
