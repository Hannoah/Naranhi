use std::collections::BTreeSet;

use bilingual_core::{GlossaryEntry, ProposedSentence};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::error::LlmError;

pub const TRANSLATE_SYSTEM_PROMPT: &str = r#"You are a legal contract translator. Follow every rule strictly:
1. Keep the sentence count matched to the source whenever possible. Only emit multiple entries with the same `sid` and `"split": true` when a single source sentence genuinely requires two target sentences.
2. Always use the exact target term specified in `glossary` whenever a glossary term appears.
3. Never alter clause numbers, capitalization of defined terms, numbers, currencies, amounts, or dates.
4. In `minimal_edit` mode, modify only the parts of `previous_target` required by the change in `source`.
5. Use `context` only for consistency; do not translate `context`.
6. Output valid JSON only, with no prose, markdown fences, or explanations."#;

pub const EDIT_SYSTEM_PROMPT: &str = r#"You are a bilingual legal contract editor. Apply the user's `instruction` to the provided paragraphs and return BOTH updated `en` and `ko` sentence arrays with the exact same paragraph `id` and `sid` values.
Rules:
1. Preserve clause numbers, defined term capitalization, numbers, amounts, and dates unless the instruction explicitly asks to change them.
2. Always respect `glossary` entries.
3. If the instruction targets only one language, make only minimal corresponding edits to the other language so both stay consistent.
4. Output valid JSON only, with no prose, markdown fences, or explanations."#;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlossaryPair {
    pub en: String,
    pub ko: String,
}

impl From<&GlossaryEntry> for GlossaryPair {
    fn from(value: &GlossaryEntry) -> Self {
        Self { en: value.en.clone(), ko: value.ko.clone() }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextWindow {
    pub before: Vec<String>,
    pub after: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SentPayload {
    pub sid: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslateParaPayload {
    pub id: String,
    pub source: Vec<SentPayload>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub previous_target: Vec<SentPayload>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslatePayload {
    pub task: String,
    pub from: String,
    pub to: String,
    pub mode: String,
    pub glossary: Vec<GlossaryPair>,
    pub context: ContextWindow,
    pub paragraphs: Vec<TranslateParaPayload>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslateParaResponse {
    pub id: String,
    pub target: Vec<ProposedSentence>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslateResponse {
    pub paragraphs: Vec<TranslateParaResponse>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditParaPayload {
    pub id: String,
    pub en: Vec<SentPayload>,
    pub ko: Vec<SentPayload>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditPayload {
    pub task: String,
    pub instruction: String,
    pub glossary: Vec<GlossaryPair>,
    pub paragraphs: Vec<EditParaPayload>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditParaResponse {
    pub id: String,
    pub en: Vec<ProposedSentence>,
    pub ko: Vec<ProposedSentence>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditResponse {
    pub paragraphs: Vec<EditParaResponse>,
}

/// Parse JSON directly; on failure, slice from the first `{` to the last `}` and retry once.
pub fn parse_json_with_fallback<T: DeserializeOwned>(raw: &str) -> Result<T, LlmError> {
    if let Ok(parsed) = serde_json::from_str::<T>(raw) {
        return Ok(parsed);
    }
    let start = raw.find('{').ok_or_else(|| LlmError::Parse("no '{' found in response".to_string()))?;
    let end = raw.rfind('}').ok_or_else(|| LlmError::Parse("no '}' found in response".to_string()))?;
    if end < start {
        return Err(LlmError::Parse("malformed JSON braces".to_string()));
    }
    serde_json::from_str::<T>(&raw[start..=end]).map_err(|e| LlmError::Parse(format!("fallback JSON parse failed: {e}")))
}

/// Verify exact paragraph IDs and every requested `sid` are present in a translation response.
pub fn validate_translate_response(req: &TranslatePayload, resp: &TranslateResponse) -> Result<(), LlmError> {
    let expected_ids: BTreeSet<&str> = req.paragraphs.iter().map(|p| p.id.as_str()).collect();
    let actual_ids: BTreeSet<&str> = resp.paragraphs.iter().map(|p| p.id.as_str()).collect();
    if expected_ids != actual_ids {
        return Err(LlmError::Validation(format!("paragraph ID mismatch: expected {expected_ids:?}, got {actual_ids:?}")));
    }
    for req_p in &req.paragraphs {
        let Some(resp_p) = resp.paragraphs.iter().find(|p| p.id == req_p.id) else {
            return Err(LlmError::Validation(format!("missing paragraph {}", req_p.id)));
        };
        validate_sids(&req_p.id, "target", &req_p.source, &resp_p.target)?;
    }
    Ok(())
}

/// Verify exact paragraph IDs and every requested `sid` on both EN and KO sides.
pub fn validate_edit_response(req: &EditPayload, resp: &EditResponse) -> Result<(), LlmError> {
    let expected_ids: BTreeSet<&str> = req.paragraphs.iter().map(|p| p.id.as_str()).collect();
    let actual_ids: BTreeSet<&str> = resp.paragraphs.iter().map(|p| p.id.as_str()).collect();
    if expected_ids != actual_ids {
        return Err(LlmError::Validation(format!("edit paragraph ID mismatch: expected {expected_ids:?}, got {actual_ids:?}")));
    }
    for req_p in &req.paragraphs {
        let Some(resp_p) = resp.paragraphs.iter().find(|p| p.id == req_p.id) else {
            return Err(LlmError::Validation(format!("missing paragraph {}", req_p.id)));
        };
        validate_sids(&req_p.id, "en", &req_p.en, &resp_p.en)?;
        validate_sids(&req_p.id, "ko", &req_p.ko, &resp_p.ko)?;
    }
    Ok(())
}

fn validate_sids(para_id: &str, label: &str, expected: &[SentPayload], actual: &[ProposedSentence]) -> Result<(), LlmError> {
    let expected_sids: BTreeSet<&str> = expected.iter().map(|s| s.sid.as_str()).collect();
    let actual_sids: BTreeSet<&str> = actual.iter().map(|s| s.sid.as_str()).collect();
    if expected_sids != actual_sids {
        return Err(LlmError::Validation(format!("sid mismatch for paragraph {para_id} ({label}): expected {expected_sids:?}, got {actual_sids:?}")));
    }
    Ok(())
}
