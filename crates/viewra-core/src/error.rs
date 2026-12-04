use thiserror::Error;

/// Unified error type for headless `viewra-core` operations.
#[derive(Debug, Error)]
pub enum ViewraError {
    #[error("Image dimensions exceed safe memory limits")]
    AllocationLimitExceeded,

    #[error("Decode error: {0}")]
    Decode(String),

    #[error("Encode error: {0}")]
    Encode(String),

    #[error("EXIF error: {0}")]
    Exif(String),
}

pub type Result<T> = std::result::Result<T, ViewraError>;
