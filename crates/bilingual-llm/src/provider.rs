use std::collections::VecDeque;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::LlmError;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Caps {
    pub json_mode: bool,
    pub max_context_tokens: usize,
    pub max_concurrency: usize,
}

impl Default for Caps {
    fn default() -> Self {
        Self { json_mode: true, max_context_tokens: 16_000, max_concurrency: 4 }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChatRequest {
    pub system: String,
    pub user: String,
    pub temperature: f32,
    pub json_mode: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatResponse {
    pub content: String,
    pub model: String,
}

#[async_trait]
pub trait Provider: Send + Sync {
    async fn complete(&self, req: ChatRequest) -> Result<ChatResponse, LlmError>;
    fn caps(&self) -> Caps;
    fn name(&self) -> &str;
    fn model(&self) -> &str;
    fn is_internal(&self) -> bool;
}

fn build_http_client(timeout_secs: u64, ca_cert_path: Option<&str>) -> Result<reqwest::Client, LlmError> {
    let mut builder = reqwest::Client::builder().timeout(Duration::from_secs(timeout_secs.max(1)));
    if let Some(path) = ca_cert_path.map(str::trim).filter(|s| !s.is_empty()) {
        let pem = std::fs::read(Path::new(path)).map_err(|e| LlmError::Config(format!("failed to read ca_cert '{path}': {e}")))?;
        let cert = reqwest::Certificate::from_pem(&pem).map_err(|e| LlmError::Config(format!("invalid PEM ca_cert '{path}': {e}")))?;
        builder = builder.add_root_certificate(cert);
    }
    builder.build().map_err(|e| LlmError::Http(e.to_string()))
}

/// OpenAI-compatible Chat Completions provider (Azure AI Foundry, OpenAI, vLLM, Ollama, LiteLLM).
pub struct OpenAiCompatibleProvider {
    name: String,
    endpoint: String,
    model: String,
    api_key: String,
    ca_cert_path: Option<String>,
    internal: bool,
    timeout_secs: u64,
    caps: Caps,
    client: reqwest::Client,
}

impl OpenAiCompatibleProvider {
    pub fn new(
        name: impl Into<String>,
        base_url: &str,
        model: impl Into<String>,
        api_key: impl Into<String>,
        ca_cert_path: Option<&str>,
        caps: Caps,
    ) -> Result<Self, LlmError> {
        let base = base_url.trim_end_matches('/');
        let endpoint = if base.ends_with("/chat/completions") { base.to_string() } else { format!("{base}/chat/completions") };
        let timeout_secs = 60;
        let ca_owned = ca_cert_path.map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
        let client = build_http_client(timeout_secs, ca_owned.as_deref())?;
        Ok(Self {
            name: name.into(),
            endpoint,
            model: model.into(),
            api_key: api_key.into(),
            ca_cert_path: ca_owned,
            internal: false,
            timeout_secs,
            caps,
            client,
        })
    }

    pub fn with_internal(mut self, internal: bool) -> Self {
        self.internal = internal;
        self
    }

    pub fn with_timeout(mut self, timeout_secs: u64) -> Result<Self, LlmError> {
        self.timeout_secs = timeout_secs.max(1);
        self.client = build_http_client(self.timeout_secs, self.ca_cert_path.as_deref())?;
        Ok(self)
    }
}

#[async_trait]
impl Provider for OpenAiCompatibleProvider {
    async fn complete(&self, req: ChatRequest) -> Result<ChatResponse, LlmError> {
        let mut body = json!({
            "model": self.model,
            "temperature": req.temperature,
            "messages": [
                { "role": "system", "content": req.system },
                { "role": "user", "content": req.user }
            ]
        });
        if req.json_mode && self.caps.json_mode {
            body["response_format"] = json!({ "type": "json_object" });
        }

        let mut request = self.client.post(&self.endpoint).json(&body);
        if !self.api_key.is_empty() {
            request = request.bearer_auth(&self.api_key);
        }

        let resp =
            request.send().await.map_err(|e| if e.is_timeout() { LlmError::Timeout(self.timeout_secs) } else { LlmError::Http(e.to_string()) })?;
        let status = resp.status();
        if status.as_u16() == 401 || status.as_u16() == 403 {
            return Err(LlmError::Auth(format!("HTTP {status} from {}", self.name)));
        }
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(LlmError::Http(format!("HTTP {status}: {text}")));
        }

        let payload: serde_json::Value = resp.json().await.map_err(|e| LlmError::Parse(e.to_string()))?;
        let content = payload
            .pointer("/choices/0/message/content")
            .and_then(|v| v.as_str())
            .ok_or_else(|| LlmError::Parse("missing choices[0].message.content".to_string()))?;
        let model = payload.get("model").and_then(|v| v.as_str()).unwrap_or(&self.model).to_string();
        Ok(ChatResponse { content: content.to_string(), model })
    }

    fn caps(&self) -> Caps {
        self.caps.clone()
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn model(&self) -> &str {
        &self.model
    }

    fn is_internal(&self) -> bool {
        self.internal
    }
}

/// Anthropic Claude Messages API provider.
pub struct AnthropicProvider {
    name: String,
    endpoint: String,
    model: String,
    api_key: String,
    ca_cert_path: Option<String>,
    internal: bool,
    timeout_secs: u64,
    caps: Caps,
    client: reqwest::Client,
}

impl AnthropicProvider {
    pub fn new(
        name: impl Into<String>,
        base_url: &str,
        model: impl Into<String>,
        api_key: impl Into<String>,
        ca_cert_path: Option<&str>,
        caps: Caps,
    ) -> Result<Self, LlmError> {
        let base = base_url.trim_end_matches('/');
        let endpoint = if base.ends_with("/v1/messages") { base.to_string() } else { format!("{base}/v1/messages") };
        let timeout_secs = 60;
        let ca_owned = ca_cert_path.map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
        let client = build_http_client(timeout_secs, ca_owned.as_deref())?;
        Ok(Self {
            name: name.into(),
            endpoint,
            model: model.into(),
            api_key: api_key.into(),
            ca_cert_path: ca_owned,
            internal: false,
            timeout_secs,
            caps,
            client,
        })
    }

    pub fn with_internal(mut self, internal: bool) -> Self {
        self.internal = internal;
        self
    }

    pub fn with_timeout(mut self, timeout_secs: u64) -> Result<Self, LlmError> {
        self.timeout_secs = timeout_secs.max(1);
        self.client = build_http_client(self.timeout_secs, self.ca_cert_path.as_deref())?;
        Ok(self)
    }
}

#[async_trait]
impl Provider for AnthropicProvider {
    async fn complete(&self, req: ChatRequest) -> Result<ChatResponse, LlmError> {
        let body = json!({
            "model": self.model,
            "max_tokens": 8192,
            "temperature": req.temperature,
            "system": req.system,
            "messages": [
                { "role": "user", "content": req.user }
            ]
        });
        let resp = self
            .client
            .post(&self.endpoint)
            .header("x-api-key", &self.api_key)
            .header("anthropic-version", "2023-06-01")
            .json(&body)
            .send()
            .await
            .map_err(|e| if e.is_timeout() { LlmError::Timeout(self.timeout_secs) } else { LlmError::Http(e.to_string()) })?;
        let status = resp.status();
        if status.as_u16() == 401 || status.as_u16() == 403 {
            return Err(LlmError::Auth(format!("HTTP {status} from {}", self.name)));
        }
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(LlmError::Http(format!("HTTP {status}: {text}")));
        }

        let payload: serde_json::Value = resp.json().await.map_err(|e| LlmError::Parse(e.to_string()))?;
        let content =
            payload.pointer("/content/0/text").and_then(|v| v.as_str()).ok_or_else(|| LlmError::Parse("missing content[0].text".to_string()))?;
        let model = payload.get("model").and_then(|v| v.as_str()).unwrap_or(&self.model).to_string();
        Ok(ChatResponse { content: content.to_string(), model })
    }

    fn caps(&self) -> Caps {
        self.caps.clone()
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn model(&self) -> &str {
        &self.model
    }

    fn is_internal(&self) -> bool {
        self.internal
    }
}

/// Deterministic mock provider for offline unit tests and integration verification.
pub struct MockProvider {
    name: String,
    model: String,
    internal: bool,
    caps: Caps,
    responses: Mutex<VecDeque<Result<String, String>>>,
    calls: Mutex<Vec<ChatRequest>>,
}

impl MockProvider {
    pub fn new(name: impl Into<String>, model: impl Into<String>, internal: bool) -> Self {
        Self {
            name: name.into(),
            model: model.into(),
            internal,
            caps: Caps::default(),
            responses: Mutex::new(VecDeque::new()),
            calls: Mutex::new(Vec::new()),
        }
    }

    pub fn push_json(&self, content: impl Into<String>) {
        if let Ok(mut q) = self.responses.lock() {
            q.push_back(Ok(content.into()));
        }
    }

    pub fn push_error(&self, err: impl Into<String>) {
        if let Ok(mut q) = self.responses.lock() {
            q.push_back(Err(err.into()));
        }
    }

    pub fn call_count(&self) -> usize {
        self.calls.lock().map(|c| c.len()).unwrap_or(0)
    }

    pub fn recorded_requests(&self) -> Vec<ChatRequest> {
        self.calls.lock().map(|c| c.clone()).unwrap_or_default()
    }
}

#[async_trait]
impl Provider for MockProvider {
    async fn complete(&self, req: ChatRequest) -> Result<ChatResponse, LlmError> {
        if let Ok(mut c) = self.calls.lock() {
            c.push(req);
        }
        let next = self.responses.lock().map_err(|_| LlmError::Http("mock mutex poisoned".to_string()))?.pop_front();
        match next {
            Some(Ok(content)) => Ok(ChatResponse { content, model: self.model.clone() }),
            Some(Err(e)) => Err(LlmError::Http(e)),
            None => Err(LlmError::Http("mock provider queue empty".to_string())),
        }
    }

    fn caps(&self) -> Caps {
        self.caps.clone()
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn model(&self) -> &str {
        &self.model
    }

    fn is_internal(&self) -> bool {
        self.internal
    }
}

/// CLI-backed LLM provider (Claude Code `claude`, GitHub Copilot `copilot`, OpenAI `codex`, or custom command).
pub struct CliProvider {
    name: String,
    command: String,
    args: Vec<String>,
    model: String,
    internal: bool,
    timeout_secs: u64,
    caps: Caps,
}

impl CliProvider {
    pub fn new(name: impl Into<String>, command: impl Into<String>, args: Vec<String>, model: impl Into<String>, caps: Caps) -> Self {
        Self { name: name.into(), command: command.into(), args, model: model.into(), internal: false, timeout_secs: 120, caps }
    }

    pub fn claude_cli(name: impl Into<String>, command: &str, model: &str, caps: Caps) -> Self {
        let cmd = if command.trim().is_empty() { "claude" } else { command.trim() };
        let mut args = vec!["-p".to_string(), "--output-format".to_string(), "text".to_string()];
        if !model.trim().is_empty() {
            args.push("--model".to_string());
            args.push(model.trim().to_string());
        }
        let m = if model.trim().is_empty() { "claude-cli" } else { model.trim() };
        Self::new(name, cmd, args, m, caps)
    }

    pub fn copilot_cli(name: impl Into<String>, command: &str, model: &str, caps: Caps) -> Self {
        let cmd = if command.trim().is_empty() { "copilot" } else { command.trim() };
        let mut args = vec!["-s".to_string(), "-p".to_string(), "Follow the instructions from stdin and respond with valid JSON only.".to_string()];
        if !model.trim().is_empty() {
            args.push("--model".to_string());
            args.push(model.trim().to_string());
        }
        let m = if model.trim().is_empty() { "copilot-cli" } else { model.trim() };
        Self::new(name, cmd, args, m, caps)
    }

    pub fn codex_cli(name: impl Into<String>, command: &str, model: &str, caps: Caps) -> Self {
        let cmd = if command.trim().is_empty() { "codex" } else { command.trim() };
        let mut args = vec!["exec".to_string(), "-".to_string()];
        if !model.trim().is_empty() {
            args.push("--model".to_string());
            args.push(model.trim().to_string());
        }
        let m = if model.trim().is_empty() { "codex-cli" } else { model.trim() };
        Self::new(name, cmd, args, m, caps)
    }

    pub fn with_internal(mut self, internal: bool) -> Self {
        self.internal = internal;
        self
    }

    pub fn with_timeout(mut self, timeout_secs: u64) -> Self {
        self.timeout_secs = timeout_secs.max(1);
        self
    }
}

#[async_trait]
impl Provider for CliProvider {
    async fn complete(&self, req: ChatRequest) -> Result<ChatResponse, LlmError> {
        let command = self.command.clone();
        let args = self.args.clone();
        let model = self.model.clone();
        let timeout_secs = self.timeout_secs;
        let prompt = format!("{}\n\n{}\n\nRespond with valid JSON only.", req.system, req.user);
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cancel_worker = std::sync::Arc::clone(&cancel);

        let handle = tokio::task::spawn_blocking(move || run_cli_command(&command, &args, &prompt, &cancel_worker));
        let output = match tokio::time::timeout(Duration::from_secs(timeout_secs), handle).await {
            Ok(joined) => joined.map_err(|e| LlmError::Http(format!("CLI task join error: {e}")))??,
            Err(_) => {
                cancel.store(true, std::sync::atomic::Ordering::Release);
                return Err(LlmError::Timeout(timeout_secs));
            }
        };

        Ok(ChatResponse { content: output, model })
    }

    fn caps(&self) -> Caps {
        self.caps.clone()
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn model(&self) -> &str {
        &self.model
    }

    fn is_internal(&self) -> bool {
        self.internal
    }
}

fn spawn_cli_process(command: &str, args: &[String]) -> Result<std::process::Child, LlmError> {
    use std::process::{Command, Stdio};

    let build = |prog: &str| {
        let mut c = Command::new(prog);
        c.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            c.creation_flags(CREATE_NO_WINDOW);
        }
        c
    };

    match build(command).spawn() {
        Ok(child) => Ok(child),
        #[cfg(target_os = "windows")]
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !command.contains(['.', '\\', '/']) => {
            for ext in [".cmd", ".bat", ".exe"] {
                if let Ok(child) = build(&format!("{command}{ext}")).spawn() {
                    return Ok(child);
                }
            }
            Err(LlmError::Http(format!("failed to spawn '{command}': {e}")))
        }
        Err(e) => Err(LlmError::Http(format!("failed to spawn '{command}': {e}"))),
    }
}

fn read_pipe(pipe: Option<impl std::io::Read + Send + 'static>) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut r) = pipe {
            let _ = r.read_to_end(&mut buf);
        }
        buf
    })
}

fn run_cli_command(command: &str, args: &[String], prompt: &str, cancel: &std::sync::atomic::AtomicBool) -> Result<String, LlmError> {
    use std::io::Write;
    use std::sync::atomic::Ordering;

    let mut child = spawn_cli_process(command, args)?;
    let stdout_handle = read_pipe(child.stdout.take());
    let stderr_handle = read_pipe(child.stderr.take());

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(prompt.as_bytes()).map_err(|e| {
            let _ = child.kill();
            let _ = child.wait();
            LlmError::Http(format!("failed to write prompt to '{command}': {e}"))
        })?;
    }

    let status = loop {
        if cancel.load(Ordering::Acquire) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(LlmError::Http(format!("CLI '{command}' cancelled")));
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(LlmError::Http(format!("failed waiting for '{command}': {e}")));
            }
        }
    };

    let stdout_bytes = stdout_handle.join().unwrap_or_default();
    let stderr_bytes = stderr_handle.join().unwrap_or_default();
    if !status.success() {
        let stderr = String::from_utf8_lossy(&stderr_bytes).trim().to_string();
        let detail = if stderr.is_empty() { String::from_utf8_lossy(&stdout_bytes).trim().to_string() } else { stderr };
        return Err(LlmError::Http(format!("CLI '{command}' exited with {status}: {detail}")));
    }
    Ok(String::from_utf8_lossy(&stdout_bytes).trim().to_string())
}
