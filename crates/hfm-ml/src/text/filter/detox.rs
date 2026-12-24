//! Orchestration of the BART model, tying together ONNX, tokenization, and masking.

use crate::text::bart_onnx::BartOnnxModel;
use crate::text::filter::TextFilter;
use crate::text::kv_cache::PopulatedCache;
use crate::text::regex_fallback::RegexFallback;
use crate::text::token_mask::TokenMask;
use crate::text::tokenizer::BartTokenizer;
use crate::text::types::tensor::{AttentionMask, TokenIds};
use crate::text::types::{FilterError, FilterResult, ProcessedChunk, RawChunk};
use std::path::Path;

pub struct BartDetoxFilter {
    model: BartOnnxModel,
    tokenizer: BartTokenizer,
    mask: TokenMask,
    regex_fallback: RegexFallback,
    max_new_tokens: usize,
    eos_token_id: i64,
    decoder_start_token_id: i64,
}

impl BartDetoxFilter {
    pub fn new(
        model_dir: &Path,
        banned_words: Vec<String>,
        max_new_tokens: usize,
        eos_token_id: i64,
        decoder_start_token_id: i64,
    ) -> Result<Self, FilterError> {
        let model = BartOnnxModel::new(model_dir)?;
        let tokenizer = BartTokenizer::new(model_dir)?;
        let mask = TokenMask::new(&banned_words, &tokenizer);
        let regex_fallback = RegexFallback::new(&banned_words);

        Ok(Self {
            model,
            tokenizer,
            mask,
            regex_fallback,
            max_new_tokens,
            eos_token_id,
            decoder_start_token_id,
        })
    }

    /// The safety net. Replaces any banned word that slipped past the mask.
    fn apply_regex_fallback(&self, text: &str) -> String {
        self.regex_fallback.apply(text)
    }

    fn generate(&mut self, input_text: &str) -> FilterResult<String> {
        // 1. Preprocessing
        let input_ids = self.tokenizer.encode(input_text)?;
        let seq_len = input_ids.0.len();
        let attention_mask = AttentionMask(vec![1; seq_len]);

        // 2. Run Encoder
        let encoder_hidden = self.model.run_encoder(&input_ids, &attention_mask)?;

        // 3. Generation Loop
        let mut generated_tokens = vec![self.decoder_start_token_id];
        let mut current_input = TokenIds(vec![self.decoder_start_token_id]);
        let mut cache: Option<PopulatedCache> = None;

        for _step in 0..self.max_new_tokens {
            let (mut logits, new_cache) = if let Some(past) = cache.take() {
                self.model
                    .run_decoder_step_with_past(&current_input, &attention_mask, past)?
            } else {
                self.model
                    .run_decoder_step_one(&current_input, &encoder_hidden, &attention_mask)?
            };

            cache = Some(new_cache);

            // Apply Trie mask
            self.mask.apply_mask(&mut logits, &generated_tokens);

            // Select next token
            let next_token = TokenMask::select_next_token(&logits)?;

            generated_tokens.push(next_token);

            if next_token == self.eos_token_id {
                break;
            }

            current_input = TokenIds(vec![next_token]);
        }

        // 4. Postprocessing
        let output_tokens = TokenIds(generated_tokens[1..].to_vec());
        let decoded = self.tokenizer.decode(&output_tokens)?;

        // 5. Fallback
        let cleaned = self.apply_regex_fallback(&decoded);

        Ok(cleaned)
    }
}

impl crate::TextFilter for BartDetoxFilter {
    fn filter_text(&mut self, input: &str) -> anyhow::Result<String> {
        self.generate(input).map_err(|e| anyhow::anyhow!("{e}"))
    }
}

impl TextFilter for BartDetoxFilter {
    fn process(&mut self, raw: &RawChunk) -> FilterResult<ProcessedChunk> {
        let output_text = self.generate(&raw.data)?;
        Ok(ProcessedChunk::new(output_text))
    }
}
