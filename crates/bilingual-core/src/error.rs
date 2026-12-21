use thiserror::Error;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("paragraph not found: {0}")]
    ParagraphNotFound(String),
    #[error("invalid CSV glossary at line {line}: {message}")]
    InvalidGlossaryCsv { line: usize, message: String },
    #[error("invalid range {start}..{end} for text length {len}")]
    InvalidRange { start: usize, end: usize, len: usize },
    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),
}
