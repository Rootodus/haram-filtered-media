//! Wrapper around the HuggingFace tokenizer to isolate it from ONNX logic.

use crate::text::types::tensor::TokenIds;
use crate::text::types::{FilterError, FilterResult};
use std::path::Path;
use tokenizers::{DecodeOptions, EncodeOptions, Tokenizer};

const MAX_TOKENS: usize = 1024;

pub struct BartTokenizer {
    inner: Tokenizer,
}

impl BartTokenizer {
    pub fn new(model_dir: &Path) -> Result<Self, FilterError> {
        let path = model_dir.join("tokenizer.json");
        let inner = tokenizers::from_file(&path).map_err(|e| {
            FilterError::Tokenizer(format!("Failed to load tokenizer from {:?}: {}", path, e))
        })?;
        Ok(Self { inner })
    }

    /// Encode a string into token IDs.
    /// Adds BOS/EOS tokens and truncates to MAX_TOKENS to prevent ONNX shape panics.
    pub fn encode(&self, text: &str) -> FilterResult<TokenIds> {
        let options = EncodeOptions::default(); // add_special_tokens = true by default
        let encodings = self
            .inner
            .encode(text, &options)
            .wait()
            .map_err(|e| FilterError::Tokenizer(format!("Failed to encode text: {}", e)))?;

        let ids: Vec<i64> = encodings[0]
            .ids()
            .iter()
            .take(MAX_TOKENS)
            .map(|&x| x as i64)
            .collect();
        Ok(TokenIds(ids))
    }

    /// Encode a string WITHOUT special tokens (used for building the Trie).
    pub fn encode_no_special(&self, text: &str) -> FilterResult<TokenIds> {
        let mut options = EncodeOptions::default();
        options.add_special_tokens = false;

        let encodings = self.inner.encode(text, &options).wait().map_err(|e| {
            FilterError::Tokenizer(format!("Failed to encode text (no special): {}", e))
        })?;

        let ids: Vec<i64> = encodings[0].ids().iter().map(|&x| x as i64).collect();
        Ok(TokenIds(ids))
    }

    /// Decode token IDs back to a string.
    /// Skips special tokens during decoding.
    pub fn decode(&self, ids: &TokenIds) -> FilterResult<String> {
        let u32_ids: Vec<u32> = ids.0.iter().map(|&x| x as u32).collect();
        self.inner
            .decode(&u32_ids, &DecodeOptions::default())
            .map_err(|e| FilterError::Tokenizer(format!("Failed to decode tokens: {}", e)))
    }

    /// Returns the size of the vocabulary.
    pub fn vocab_size(&self) -> usize {
        self.inner.get_vocab_size(true)
    }
}
