//! Text filter abstraction and implementations.

pub mod detox;
pub mod mock;

use crate::text::types::{FilterError, FilterResult, ProcessedChunk, RawChunk};

/// A filter that processes raw text chunks.
pub trait TextFilter: crate::TextFilter + Send + Sync {
    /// Process a raw chunk and produce a processed chunk.
    /// Takes &mut self because ONNX sessions mutate internal memory during inference.
    fn process(&mut self, raw: &RawChunk) -> FilterResult<ProcessedChunk> {
        let cleaned = self
            .filter_text(&raw.data)
            .map_err(|e| FilterError::Internal(e.to_string()))?;
        Ok(ProcessedChunk::new(cleaned))
    }
}

pub use detox::BartDetoxFilter;
pub use mock::{NoopFilter, UppercaseFilter};
