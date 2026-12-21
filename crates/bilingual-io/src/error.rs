use thiserror::Error;

#[derive(Debug, Error)]
pub enum IoError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("DOCX error: {0}")]
    Docx(String),
    #[error("ZIP error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("XML/JSON sidecar error: {0}")]
    Sidecar(String),
    #[error("invalid filename or pair path: {0}")]
    InvalidPath(String),
}
