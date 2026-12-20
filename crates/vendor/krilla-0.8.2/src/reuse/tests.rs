use super::*;

#[test]
fn disabled_by_default_and_cleared_on_scope_change_or_bypass() {
    prepare(None);
    render(|| compressed(b"a", || vec![1]));
    prepare(Some([1; 8]));
    assert_eq!(render(|| compressed(b"a", || vec![2])), [2]);
    assert_eq!(compressed(b"a", || vec![3]), [3]);
    prepare(Some([1; 8]));
    render(|| compressed(b"a", || vec![2]));
    assert_eq!(render(|| compressed(b"a", || panic!("must hit"))), [2]);
    prepare(Some([2; 8]));
    assert_eq!(render(|| compressed(b"a", || vec![4])), [4]);
    CACHE.with_borrow(|cache| assert!(cache.entries.is_empty()));
    prepare(None);
    CACHE.with_borrow(|cache| assert_eq!(cache.entries.capacity(), 0));
}

#[test]
fn first_sightings_and_same_document_repetitions_do_not_allocate_entries() {
    prepare(Some([5; 8]));
    for i in 0..100 {
        render(|| {
            for _ in 0..3 {
                compressed(&[i], || vec![i]);
            }
        });
    }
    CACHE.with_borrow(|cache| {
        assert_eq!(cache.bytes, 0);
        assert_eq!(cache.entries.capacity(), 0);
    });
    render(|| compressed(&[99], || vec![99]));
    assert_eq!(render(|| compressed(&[99], || panic!("must hit"))), [99]);
}

#[test]
fn stale_keys_and_admission_history_expire_even_without_new_misses() {
    prepare(Some([6; 8]));
    render(|| compressed(b"hot", || vec![1]));
    render(|| {
        compressed(b"hot", || vec![1]);
        compressed(b"cold", || vec![2]);
    });
    for _ in 0..MAX_AGE {
        render(|| ());
    }
    render(|| {
        CACHE.with_borrow(|cache| assert_eq!(cache.bytes, 0));
        compressed(b"hot", || vec![1]);
        compressed(b"cold", || vec![2]);
    });
    CACHE.with_borrow(|cache| assert!(cache.entries.is_empty()));
}

#[test]
fn admission_collision_cannot_return_another_stream() {
    prepare(Some([7; 8]));
    let mut hash = FxHasher::default();
    b"second".as_slice().hash(&mut hash);
    render(|| CACHE.with_borrow_mut(|cache| cache.streams.repeated(hash.finish(), 1)));
    render(|| compressed(b"second", || vec![2]));
    assert_eq!(render(|| compressed(b"first!", || vec![1])), [1]);
    assert_eq!(render(|| compressed(b"second", || panic!("must hit"))), [2]);
}

#[test]
fn charges_keys_and_values_and_evicts_the_least_recently_used() {
    prepare(Some([3; 8]));
    for _ in 0..2 {
        render(|| {
            for i in 0..4 {
                compressed(&vec![i; 8192], || vec![1; 8192]);
                if i == 2 {
                    compressed(&vec![0; 8192], || vec![1; 8192]);
                }
            }
        });
    }
    CACHE.with_borrow(|cache| {
        assert_eq!(cache.bytes, 3 * MAX_ENTRY);
        assert!(cache.bytes <= BUDGET);
    });
    render(|| {
        compressed(&vec![0; 8192], || panic!("recent entry evicted"));
        assert_eq!(compressed(&vec![1; 8192], || vec![9]), [9]);
        compressed(&vec![9; MAX_ENTRY], || vec![1]);
    });
    assert_eq!(render(|| compressed(&vec![9; MAX_ENTRY], || vec![2])), [2]);
    for _ in 0..2 {
        render(|| {
            for i in 0..=MAX_ENTRIES as u8 {
                compressed(&[i], || vec![i]);
            }
        });
    }
    CACHE.with_borrow(|cache| assert_eq!(cache.entries.len(), MAX_ENTRIES));
}

#[test]
fn reuse_requires_same_face_and_same_glyph_order() {
    let bytes = include_bytes!("../../../../pressjet-engine/fonts/Archivo_400Regular.ttf").as_slice();
    let face = Font::new(bytes.into(), 0).unwrap();
    let other = Font::new(bytes.into(), 0).unwrap();
    let map = GlyphRemapper::new_from_glyphs(&[1, 2]);
    let reversed = GlyphRemapper::new_from_glyphs(&[2, 1]);
    prepare(Some([4; 8]));
    let bbox = Rect::from_xywh(0., 0., 3., 4.).unwrap();
    render(|| remember(&face, &map, 3, bbox, b"subset"));
    render(|| {
        assert!(font(&face, &map).is_none());
        for i in 0..100 {
            compressed(&[i], || vec![i]);
        }
        remember(&face, &map, 3, bbox, b"subset");
    });
    render(|| {
        assert_eq!(font(&face.clone(), &map), Some((3, bbox, b"subset".to_vec())));
        assert!(font(&face, &reversed).is_none());
        assert!(font(&other, &map).is_none());
    });
}
