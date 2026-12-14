use thiserror::Error;

#[derive(Debug, Error)]
pub enum SharedError {
    #[error("network error: {0}")]
    Network(#[from] reqwest::Error),
    #[error("http {status}: {message}")]
    Http { status: u16, message: String },
    #[error("not found: {0}")]
    NotFound(String),
    #[error("conflict (current revision {current_revision:?}): {message}")]
    Conflict {
        current_revision: Option<i64>,
        message: String,
    },
    #[error("unauthorized")]
    Unauthorized,
    #[error("invalid response: {0}")]
    InvalidResponse(String),
    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),
}
