use std::io;

use crate::store::ModelId;

#[derive(Debug, thiserror::Error)]
pub enum NnError {
    #[error("model store io: {0}")]
    Io(#[from] io::Error),
    #[error("model sha256 {actual} does not match the expected {expected}")]
    HashMismatch { expected: ModelId, actual: ModelId },
    #[error("model is larger than the {limit} byte limit")]
    TooLarge { limit: u64 },
    #[error("model is empty")]
    Empty,
    #[error("model {0} is not in the store")]
    NotFound(ModelId),
    #[error("model id must be 64 lowercase hex digits")]
    BadId,
    #[error("tensor rank {0} exceeds the maximum")]
    Rank(usize),
    #[error("tensor has too many elements")]
    TooManyElements,
    #[error("tensor needs {expected} bytes, got {actual}")]
    LengthMismatch { expected: usize, actual: usize },
    #[error("image rows are not packed")]
    NotContiguous,
    #[error("unsupported layout: {0}")]
    Layout(&'static str),
    #[error("model takes {expected} inputs, got {actual}")]
    InputCount { expected: usize, actual: usize },
    #[error("input {index} does not match the model's dtype or shape")]
    InputMismatch { index: usize },
    #[error("no registered backend is in the requested order")]
    NoBackend,
    #[error("backend: {0}")]
    Backend(String),
    #[error("backend panicked")]
    BackendPanicked,
}
