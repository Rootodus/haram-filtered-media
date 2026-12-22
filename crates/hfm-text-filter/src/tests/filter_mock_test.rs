#[cfg(test)]
mod tests {

    use crate::filter::NoopFilter;
    use crate::filter::TextFilter;
    use crate::filter::UppercaseFilter;
    use crate::types::RawChunk;

    #[test]
    fn test_uppercase() {
        let raw = RawChunk::new("hello world");
        let mut filter = UppercaseFilter;
        let processed = filter.process(&raw).unwrap();
        assert_eq!(processed.data, "HELLO WORLD");
    }

    #[test]
    fn test_noop() {
        let raw = RawChunk::new("keep as is");
        let mut filter = NoopFilter;
        let processed = filter.process(&raw).unwrap();
        assert_eq!(processed.data, "keep as is");
    }
}
