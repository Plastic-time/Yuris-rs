use super::*;
#[path = "../../tests/support/ymv.rs"]
mod support;
use support::{jpeg, movie};

fn fixture() -> Vec<u8> {
    movie(
        1,
        &[
            (jpeg((9, 3), &[33, 97, 171]), jpeg((9, 3), &[37])),
            (jpeg((9, 3), &[203, 51, 87]), jpeg((9, 3), &[219])),
        ],
    )
}

#[test]
fn tables_select_both_planes_and_restart_the_sixteen_byte_key() {
    let mut input = Ymv::new(fixture()).unwrap();
    assert_eq!(
        input.info(),
        YmvInfo {
            frames: 2,
            width: 9,
            height: 3,
            fps: 31
        }
    );
    for (frame, expected) in [(1, [203, 51, 87, 219]), (0, [33, 97, 171, 37])] {
        assert_eq!(input.frame_size(frame).unwrap(), (9, 3));
        let bitmap = input.frame(frame, 555).unwrap();
        assert!(bitmap.has_alpha());
        let Bitmap::Image { pixels, .. } = bitmap else {
            panic!("no image")
        };
        assert!(pixels.pixels().all(|pixel| pixel.0 == expected));
    }
    assert!(input.frame(2, 555).is_err());
    assert!(input.frame_size(usize::MAX).is_err());
}

#[test]
fn alpha_mode_has_independent_decode_and_native_flag_tests() {
    for (mode, flag, alpha) in [
        (0, false, 255),
        (1, true, 37),
        (2, false, 37),
        (u32::MAX, false, 37),
    ] {
        let mut input = Ymv::new(movie(
            mode,
            &[(jpeg((9, 3), &[33, 97, 171]), jpeg((9, 3), &[37]))],
        ))
        .unwrap();
        let bitmap = input.frame(0, 481).unwrap();
        assert_eq!(bitmap.has_alpha(), flag);
        let Bitmap::Image { pixels, .. } = bitmap else {
            panic!("no image")
        };
        assert!(pixels.pixels().all(|pixel| pixel.0 == [33, 97, 171, alpha]));
    }
    let mut no_mask = Ymv::new(movie(0, &[(jpeg((9, 3), &[73]), vec![])])).unwrap();
    let Bitmap::Image { pixels, .. } = no_mask.frame(0, 500).unwrap() else {
        panic!("no image")
    };
    assert!(pixels.pixels().all(|pixel| pixel.0 == [73, 73, 73, 255]));
}

#[test]
fn frame_dimensions_come_from_jpeg_and_bad_masks_fail_safely() {
    let mut input = Ymv::new(movie(1, &[(jpeg((7, 5), &[73]), jpeg((7, 5), &[181]))])).unwrap();
    assert_eq!((input.info().width, input.info().height), (9, 3));
    assert_eq!(input.frame_size(0).unwrap(), (7, 5));
    assert_eq!(input.frame(0, 555).unwrap().size(), (7, 5));
    let mut input = Ymv::new(movie(1, &[(jpeg((7, 5), &[73]), jpeg((6, 5), &[181]))])).unwrap();
    assert!(input.frame(0, 555).is_err());
    let mut input = Ymv::new(movie(
        1,
        &[(jpeg((7, 5), &[73]), jpeg((7, 5), &[17, 31, 53]))],
    ))
    .unwrap();
    for version in [481, 500, 555] {
        assert!(
            input.frame(0, version).is_err(),
            "RGB alpha must fail in {version}"
        );
    }
}

#[test]
fn cache_holds_one_frame_and_clones_share_encoded_storage() {
    let bytes = fixture();
    let encoded = bytes.capacity();
    let mut input = Ymv::new(bytes).unwrap();
    assert_eq!(input.retained_bytes(), encoded);
    let a = input.frame(0, 555).unwrap();
    let b = input.frame(0, 555).unwrap();
    let (Bitmap::Image { pixels: a, .. }, Bitmap::Image { pixels: b, .. }) = (a, b) else {
        panic!("no image")
    };
    assert!(Arc::ptr_eq(&a, &b));
    let clone = input.clone();
    assert!(Arc::ptr_eq(&clone.source, &input.source));
    input.frame(1, 555).unwrap();
    assert_eq!(input.retained_bytes(), encoded + 9 * 3 * 4);
    input.frame(0, 481).unwrap();
    assert_eq!(input.retained_bytes(), encoded + 9 * 3 * 4);
}

#[test]
fn cache_key_includes_the_decode_version_for_overflowing_alpha() {
    let mut alpha = jpeg((8, 8), &[192]);
    // DC 512 times quantizer 8 is the independently checked overflow case:
    // the scalar output is 0 and the packed native output is 255.
    assert_eq!(&alpha[2..8], &[255, 219, 0, 67, 0, 1]);
    alpha[7] = 8;
    let mut input = Ymv::new(movie(1, &[(jpeg((8, 8), &[33, 97, 171]), alpha)])).unwrap();
    for (version, expected) in [(247, 0), (481, 255), (500, 255), (555, 255), (247, 0)] {
        let Bitmap::Image { pixels, .. } = input.frame(0, version).unwrap() else {
            panic!("no image")
        };
        assert!(
            pixels
                .pixels()
                .all(|pixel| pixel.0 == [33, 97, 171, expected]),
            "{version} reused another decoder's alpha"
        );
    }
}

#[test]
fn scene_budget_counts_shared_encoded_sources_and_cached_pixels_once() {
    let mut source = Ymv::new(fixture()).unwrap();
    let encoded = source.retained_bytes();
    let bitmap = source.frame(0, 555).unwrap();
    let mut scene = crate::Scene::default();
    for name in ["a", "b"] {
        let layer = scene.get_mut(name, 0, true).unwrap().unwrap();
        layer.bitmap = Some(bitmap.clone());
        layer.ymv = Some(source.clone());
    }
    assert_eq!(scene.bitmap_bytes(), encoded + 9 * 3 * 4);
    scene.get_mut("b", 0, false).unwrap().unwrap().ymv = Some(Ymv::new(fixture()).unwrap());
    assert_eq!(scene.bitmap_bytes(), 2 * encoded + 9 * 3 * 4);
    scene.remove("a", None);
    assert_eq!(scene.bitmap_bytes(), encoded + 9 * 3 * 4);
    scene.remove("b", None);
    assert_eq!(scene.bitmap_bytes(), 0);
}

#[test]
fn native_unused_header_fields_do_not_restrict_accepted_sources() {
    let mut bytes = fixture();
    bytes[4..8].copy_from_slice(&991u32.to_le_bytes());
    bytes[24..28].copy_from_slice(&(-17i32).to_le_bytes());
    bytes[28..32].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(Ymv::new(bytes).unwrap().info().fps, -17);
}

#[test]
fn frame_tables_allow_aliases_and_unreferenced_trailing_bytes() {
    let mut bytes = fixture();
    for (from, to) in [(32, 36), (40, 44), (48, 52)] {
        let word = bytes[from..from + 4].to_vec();
        bytes[to..to + 4].copy_from_slice(&word);
    }
    bytes.extend([19, 37, 73]);
    let mut input = Ymv::new(bytes).unwrap();
    let a = input.frame(0, 555).unwrap();
    let b = input.frame(1, 555).unwrap();
    let (Bitmap::Image { pixels: a, .. }, Bitmap::Image { pixels: b, .. }) = (a, b) else {
        panic!("no image")
    };
    assert_eq!(a, b);
}

#[test]
fn long_animation_storage_does_not_grow_with_decoded_frame_count() {
    let frames = vec![(jpeg((9, 3), &[17, 53, 109]), jpeg((9, 3), &[173])); 499];
    let mut input = Ymv::new(movie(1, &frames)).unwrap();
    let encoded = input.retained_bytes();
    for frame in 0..499 {
        input.frame(frame, 555).unwrap();
        assert_eq!(input.retained_bytes(), encoded + 9 * 3 * 4);
    }
}

#[test]
fn damaged_jpeg_planes_return_errors_without_panicking() {
    for color in [
        vec![0, 0],
        vec![255, 216],
        vec![255, 216, 255, 219, 0, 1],
        vec![255, 216, 255, 192, 0, 0],
    ] {
        let mut input = Ymv::new(movie(0, &[(color, vec![])])).unwrap();
        assert!(input.frame_size(0).is_err());
        assert!(input.frame(0, 555).is_err());
    }
    let mut state = 0x1357_2468u32;
    let base = fixture();
    for _ in 0..3000 {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        let mut bytes = base.clone();
        let index = state as usize % bytes.len();
        bytes[index] ^= 1 << ((state >> 24) & 7);
        if let Ok(mut input) = Ymv::new(bytes) {
            let _ = input.frame_size(0);
            let _ = input.frame(0, 555);
        }
    }
}

#[test]
fn malformed_tables_and_plane_sizes_fail_before_decoding_or_allocating() {
    for length in [MAX_FILE_BYTES, MAX_FILE_BYTES + 1] {
        let mut bytes = fixture();
        bytes.resize(length, 0);
        assert_eq!(Ymv::new(bytes).is_ok(), length == MAX_FILE_BYTES);
    }
    let base = fixture();
    for end in 0..56 {
        assert!(Ymv::new(base[..end].to_vec()).is_err(), "truncated {end}");
    }
    for (offset, values) in [
        (8, vec![0, u32::MAX, 0x7fff_ffff]),
        (16, vec![0, 8193, u32::MAX]),
        (20, vec![0, 8193, u32::MAX]),
        (32, vec![0, 55, u32::MAX]),
        (36, vec![0, 55, u32::MAX]),
        (40, vec![0, 1, u32::MAX]),
        (44, vec![0, 1, u32::MAX]),
        (48, vec![0, 1, u32::MAX]),
        (52, vec![0, 1, u32::MAX]),
    ] {
        for value in values {
            let mut bytes = base.clone();
            bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            assert!(Ymv::new(bytes).is_err(), "field {offset} = {value}");
        }
    }
    let mut bytes = base.clone();
    bytes[0] ^= 1;
    assert!(Ymv::new(bytes).is_err());
    let mut bytes = base.clone();
    bytes.truncate(base.len() - 1);
    assert!(Ymv::new(bytes).is_err());
    let mut bytes = base;
    bytes[16..20].copy_from_slice(&8192u32.to_le_bytes());
    bytes[20..24].copy_from_slice(&8192u32.to_le_bytes());
    assert!(Ymv::new(bytes).is_err());
}
