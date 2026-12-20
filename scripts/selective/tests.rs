use super::*;

#[test]
fn disabled_by_default_and_cleared_on_scope_change_or_bypass() {
    prepare(None);
    render(|| compressed(b"a", || vec![1]));
    prepare(Some([1; 8]));
    assert_eq!(render(|| compressed(b"a", || vec![2])), [2]);
    assert_eq!(compressed(b"a", || vec![3]), [3]);
    prepare(Some([1; 8]));
    assert_eq!(render(|| compressed(b"a", || panic!("must hit"))), [2]);
    prepare(Some([2; 8]));
    assert_eq!(render(|| compressed(b"a", || vec![4])), [4]);
    prepare(None);
    CACHE.with_borrow(|cache| assert_eq!(cache.entries.capacity(), 0));
}

#[test]
fn charges_keys_and_values_and_evicts_the_least_recently_used() {
    prepare(Some([3; 8]));
    render(|| {
        for i in 0..3 {
            compressed(&vec![i; 8192], || vec![1; 8192]);
        }
        compressed(&vec![0; 8192], || panic!("must hit"));
        compressed(&vec![3; 8192], || vec![1; 8192]);
        CACHE.with_borrow(|cache| {
            assert_eq!(cache.bytes, 3 * MAX_ENTRY);
            assert!(cache.bytes <= BUDGET);
        });
        compressed(&vec![0; 8192], || panic!("recent entry evicted"));
        assert_eq!(compressed(&vec![1; 8192], || vec![9]), [9]);
        compressed(&vec![9; MAX_ENTRY], || vec![1]);
        assert_eq!(compressed(&vec![9; MAX_ENTRY], || vec![2]), [2]);
        for i in 0..100 {
            compressed(&[i], || vec![i]);
        }
        CACHE.with_borrow(|cache| assert_eq!(cache.entries.len(), MAX_ENTRIES));
    });
}

#[test]
fn reuse_requires_same_face_and_same_glyph_order() {
    let bytes = include_bytes!(env!("TEST_FONT")).as_slice();
    let face = Font::new(bytes.into(), 0).unwrap();
    let other = Font::new(bytes.into(), 0).unwrap();
    let map = GlyphRemapper::new_from_glyphs(&[1, 2]);
    let reversed = GlyphRemapper::new_from_glyphs(&[2, 1]);
    prepare(Some([4; 8]));
    render(|| {
        let bbox = Rect::from_xywh(0., 0., 3., 4.).unwrap();
        remember(&face, &map, 3, bbox, b"subset");
        assert_eq!(font(&face.clone(), &map), Some((3, bbox, b"subset".to_vec())));
        assert!(font(&face, &reversed).is_none());
        assert!(font(&other, &map).is_none());
    });
}
