//! Text filter abstraction and implementations.

pub mod detox;
pub mod mock;

use crate::types::{FilterResult, ProcessedChunk, RawChunk};

/// A filter that processes raw text chunks.
pub trait TextFilter: Send + Sync {
    /// Process a raw chunk and produce a processed chunk.
    /// Takes &mut self because ONNX sessions mutate internal memory during inference.
    fn process(&mut self, raw: &RawChunk) -> FilterResult<ProcessedChunk>;
}

pub use detox::BartDetoxFilter;
pub use mock::{NoopFilter, UppercaseFilter};
