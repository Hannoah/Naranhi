use thiserror::Error;

#[derive(Debug, Error)]
pub enum LlmError {
    #[error("HTTP request failed: {0}")]
    Http(String),
    #[error("authentication failed: {0}")]
    Auth(String),
    #[error("JSON parse failed: {0}")]
    Parse(String),
    #[error("response validation failed: {0}")]
    Validation(String),
    #[error("document is marked internal-provider-only; refusing external provider '{0}'")]
    InternalProviderOnlyViolation(String),
    #[error("keychain error: {0}")]
    Keychain(String),
    #[error("cache/database error: {0}")]
    Cache(String),
    #[error("configuration error: {0}")]
    Config(String),
    #[error("request timed out after {0}s")]
    Timeout(u64),
}
