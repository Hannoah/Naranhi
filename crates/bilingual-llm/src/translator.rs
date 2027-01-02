use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use bilingual_core::validate::check_numeric_consistency;
use bilingual_core::{BilingualDoc, Glossary, Lang, ParaId, ParaWarning, PendingEdit, ProposedSentence, TranslateMode, content_hash};
use tokio::sync::Semaphore;

use crate::cache::{CacheKey, TranslationCache};
use crate::error::LlmError;
use crate::prompt::{
    ContextWindow, EDIT_SYSTEM_PROMPT, EditParaPayload, EditPayload, EditResponse, GlossaryPair, SentPayload, TRANSLATE_SYSTEM_PROMPT,
    TranslateParaPayload, TranslatePayload, TranslateResponse, parse_json_with_fallback, validate_edit_response, validate_translate_response,
};
use crate::provider::{ChatRequest, Provider};

pub const BATCH_SIZE: usize = 8;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TranslateSummary {
    pub translated: usize,
    pub cached: usize,
    pub skipped: usize,
    pub failed: usize,
    pub warnings: usize,
}

#[derive(Clone, Debug)]
struct Job {
    idx: usize,
    para_id: ParaId,
    from: Lang,
    to: Lang,
    mode: TranslateMode,
    source_hash: u64,
    prev_target_hash: u64,
    source_sids: Vec<String>,
    payload: TranslateParaPayload,
    glossary: Vec<GlossaryPair>,
    context: ContextWindow,
}

/// Orchestrates batched LLM translation and dual-language AI editing with cache and validation.
pub struct TranslationService {
    provider: Arc<dyn Provider>,
    cache: Option<Arc<Mutex<TranslationCache>>>,
    progress: Option<Arc<AtomicUsize>>,
}

impl TranslationService {
    pub fn new(provider: Arc<dyn Provider>, cache: Option<Arc<Mutex<TranslationCache>>>) -> Self {
        Self { provider, cache, progress: None }
    }

    pub fn with_progress(mut self, counter: Arc<AtomicUsize>) -> Self {
        self.progress = Some(counter);
        self
    }

    fn tick_progress(&self) {
        if let Some(counter) = &self.progress {
            counter.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn check_internal_policy(&self, doc: &BilingualDoc) -> Result<(), LlmError> {
        if doc.internal_provider_only && !self.provider.is_internal() {
            return Err(LlmError::InternalProviderOnlyViolation(self.provider.name().to_string()));
        }
        Ok(())
    }

    /// Translate every `Untranslated` and `Stale` paragraph, skipping `Manual`, `Synced`, `PendingEdit`, and TOC.
    pub async fn translate_all(&self, doc: &mut BilingualDoc, global_glossary: &Glossary) -> Result<TranslateSummary, LlmError> {
        let ids: Vec<ParaId> = doc.paragraphs.iter().map(|p| p.id).collect();
        self.translate_ids(doc, &ids, global_glossary, true).await
    }

    /// Translate the selected paragraphs (`Manual` paragraphs run in `MinimalEdit` mode).
    pub async fn translate_selection(
        &self,
        doc: &mut BilingualDoc,
        para_ids: &[ParaId],
        global_glossary: &Glossary,
    ) -> Result<TranslateSummary, LlmError> {
        self.translate_ids(doc, para_ids, global_glossary, false).await
    }

    /// Retranslate a single paragraph.
    pub async fn retranslate_paragraph(
        &self,
        doc: &mut BilingualDoc,
        para_id: ParaId,
        global_glossary: &Glossary,
    ) -> Result<TranslateSummary, LlmError> {
        self.translate_ids(doc, &[para_id], global_glossary, false).await
    }

    async fn translate_ids(
        &self,
        doc: &mut BilingualDoc,
        para_ids: &[ParaId],
        global_glossary: &Glossary,
        full_translate: bool,
    ) -> Result<TranslateSummary, LlmError> {
        self.check_internal_policy(doc)?;
        let merged = Glossary::merged(&global_glossary.entries, &doc.doc_glossary);
        let glossary_hash = merged.hash();
        let mut summary = TranslateSummary::default();
        let mut jobs = Vec::new();

        for id in para_ids {
            let Some(idx) = doc.index_of(*id) else {
                continue;
            };
            let para = &doc.paragraphs[idx];
            let Some(mode) = para.translation_mode(full_translate) else {
                summary.skipped += 1;
                continue;
            };
            let from = para.source.unwrap_or(Lang::En);
            let to = from.other();
            if para.side(from).sentences.is_empty() {
                summary.skipped += 1;
                continue;
            }
            let src_text = para.side(from).text.clone();
            let source_hash = content_hash(&src_text);
            let source_sids: Vec<String> = para.side(from).sentences.iter().map(|s| s.id.clone()).collect();
            let prev_target_hash = if mode == TranslateMode::MinimalEdit { content_hash(&para.side(to).text) } else { 0 };
            let key = CacheKey {
                source_hash,
                prev_target_hash,
                source_sent_count: source_sids.len(),
                from_lang: from.code().to_string(),
                to_lang: to.code().to_string(),
                mode: mode.as_str().to_string(),
                glossary_hash,
                model: self.provider.model().to_string(),
            };
            if let Some(cached_target) = self.cache_get(&key)
                && let Some(remapped) = remap_sids_from_cache(&cached_target, &source_sids)
            {
                apply_and_check(&mut doc.paragraphs[idx], idx + 1, from, to, &remapped, &merged);
                summary.cached += 1;
                summary.warnings += doc.paragraphs[idx].warnings.len();
                self.tick_progress();
                continue;
            }
            let relevant: Vec<GlossaryPair> = merged.matching_for_text(&src_text, from).iter().map(GlossaryPair::from).collect();
            let payload = build_para_payload(para.id, para, from, to, mode);
            let context = build_context_window(doc, idx);
            jobs.push(Job {
                idx,
                para_id: para.id,
                from,
                to,
                mode,
                source_hash,
                prev_target_hash,
                source_sids,
                payload,
                glossary: relevant,
                context,
            });
        }

        self.execute_jobs(doc, jobs, &merged, glossary_hash, &mut summary).await;
        Ok(summary)
    }

    async fn execute_jobs(&self, doc: &mut BilingualDoc, jobs: Vec<Job>, merged: &Glossary, glossary_hash: u64, summary: &mut TranslateSummary) {
        if jobs.is_empty() {
            return;
        }
        let max_conc = self.provider.caps().max_concurrency.max(1);
        let sem = Arc::new(Semaphore::new(max_conc));
        let mut handles = Vec::new();

        // Partition by (from, to, mode) so a batch never mixes Fresh/MinimalEdit or opposite directions.
        let mut grouped: BTreeMap<(&'static str, &'static str, &'static str), Vec<Job>> = BTreeMap::new();
        for job in jobs {
            grouped.entry((job.from.code(), job.to.code(), job.mode.as_str())).or_default().push(job);
        }

        for group in grouped.into_values() {
            for chunk in group.chunks(BATCH_SIZE) {
                let chunk_vec: Vec<Job> = chunk.to_vec();
                let provider = Arc::clone(&self.provider);
                let sem_clone = Arc::clone(&sem);
                handles.push(tokio::spawn(async move {
                    let _permit = sem_clone.acquire().await.ok();
                    run_batch(provider, chunk_vec).await
                }));
            }
        }

        for handle in handles {
            let Ok(batch_results) = handle.await else {
                summary.failed += 1;
                continue;
            };
            for (job, result) in batch_results {
                match result {
                    Ok(target_sents) => {
                        let key = CacheKey {
                            source_hash: job.source_hash,
                            prev_target_hash: job.prev_target_hash,
                            source_sent_count: job.source_sids.len(),
                            from_lang: job.from.code().to_string(),
                            to_lang: job.to.code().to_string(),
                            mode: job.mode.as_str().to_string(),
                            glossary_hash,
                            model: self.provider.model().to_string(),
                        };
                        if let Some(normalized) = normalize_sids_for_cache(&target_sents, &job.source_sids) {
                            self.cache_put(&key, &normalized);
                        }
                        apply_and_check(&mut doc.paragraphs[job.idx], job.idx + 1, job.from, job.to, &target_sents, merged);
                        summary.translated += 1;
                        summary.warnings += doc.paragraphs[job.idx].warnings.len();
                        self.tick_progress();
                    }
                    Err(err_msg) => {
                        tracing::warn!(para_id = %job.para_id, error = %err_msg, "translation failed");
                        doc.paragraphs[job.idx].warnings.push(ParaWarning::TranslationError(err_msg));
                        summary.failed += 1;
                        self.tick_progress();
                    }
                }
            }
        }
    }

    /// Request a coordinated bilingual AI edit and stage `PendingEdit` on target paragraphs.
    pub async fn ai_edit(
        &self,
        doc: &mut BilingualDoc,
        para_ids: &[ParaId],
        instruction: &str,
        global_glossary: &Glossary,
    ) -> Result<usize, LlmError> {
        self.check_internal_policy(doc)?;
        let merged = Glossary::merged(&global_glossary.entries, &doc.doc_glossary);
        let mut req_paras = Vec::new();
        let mut combined_en = String::new();
        let mut target_indices = Vec::new();

        for id in para_ids {
            let Some(idx) = doc.index_of(*id) else {
                continue;
            };
            let para = &doc.paragraphs[idx];
            if para.is_toc {
                continue;
            }
            combined_en.push_str(&para.en.text);
            combined_en.push(' ');
            req_paras.push(EditParaPayload {
                id: para.id.to_string(),
                en: para.en.sentences.iter().map(|s| SentPayload { sid: s.id.clone(), text: s.text.clone() }).collect(),
                ko: para.ko.sentences.iter().map(|s| SentPayload { sid: s.id.clone(), text: s.text.clone() }).collect(),
            });
            target_indices.push(idx);
        }
        if req_paras.is_empty() {
            return Ok(0);
        }

        let payload = EditPayload {
            task: "edit".to_string(),
            instruction: instruction.to_string(),
            glossary: merged.matching_for_text(&combined_en, Lang::En).iter().map(GlossaryPair::from).collect(),
            paragraphs: req_paras,
        };
        let resp = call_edit_with_retry(&self.provider, &payload).await?;
        let mut staged = 0;
        for idx in target_indices {
            let id_str = doc.paragraphs[idx].id.to_string();
            if let Some(rp) = resp.paragraphs.iter().find(|p| p.id == id_str) {
                let prev = Box::new(doc.paragraphs[idx].status.clone());
                doc.paragraphs[idx].stage_pending_edit(PendingEdit {
                    instruction: instruction.to_string(),
                    en: rp.en.clone(),
                    ko: rp.ko.clone(),
                    prev_status: prev,
                });
                staged += 1;
            }
        }
        Ok(staged)
    }

    fn cache_get(&self, key: &CacheKey) -> Option<Vec<ProposedSentence>> {
        let cache = self.cache.as_ref()?;
        let guard = cache.lock().ok()?;
        guard.get(key).ok().flatten()
    }

    fn cache_put(&self, key: &CacheKey, target: &[ProposedSentence]) {
        if let Some(cache) = self.cache.as_ref()
            && let Ok(guard) = cache.lock()
        {
            let _ = guard.put(key, target);
        }
    }
}

fn merge_batch_glossary(jobs: &[Job]) -> Vec<GlossaryPair> {
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    let mut out = Vec::new();
    for job in jobs {
        for pair in &job.glossary {
            if seen.insert((pair.en.clone(), pair.ko.clone())) {
                out.push(pair.clone());
            }
        }
    }
    out
}

fn merge_batch_context(jobs: &[Job]) -> ContextWindow {
    let before = jobs.first().map(|j| j.context.before.clone()).unwrap_or_default();
    let after = jobs.last().map(|j| j.context.after.clone()).unwrap_or_default();
    ContextWindow { before, after }
}

fn normalize_sids_for_cache(target_sents: &[ProposedSentence], source_sids: &[String]) -> Option<Vec<ProposedSentence>> {
    let mut out = Vec::with_capacity(target_sents.len());
    for sent in target_sents {
        let pos = source_sids.iter().position(|s| s == &sent.sid)?;
        out.push(ProposedSentence { sid: pos.to_string(), text: sent.text.clone(), split: sent.split });
    }
    Some(out)
}

fn remap_sids_from_cache(cached: &[ProposedSentence], source_sids: &[String]) -> Option<Vec<ProposedSentence>> {
    let mut out = Vec::with_capacity(cached.len());
    for sent in cached {
        let pos: usize = sent.sid.parse().ok()?;
        let mapped_sid = source_sids.get(pos)?.clone();
        out.push(ProposedSentence { sid: mapped_sid, text: sent.text.clone(), split: sent.split });
    }
    Some(out)
}

async fn run_batch(provider: Arc<dyn Provider>, jobs: Vec<Job>) -> Vec<(Job, Result<Vec<ProposedSentence>, String>)> {
    let first = &jobs[0];
    let payload = TranslatePayload {
        task: "translate".to_string(),
        from: first.from.code().to_string(),
        to: first.to.code().to_string(),
        mode: first.mode.as_str().to_string(),
        glossary: merge_batch_glossary(&jobs),
        context: merge_batch_context(&jobs),
        paragraphs: jobs.iter().map(|j| j.payload.clone()).collect(),
    };

    if let Ok(resp) = call_translate_with_retry(&provider, &payload).await {
        return jobs
            .into_iter()
            .map(|j| {
                let id_str = j.para_id.to_string();
                let res = resp
                    .paragraphs
                    .iter()
                    .find(|p| p.id == id_str)
                    .map(|p| p.target.clone())
                    .ok_or_else(|| format!("missing paragraph {id_str} in response"));
                (j, res)
            })
            .collect();
    }

    // Batch failed even after retry: isolate failures per paragraph so valid ones still apply.
    let mut out = Vec::with_capacity(jobs.len());
    for job in jobs {
        let single_payload = TranslatePayload {
            task: "translate".to_string(),
            from: job.from.code().to_string(),
            to: job.to.code().to_string(),
            mode: job.mode.as_str().to_string(),
            glossary: job.glossary.clone(),
            context: job.context.clone(),
            paragraphs: vec![job.payload.clone()],
        };
        let res = call_translate_with_retry(&provider, &single_payload)
            .await
            .and_then(|resp| {
                let id_str = job.para_id.to_string();
                resp.paragraphs
                    .into_iter()
                    .find(|p| p.id == id_str)
                    .map(|p| p.target)
                    .ok_or_else(|| LlmError::Validation(format!("missing paragraph {id_str}")))
            })
            .map_err(|e| e.to_string());
        out.push((job, res));
    }
    out
}

async fn call_translate_with_retry(provider: &Arc<dyn Provider>, payload: &TranslatePayload) -> Result<TranslateResponse, LlmError> {
    let user_json = serde_json::to_string(payload).map_err(|e| LlmError::Parse(e.to_string()))?;
    let mut last_err = None;
    for _attempt in 0..2 {
        let req = ChatRequest {
            system: TRANSLATE_SYSTEM_PROMPT.to_string(),
            user: user_json.clone(),
            temperature: 0.0,
            json_mode: provider.caps().json_mode,
        };
        let raw = provider.complete(req).await?.content;
        match parse_json_with_fallback::<TranslateResponse>(&raw).and_then(|resp| validate_translate_response(payload, &resp).map(|()| resp)) {
            Ok(valid) => return Ok(valid),
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err.unwrap_or_else(|| LlmError::Validation("translation retry exhausted".to_string())))
}

async fn call_edit_with_retry(provider: &Arc<dyn Provider>, payload: &EditPayload) -> Result<EditResponse, LlmError> {
    let user_json = serde_json::to_string(payload).map_err(|e| LlmError::Parse(e.to_string()))?;
    let mut last_err = None;
    for _attempt in 0..2 {
        let req =
            ChatRequest { system: EDIT_SYSTEM_PROMPT.to_string(), user: user_json.clone(), temperature: 0.0, json_mode: provider.caps().json_mode };
        let raw = provider.complete(req).await?.content;
        match parse_json_with_fallback::<EditResponse>(&raw).and_then(|resp| validate_edit_response(payload, &resp).map(|()| resp)) {
            Ok(valid) => return Ok(valid),
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err.unwrap_or_else(|| LlmError::Validation("edit retry exhausted".to_string())))
}

fn build_para_payload(id: ParaId, para: &bilingual_core::Paragraph, from: Lang, to: Lang, mode: TranslateMode) -> TranslateParaPayload {
    let source = para.side(from).sentences.iter().map(|s| SentPayload { sid: s.id.clone(), text: s.text.clone() }).collect();
    let previous_target = if mode == TranslateMode::MinimalEdit {
        para.side(to).sentences.iter().map(|s| SentPayload { sid: s.id.clone(), text: s.text.clone() }).collect()
    } else {
        Vec::new()
    };
    TranslateParaPayload { id: id.to_string(), source, previous_target }
}

fn build_context_window(doc: &BilingualDoc, idx: usize) -> ContextWindow {
    let mut before = Vec::new();
    let start = idx.saturating_sub(2);
    for p in &doc.paragraphs[start..idx] {
        before.push(format!("{} | {}", p.en.text, p.ko.text));
    }
    let mut after = Vec::new();
    if let Some(next_p) = doc.paragraphs.get(idx + 1) {
        after.push(next_p.en.text.clone());
    }
    ContextWindow { before, after }
}

fn apply_and_check(
    para: &mut bilingual_core::Paragraph,
    para_num: usize,
    from: Lang,
    to: Lang,
    target_sents: &[ProposedSentence],
    glossary: &Glossary,
) {
    para.warnings.clear();
    para.apply_translation(to, target_sents, para_num);
    let mut warnings = Vec::new();
    let src_text = &para.side(from).text;
    let tgt_text = &para.side(to).text;
    if let Some(num_warn) = check_numeric_consistency(src_text, tgt_text) {
        warnings.push(num_warn);
    }
    warnings.extend(glossary.check_compliance(src_text, tgt_text, from));
    para.warnings = warnings;
}
