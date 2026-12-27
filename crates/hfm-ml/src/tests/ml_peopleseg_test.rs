use super::*;

#[test]
fn test_dilate_mask_noop_and_empty() {
    assert!(PeopleSegFilter::dilate_mask(&[], 0, 0, 3, 1).is_empty());

    let mask = vec![0, 1, 0, 0];
    assert_eq!(PeopleSegFilter::dilate_mask(&mask, 2, 2, 3, 0), mask);
}

#[test]
fn test_dilate_mask_3x3_expands_center_pixel() {
    let mut mask = vec![0u8; 25];
    mask[2 * 5 + 2] = 1;

    let dilated = PeopleSegFilter::dilate_mask(&mask, 5, 5, 3, 1);

    let expected = vec![
        0, 0, 0, 0, 0, 0, 1, 1, 1, 0, 0, 1, 1, 1, 0, 0, 1, 1, 1, 0, 0, 0, 0, 0, 0,
    ];
    assert_eq!(dilated, expected);
}

#[test]
fn test_preprocess_arbitrary_dimensions_no_nan() {
    // 1. Exact 1:1 fast path (192x192)
    let exact_rgba = vec![255u8; 192 * 192 * 4];
    let out_exact = PeopleSegFilter::preprocess_rgba_to_planar(&exact_rgba, 192, 192, 192, 192);
    assert_eq!(out_exact.len(), 3 * 192 * 192);
    assert!(out_exact.iter().all(|&v| (v - 1.0).abs() < 1e-6));

    // 2. Smaller than model dimensions (32x32 -> 192x192)
    let small_rgba = vec![128u8; 32 * 32 * 4];
    let out_small = PeopleSegFilter::preprocess_rgba_to_planar(&small_rgba, 32, 32, 192, 192);
    assert_eq!(out_small.len(), 3 * 192 * 192);
    assert!(
        out_small
            .iter()
            .all(|v| v.is_finite() && *v > 0.49 && *v < 0.51)
    );

    // 3. Larger non-multiple dimensions (960x540 -> 192x192)
    let hd_rgba = vec![0u8; 960 * 540 * 4];
    let out_hd = PeopleSegFilter::preprocess_rgba_to_planar(&hd_rgba, 960, 540, 192, 192);
    assert_eq!(out_hd.len(), 3 * 192 * 192);
    assert!(out_hd.iter().all(|&v| v == 0.0));
}
