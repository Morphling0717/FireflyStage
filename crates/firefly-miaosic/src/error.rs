use thiserror::Error;

pub type Result<T> = std::result::Result<T, MiaosicError>;

#[derive(Debug, Error)]
pub enum MiaosicError {
    #[error("HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),

    #[error("External API error ({provider}): {message}")]
    ExternalApi { provider: String, message: String },

    #[error("Media not found: {0}")]
    NotFound(String),

    #[error("Provider not found: {0}")]
    ProviderNotFound(String),

    #[error("Invalid identifier: {0}")]
    InvalidIdentifier(String),

    #[error("Operation not supported by provider {0}")]
    NotSupported(String),

    #[error("Authentication required or expired ({0})")]
    AuthRequired(String),

    #[error("Cryptography or signing error: {0}")]
    Crypto(String),

    #[error("JSON parse error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
}
