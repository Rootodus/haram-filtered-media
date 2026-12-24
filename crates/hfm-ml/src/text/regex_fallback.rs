//! Deterministic regex-based fallback.
//!
//! Safety net for the case where the Trie mask misses a banned word.
//! Uses whole-word, case-insensitive matching to avoid false positives
//! on innocent substrings (e.g., "ass" inside "class").
//!
//! Known limitation: inflections of banned words ("shitting") are not matched
//! by a banned root ("shit") unless explicitly added to the list. Add the
//! inflected forms to `banned_words.txt` if needed.

pub struct RegexFallback {
    patterns: Vec<regex::Regex>,
}

impl RegexFallback {
    pub fn new(banned_words: &[String]) -> Self {
        let patterns = banned_words
            .iter()
            .map(|word| {
                let pattern = format!(r"(?i)\b{}\b", regex::escape(word));
                regex::Regex::new(&pattern)
                    .unwrap_or_else(|e| panic!("Invalid banned word {:?}: {}", word, e))
            })
            .collect();
        Self { patterns }
    }

    pub fn apply(&self, text: &str) -> String {
        let mut result = text.to_string();
        for re in &self.patterns {
            result = re.replace_all(&result, "[redacted]").to_string();
        }
        result
    }
}

#[cfg(test)]
#[path = "../tests/regex_fallback_test.rs"]
mod tests;
