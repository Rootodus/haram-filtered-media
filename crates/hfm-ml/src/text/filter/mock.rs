//! Mock text filters for testing and development.

use crate::text::filter::TextFilter;

/// A filter that converts the raw text to uppercase.
/// This is useful for testing the pipeline logic without ONNX.
#[derive(Debug, Default)]
pub struct UppercaseFilter;

impl UppercaseFilter {
    pub fn new() -> Self {
        Self
    }
}

impl crate::TextFilter for UppercaseFilter {
    fn filter_text(&mut self, input: &str) -> anyhow::Result<String> {
        Ok(input.to_uppercase())
    }
}

impl TextFilter for UppercaseFilter {}

/// A filter that returns the raw chunk unchanged (no-op).
/// Useful for testing buffer behavior without any transformation.
#[derive(Debug, Default)]
pub struct NoopFilter;

impl NoopFilter {
    pub fn new() -> Self {
        Self
    }
}

impl crate::TextFilter for NoopFilter {
    fn filter_text(&mut self, input: &str) -> anyhow::Result<String> {
        Ok(input.to_string())
    }
}

impl TextFilter for NoopFilter {}

#[cfg(test)]
#[path = "../../tests/filter_mock_test.rs"]
mod tests;
