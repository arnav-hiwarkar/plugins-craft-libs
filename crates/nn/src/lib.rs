#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod backend;
mod error;
mod store;
mod tensor;
mod tract;

pub use backend::{Backend, BackendKind, Backends, Engine, IoSpec, LoadSpec, LoadedModel};
pub use error::NnError;
pub use store::{ModelId, ModelSegment, ModelStore, StoreLimits};
pub use tensor::{DType, Image, ImageLayout, ImageView, MAX_ELEMENTS, MAX_RANK, Order, PixelFormat, Shape, Tensor, TensorView};
pub use tract::TractBackend;
