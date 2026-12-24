//! The Trie logic for preemptive logit masking.

use crate::text::tokenizer::BartTokenizer;
use std::collections::HashMap;

/// A node in the Trie.
struct TrieNode {
    children: HashMap<u32, TrieNode>,
    is_banned_end: bool,
}

impl TrieNode {
    fn new() -> Self {
        Self {
            children: HashMap::new(),
            is_banned_end: false,
        }
    }
}

pub struct TokenMask {
    root: TrieNode,
}

impl TokenMask {
    /// Build the Trie from the static banned words list.
    pub fn new(banned_words: &[String], tokenizer: &BartTokenizer) -> Self {
        let mut root = TrieNode::new();

        for word in banned_words {
            if let Ok(token_ids) = tokenizer.encode_no_special(word) {
                if token_ids.0.is_empty() {
                    continue;
                }
                let mut current = &mut root;
                for &id in &token_ids.0 {
                    current = current
                        .children
                        .entry(id as u32)
                        .or_insert_with(TrieNode::new);
                }
                current.is_banned_end = true;
            }
        }

        Self { root }
    }

    /// Helper: Walk the Trie from the root with the given sequence.
    /// Returns the final node if the exact path exists.
    fn walk(&self, tokens: &[i64]) -> Option<&TrieNode> {
        let mut current = &self.root;
        for &token in tokens {
            current = current.children.get(&(token as u32))?;
        }
        Some(current)
    }

    /// Modify the raw logits slice in-place, setting forbidden tokens to -inf.
    pub fn apply_mask(&self, logits: &mut [f32], recent_tokens: &[i64]) {
        // We check every possible suffix of the recent tokens, INCLUDING the empty suffix.
        // The empty suffix (walking to the root) is what masks single-token banned words.
        // This matches the behavior of HuggingFace's NoBadWordsLogitsProcessor.
        for start_idx in 0..=recent_tokens.len() {
            let suffix = &recent_tokens[start_idx..];
            if let Some(node) = self.walk(suffix) {
                for (token_id, child) in &node.children {
                    if child.is_banned_end {
                        let idx = *token_id as usize;
                        if idx < logits.len() {
                            logits[idx] = f32::NEG_INFINITY;
                        }
                    }
                }
            }
        }
    }

    /// Find the token ID with the highest probability (argmax).
    /// Returns an error if the model is in a dead end (all logits are -inf).
    pub fn select_next_token(logits: &[f32]) -> crate::text::types::FilterResult<i64> {
        let mut max_idx = 0;
        let mut max_val = f32::NEG_INFINITY;

        for (i, &val) in logits.iter().enumerate() {
            if val > max_val {
                max_val = val;
                max_idx = i;
            }
        }

        if max_val == f32::NEG_INFINITY {
            return Err(crate::text::types::FilterError::Mask(
                "Dead end: all tokens masked".into(),
            ));
        }

        Ok(max_idx as i64)
    }
}

#[cfg(test)]
#[path = "../tests/token_mask_test.rs"]
mod tests;
