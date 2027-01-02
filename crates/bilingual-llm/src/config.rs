use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::LlmError;
use crate::provider::{AnthropicProvider, Caps, CliProvider, OpenAiCompatibleProvider, Provider};

pub const KEYCHAIN_PREFIX: &str = "keychain:";
pub const KEYCHAIN_SERVICE: &str = "Naranhi";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderConfig {
    pub kind: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub api_key_ref: String,
    #[serde(default)]
    pub ca_cert: String,
    #[serde(default = "default_concurrency")]
    pub max_concurrency: usize,
    #[serde(default = "default_timeout_secs")]
    pub timeout_secs: u64,
    #[serde(default)]
    pub internal: bool,
    #[serde(default = "default_json_mode")]
    pub json_mode: bool,
    #[serde(default = "default_max_context")]
    pub max_context_tokens: usize,
}

fn default_concurrency() -> usize {
    4
}

fn default_timeout_secs() -> u64 {
    60
}

fn default_json_mode() -> bool {
    true
}

fn default_max_context() -> usize {
    16_000
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutingConfig {
    #[serde(default)]
    pub full: String,
    #[serde(default)]
    pub selection: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub provider: BTreeMap<String, ProviderConfig>,
    #[serde(default)]
    pub routing: RoutingConfig,
}

impl AppConfig {
    pub fn default_data_dir() -> Option<PathBuf> {
        #[cfg(target_os = "windows")]
        {
            std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join("Naranhi"))
        }
        #[cfg(not(target_os = "windows"))]
        {
            std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".config").join("naranhi"))
        }
    }

    pub fn default_config_path() -> Option<PathBuf> {
        Self::default_data_dir().map(|d| d.join("config.toml"))
    }

    pub fn load_from_str(raw: &str) -> Result<Self, LlmError> {
        toml::from_str(raw).map_err(|e| LlmError::Config(e.to_string()))
    }

    pub fn load_from_path(path: &Path) -> Result<Self, LlmError> {
        let raw = std::fs::read_to_string(path).map_err(|e| LlmError::Config(format!("failed to read {}: {e}", path.display())))?;
        Self::load_from_str(&raw)
    }

    pub fn provider_names(&self) -> Vec<String> {
        self.provider.keys().cloned().collect()
    }

    pub fn build_provider(&self, name: &str) -> Result<Box<dyn Provider>, LlmError> {
        let cfg = self.provider.get(name).ok_or_else(|| LlmError::Config(format!("unknown provider '{name}'")))?;
        let caps = Caps { json_mode: cfg.json_mode, max_context_tokens: cfg.max_context_tokens, max_concurrency: cfg.max_concurrency.max(1) };
        let ca = if cfg.ca_cert.trim().is_empty() { None } else { Some(cfg.ca_cert.as_str()) };
        match cfg.kind.as_str() {
            "openai_compatible" => {
                let api_key = resolve_api_key(&cfg.api_key_ref)?;
                Ok(Box::new(
                    OpenAiCompatibleProvider::new(name, &cfg.base_url, &cfg.model, api_key, ca, caps)?
                        .with_internal(cfg.internal)
                        .with_timeout(cfg.timeout_secs)?,
                ))
            }
            "anthropic" => {
                let api_key = resolve_api_key(&cfg.api_key_ref)?;
                Ok(Box::new(
                    AnthropicProvider::new(name, &cfg.base_url, &cfg.model, api_key, ca, caps)?
                        .with_internal(cfg.internal)
                        .with_timeout(cfg.timeout_secs)?,
                ))
            }
            "claude_cli" => {
                Ok(Box::new(CliProvider::claude_cli(name, &cfg.command, &cfg.model, caps).with_internal(cfg.internal).with_timeout(cfg.timeout_secs)))
            }
            "copilot_cli" => Ok(Box::new(
                CliProvider::copilot_cli(name, &cfg.command, &cfg.model, caps).with_internal(cfg.internal).with_timeout(cfg.timeout_secs),
            )),
            "codex_cli" => {
                Ok(Box::new(CliProvider::codex_cli(name, &cfg.command, &cfg.model, caps).with_internal(cfg.internal).with_timeout(cfg.timeout_secs)))
            }
            "cli" => {
                if cfg.command.trim().is_empty() {
                    return Err(LlmError::Config(format!("provider '{name}' (kind='cli') requires `command`")));
                }
                let model = if cfg.model.trim().is_empty() { name.to_string() } else { cfg.model.clone() };
                Ok(Box::new(
                    CliProvider::new(name, cfg.command.trim(), cfg.args.clone(), model, caps)
                        .with_internal(cfg.internal)
                        .with_timeout(cfg.timeout_secs),
                ))
            }
            other => Err(LlmError::Config(format!("unsupported provider kind '{other}'"))),
        }
    }
}

/// Resolve an API key reference from the OS keychain (`keychain:<entry>`).
/// Raw inline keys are intentionally rejected to enforce Section 10 security rules.
pub fn resolve_api_key(api_key_ref: &str) -> Result<String, LlmError> {
    let trimmed = api_key_ref.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if let Some(entry_name) = trimmed.strip_prefix(KEYCHAIN_PREFIX) {
        if entry_name.is_empty() {
            return Err(LlmError::Keychain("empty keychain entry name".to_string()));
        }
        let entry = keyring::Entry::new(KEYCHAIN_SERVICE, entry_name).map_err(|e| LlmError::Keychain(e.to_string()))?;
        entry.get_password().map_err(|e| LlmError::Keychain(format!("{entry_name}: {e}")))
    } else {
        Err(LlmError::Config("api_key_ref must use 'keychain:<entry>' format; plaintext keys are not allowed in config.toml".to_string()))
    }
}

/// Store an API key in the OS keychain.
pub fn store_api_key(entry_name: &str, secret: &str) -> Result<(), LlmError> {
    let entry = keyring::Entry::new(KEYCHAIN_SERVICE, entry_name).map_err(|e| LlmError::Keychain(e.to_string()))?;
    entry.set_password(secret).map_err(|e| LlmError::Keychain(e.to_string()))
}
