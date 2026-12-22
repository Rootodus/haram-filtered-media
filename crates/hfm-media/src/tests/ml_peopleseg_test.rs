#[cfg(test)]
mod tests {

    use crate::ml::PeopleSegFilter;

    #[test]
    fn test_dilate_mask_noop_and_empty() {
        assert!(PeopleSegFilter::dilate_mask(&[], 0, 0, 3, 1).is_empty());

        let mask = vec![0, 1, 0, 0];
        assert_eq!(PeopleSegFilter::dilate_mask(&mask, 2, 2, 3, 0), mask);
    }

    #[test]
    fn test_dilate_mask_3x3_expands_center_pixel() {
        // 5x5 grid with a single 1 at center (2, 2)
        let mut mask = vec![0u8; 25];
        mask[2 * 5 + 2] = 1;

        let dilated = PeopleSegFilter::dilate_mask(&mask, 5, 5, 3, 1);

        // Expect a 3x3 block of 1s covering rows 1..=3, cols 1..=3
        let expected = vec![
            0, 0, 0, 0, 0, 0, 1, 1, 1, 0, 0, 1, 1, 1, 0, 0, 1, 1, 1, 0, 0, 0, 0, 0, 0,
        ];
        assert_eq!(dilated, expected);
    }
}
