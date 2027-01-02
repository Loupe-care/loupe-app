use thiserror::Error;

/// Errors returned by `loupe-client-core`.
#[derive(Debug, Error)]
pub enum LoupeError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("Base64 decode error: {0}")]
    Base64(#[from] base64::DecodeError),

    #[error("Hex decode error: {0}")]
    Hex(#[from] hex::FromHexError),

    #[error("URL parse error: {0}")]
    Url(#[from] url::ParseError),

    #[error("HTTP client error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("Invalid server URL: {0}")]
    InvalidServerUrl(String),

    #[error("Server returned HTTP {status}: {body}")]
    ServerError { status: u16, body: String },

    #[error("Missing required archive entry: {0}")]
    MissingArchiveEntry(String),

    #[error("Invalid device certificate: {0}")]
    InvalidDeviceCert(String),

    #[error("Cryptographic signature verification failed: {0}")]
    InvalidSignature(String),

    #[error("Hash mismatch for {item}: expected {expected}, got {actual}")]
    HashMismatch {
        item: String,
        expected: String,
        actual: String,
    },

    #[error("Metadata mismatch: {0}")]
    MetadataMismatch(String),

    #[error("Invalid LCAL v1 binary: {0}")]
    InvalidLcal(String),

    #[error("Device transport error: {0}")]
    Transport(String),

    #[error("Device protocol error: {0}")]
    Protocol(String),

    #[error("No Loupe device found on {0}")]
    DeviceNotFound(String),

    #[error("Image decode/demosaic error: {0}")]
    ImageDecode(String),
}

impl LoupeError {
    /// Returns `true` when the server rejected the request with HTTP `401 Unauthorized`.
    pub fn is_unauthorized(&self) -> bool {
        matches!(self, Self::ServerError { status: 401, .. })
    }
}
