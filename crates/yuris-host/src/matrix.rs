//! Hashes of the drawing rows over seeded inputs.
//!
//! The rows were compared byte for byte with the original functions of every
//! build. The hashes hold those results without any of their data.

use super::*;

pub(crate) struct Random(pub(crate) u64);

impl Random {
    pub(crate) fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 32
    }

    pub(crate) fn range(&mut self, low: i64, high: i64) -> i64 {
        low + (self.next() % (high - low + 1) as u64) as i64
    }

    pub(crate) fn pick<T: Copy>(&mut self, values: &[T]) -> T {
        values[self.next() as usize % values.len()]
    }

    pub(crate) fn pixels(&mut self, (width, height): (i64, i64)) -> Pixels {
        Pixels::from_fn(width as u32, height as u32, |_, _| {
            Pixel(std::array::from_fn(|_| match self.next() % 4 {
                0 => self.pick(&[0, 1, 127, 128, 129, 254, 255]),
                _ => self.next() as u8,
            }))
        })
    }
}

/// FNV-1a.
pub(crate) struct Hash(pub(crate) u64);

impl Hash {
    pub(crate) fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    pub(crate) fn add(&mut self, pixels: &Pixels) {
        for &byte in pixels.as_raw() {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }

    fn add_bitmap(&mut self, bitmap: &Bitmap) {
        let mut bitmap = bitmap.clone();
        self.0 = self.0.wrapping_mul(3) ^ u64::from(bitmap.has_alpha());
        self.add(bitmap.pixels_mut().unwrap());
    }
}

const VERSIONS: [u32; 5] = [247, 290, 481, 500, 555];

pub(crate) fn check<const N: usize>(name: &str, actual: [u64; N], expected: [u64; N]) {
    let list = |values: [u64; N]| values.map(|value| format!("0x{value:016x}")).join(", ");
    assert_eq!(list(actual), list(expected), "{name}");
}

fn masked_rows(version: u32, marked: bool) -> u64 {
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let mut hash = Hash::new();
    let modes: Vec<_> = (0..=18).filter_map(Blend::from_mode).collect();
    for case in 0..1500 {
        let size = (random.range(1, 9), random.range(1, 3));
        let mut layer = Layer::default();
        if random.next().is_multiple_of(2) {
            layer.blend = random.pick(&modes);
        }
        layer.opacity = random.pick(&[256, 256, 256, 255, 200, 128, 1]);
        layer.transition.progress = random.pick(&[0, 1, 10, 118, 128, 229, 255, 256]);
        layer.transition.precision = match random.next() % 4 {
            0 => random.pick(&[0, 1, 2, -1, -2, -3, 99, 255, 256, 257, 512]),
            1 => random.range(-32768, 32767) as i16,
            _ => random.range(-300, 300) as i16,
        };
        if case % 10 == 0 {
            // A flat ramp, with a weight of 0, 1 or 2 everywhere.
            layer.opacity = 256;
            layer.transition.precision = 0;
            layer.transition.progress = random.pick(&[0, 1, 2]);
        }
        let source = Bitmap::with_native_alpha(random.pixels(size), marked);
        let mask = Bitmap::from(random.pixels(size));
        let mid = (version == 247 && marked && random.next().is_multiple_of(2))
            .then(|| Bitmap::from(random.pixels(size)));
        layer.dib_mask.enabled = mid.is_some();
        let mut out = random.pixels((size.0 + 2, size.1 + 1));
        let origin = (random.range(-2, 3), random.range(-1, 1));
        let clip = Rect::new(random.range(0, 1), 0, size.0 + 1, size.1 + 1);
        let clip = clip.intersect(Rect::new(0, 0, size.0 + 2, size.1 + 1));
        let state = (version, version == 247, mid.as_ref());
        transition::draw_transition(&layer, &source, &mask, state, &mut out, origin, clip).unwrap();
        hash.add(&out);
    }
    hash.0
}

#[test]
fn masked_rows_match_their_hashes() {
    let rows = |marked| VERSIONS.map(|version| masked_rows(version, marked));
    check(
        "plain masked",
        rows(false),
        [
            0x001e_28fa_f5bb_3355,
            0xe6c8_6262_80ce_e812,
            0x97c4_597f_6049_e242,
            0x97c4_597f_6049_e242,
            0x97c4_597f_6049_e242,
        ],
    );
    check(
        "marked masked",
        rows(true),
        [
            0x231d_8792_639d_7a1b,
            0x5ed1_e1d5_9ad9_6ba4,
            0x5ed1_e1d5_9ad9_6ba4,
            0x5ed1_e1d5_9ad9_6ba4,
            0x5ed1_e1d5_9ad9_6ba4,
        ],
    );
}

fn software_rows(version: u32, source_alpha: bool) -> u64 {
    let mut random = Random(0x6a09_e667_f3bc_c909);
    let mut hash = Hash::new();
    let modes: Vec<_> = (0..=18).filter_map(Blend::from_mode).collect();
    for _ in 0..3000 {
        let size = (random.range(1, 9), random.range(1, 4));
        let source = random.pixels(size);
        let mut out = random.pixels((size.0 + 2, size.1 + 1));
        let origin = (random.range(-1, 2), random.range(-1, 2));
        let clip = Rect::new(random.range(0, 1), 0, size.0 + 1, size.1 + 1);
        let row = SoftwareBlend {
            version,
            opacity: random.pick(&[256, 256, 255, 200, 128, 127, 1, 0]),
            blend: random.pick(&modes),
            source_alpha,
            target_alpha: random.next().is_multiple_of(2),
        };
        blit_native(&mut out, &source, origin, clip, row);
        hash.add(&out);
    }
    hash.0
}

#[test]
fn software_rows_match_their_hashes() {
    let rows = |alpha| VERSIONS.map(|version| software_rows(version, alpha));
    check(
        "plain rows",
        rows(false),
        [
            0x754c_15ac_ea4c_3640,
            0xd4bf_2574_b537_be9b,
            0x1252_15c3_bd7e_0b55,
            0xcaef_0af4_d3b5_c338,
            0x1252_15c3_bd7e_0b55,
        ],
    );
    check(
        "alpha rows",
        rows(true),
        [
            0xb94b_d8ce_4513_4de3,
            0x88e6_3f12_ac4b_c080,
            0x8d7a_a4e7_fc3c_a2c4,
            0xa56a_e3c1_fa3a_eaf6,
            0x8d7a_a4e7_fc3c_a2c4,
        ],
    );
}

// First-write tracing of both 500 builds, seed 0xbb67ae8584caa73b.
// The other 637 nearest inputs and all 800 linear inputs matched byte for byte.
const OUT_OF_BOUNDS_500: &[usize] = &[
    0, 3, 10, 16, 26, 30, 32, 33, 41, 42, 44, 56, 60, 71, 73, 75, 79, 81, 96, 115, 120, 128, 133,
    138, 139, 140, 152, 153, 164, 174, 183, 191, 197, 204, 216, 219, 222, 227, 228, 235, 239, 243,
    248, 252, 253, 254, 261, 267, 272, 274, 277, 280, 281, 286, 287, 291, 292, 294, 295, 300, 304,
    305, 322, 330, 335, 337, 342, 345, 350, 351, 356, 373, 377, 384, 388, 394, 413, 419, 421, 424,
    428, 442, 444, 447, 452, 453, 454, 461, 473, 477, 481, 483, 489, 496, 497, 510, 513, 515, 516,
    518, 524, 526, 529, 538, 540, 543, 554, 555, 556, 558, 564, 569, 572, 573, 575, 577, 580, 587,
    589, 591, 593, 597, 599, 603, 605, 618, 620, 623, 625, 630, 635, 636, 637, 642, 644, 655, 671,
    672, 676, 680, 688, 691, 700, 709, 713, 738, 739, 749, 753, 756, 757, 773, 775, 778, 779, 782,
    788, 789, 792, 793, 795, 796, 799,
];

fn rotations(version: u32, mode: i64) -> u64 {
    let mut random = Random(0xbb67_ae85_84ca_a73b);
    let mut hash = Hash::new();
    for index in 0..800 {
        let (width, height) = (random.range(1, 12), random.range(1, 12));
        let angle = match random.next() % 3 {
            0 => random.pick(&[0, 1, 89, 90, 91, 179, 180, 181, 270, 359, -37, -90, 720]),
            _ => random.range(-400, 400),
        };
        let marked = random.next().is_multiple_of(2);
        let source = Bitmap::with_native_alpha(random.pixels((width, height)), marked);
        let shape = match random.next() % 4 {
            0 => None,
            1 => Some((height, width)),
            2 => Some((width * height, 1)),
            _ => Some((width, height)),
        };
        let retained = shape.map(|size| {
            let marked = random.next().is_multiple_of(2);
            Bitmap::with_native_alpha(random.pixels(size), marked)
        });
        let output = if mode == 3 {
            source.rotated_bilinear(angle, version, retained.as_ref())
        } else {
            source.rotated_with_backing(mode, angle, version, retained.as_ref())
        };
        let output = output.unwrap();
        if version == 500 && mode == 1 && OUT_OF_BOUNDS_500.binary_search(&index).is_ok() {
            // The original clears past its logical bitmap on these inputs.
            // Check our own allocation invariant; do not assign a native hash.
            assert_eq!(
                output.size(),
                retained.as_ref().map_or((width, height), Bitmap::size)
            );
        } else {
            hash.add_bitmap(&output);
        }
    }
    hash.0
}

#[test]
fn rotations_match_their_hashes() {
    let rows = |mode| VERSIONS.map(|version| rotations(version, mode));
    check(
        "nearest",
        rows(1),
        [
            0x9920_da3f_ee56_d74b,
            0x64e9_b45a_35e4_5ace,
            0xa650_8c93_994f_086c,
            0x70f2_c20e_4b5b_a6e0,
            0xa650_8c93_994f_086c,
        ],
    );
    check(
        "linear index",
        rows(2),
        [
            0x6f67_ca40_0065_88a1,
            0x1b6b_6416_7b5a_6516,
            0xf002_8921_3324_dad9,
            0x0793_7924_e93f_d207,
            0xf002_8921_3324_dad9,
        ],
    );
    let rows = [290, 481, 500, 555].map(|version| rotations(version, 3));
    check(
        "bilinear",
        rows,
        [
            0xdede_7524_8e01_b0d6,
            0x7e39_8b32_41af_a806,
            0x7e39_8b32_41af_a806,
            0x7e39_8b32_41af_a806,
        ],
    );
    let source = Bitmap::solid(2, 2, [1, 2, 3, 4]).unwrap();
    assert!(source.rotated_bilinear(1, 247, None).is_err());
}

/// Narrow images near a quarter turn clear far past their own rows.
#[test]
fn rotations_of_narrow_images_match_their_hashes() {
    let rows = |mode| {
        VERSIONS.map(|version| {
            let mut random = Random(0x3c6e_f372_fe94_f82b);
            let mut hash = Hash::new();
            for angle in [1, 88, 89, 91, 92, 178, 181, 268, 269, 271, 272, 359] {
                for size in [(1, 60), (3, 50), (60, 1), (50, 3)] {
                    let source = Bitmap::with_native_alpha(random.pixels(size), true);
                    let retained = Bitmap::with_native_alpha(random.pixels(size), true);
                    let output = source.rotated_with_backing(mode, angle, version, Some(&retained));
                    let output = output.unwrap();
                    if version == 500 && mode == 1 {
                        // The original can write out of bounds in this group.
                        // Only assert our own allocation invariant here.
                        assert_eq!(output.size(), size);
                    } else {
                        hash.add_bitmap(&output);
                    }
                }
            }
            hash.0
        })
    };
    let nearest = rows(1);
    check(
        "narrow nearest",
        [nearest[0], nearest[1], nearest[2], nearest[4]],
        [
            0x7bbd_b0da_c52a_ae5e,
            0xbcdc_a898_51a8_c2c6,
            0xf41d_f574_9378_9504,
            0xf41d_f574_9378_9504,
        ],
    );
    check(
        "narrow linear index",
        rows(2),
        [
            0xeb2c_d611_0423_89a6,
            0xeb2c_d611_0423_89a6,
            0x8800_3f9f_dfe8_4478,
            0x8800_3f9f_dfe8_4478,
            0x8800_3f9f_dfe8_4478,
        ],
    );
}

fn resizes(version: u32, filter: usize) -> u64 {
    let mut random = Random(0xa54f_f53a_5f1d_36f1);
    let mut hash = Hash::new();
    for _ in 0..600 {
        let size = (random.range(1, 9), random.range(1, 9));
        let marked = random.next().is_multiple_of(2);
        let source = Bitmap::with_native_alpha(random.pixels(size), marked);
        // Within the image and reducing, as the box filters need.
        let mut axis = |source: i64| {
            let start = random.range(0, source - 1);
            // The interpolating filter reads zeros past the last pixel.
            let end = random.range(start, source - i64::from(filter != 1));
            let length = if filter < 2 {
                random.range(1, 14)
            } else {
                random.range(1, source)
            };
            [start, end, length].map(|value| (value * 100) as i32)
        };
        let axes = ResizeAxes {
            x: axis(size.0),
            y: axis(size.1),
        };
        let output = match filter {
            0 => source.resized_nearest(axes, version),
            1 => source.resized_legacy(axes, version, ResizePass::Scalar),
            2 => source.resampled(axes, ResizeFilter::Size2Alt, version),
            3 => source.resampled(axes, ResizeFilter::Size3, version),
            4 => source.resampled(axes, ResizeFilter::Size3Alt, version),
            _ => source.resampled(axes, ResizeFilter::Unwritten, version),
        };
        hash.add_bitmap(&output.unwrap());
    }
    hash.0
}

#[test]
fn early_resizes_match_their_hashes() {
    let rows = |filter| [247, 290].map(|version| resizes(version, filter));
    check(
        "SIZE",
        rows(0),
        [0x85c9_23a8_5adf_d200, 0x7c8d_a971_9a8f_fc31],
    );
    check(
        "SIZE2",
        rows(1),
        [0xed3b_1a49_7e23_2b94, 0x1378_5743_93be_4860],
    );
    let rows = [2, 3, 4, 5].map(|filter| resizes(247, filter));
    check(
        "247 filters",
        rows,
        [
            0xe099_5afc_90fc_275c,
            0x6b1b_362c_cab9_e109,
            0x25e7_7335_d722_5a8f,
            0xda01_26c9_0ef3_b6c0,
        ],
    );
}

fn merges(version: u32, marked: bool) -> u64 {
    let mut random = Random(0x510e_527f_ade6_82d1);
    let mut hash = Hash::new();
    let modes: Vec<_> = (0..=18).filter_map(Blend::from_mode).collect();
    for _ in 0..2000 {
        let size = (random.range(1, 9), random.range(1, 5));
        let source = Bitmap::with_native_alpha(random.pixels(size), marked);
        let size = (random.range(1, 9), random.range(1, 5));
        let mut target = random.pixels(size);
        let target_marked = random.next().is_multiple_of(2);
        if !target_marked {
            target.pixels_mut().for_each(|pixel| pixel[3] = 255);
        }
        let mut target = Bitmap::with_native_alpha(target, target_marked);
        let position = (random.range(-4, 5), random.range(-2, 3));
        let opacity = random.pick(&[256, 256, 255, 128, 1]);
        let target_opacity = match random.next() % 4 {
            0 => Some(random.pick(&[256, 255, 128, 1])),
            _ => None,
        };
        let blend = random.pick(&modes);
        merge_native(
            &mut target,
            &source,
            position,
            opacity,
            target_opacity,
            version,
            blend,
        )
        .unwrap();
        hash.add_bitmap(&target);
    }
    hash.0
}

#[test]
fn merges_match_their_hashes() {
    let rows = |marked| VERSIONS.map(|version| merges(version, marked));
    check(
        "plain merges",
        rows(false),
        [
            0xb594_2f37_2c4d_eff0,
            0xb55a_58d5_ab34_15b2,
            0x7ad4_3b28_140a_6ca1,
            0xb55a_58d5_ab34_15b2,
            0x7ad4_3b28_140a_6ca1,
        ],
    );
    check(
        "marked merges",
        rows(true),
        [
            0xffd1_e324_1f4b_7b4e,
            0xb55a_58d5_ab34_15b2,
            0x7ad4_3b28_140a_6ca1,
            0xb55a_58d5_ab34_15b2,
            0x7ad4_3b28_140a_6ca1,
        ],
    );
}

fn cropped_effects(version: u32) -> u64 {
    let mut random = Random(0x9b05_688c_2b3e_6c1f);
    let mut hash = Hash::new();
    for _ in 0..600 {
        let size = (random.range(1, 9), random.range(1, 6));
        let marked = random.next().is_multiple_of(2);
        let source = Bitmap::with_native_alpha(random.pixels(size), marked);
        let (left, top) = (random.range(0, size.0 - 1), random.range(0, size.1 - 1));
        let (width, height) = (
            random.range(1, size.0 - left),
            random.range(1, size.1 - top),
        );
        let mut level = || random.range(0, 256) as u16;
        let effect = match level() % 3 {
            0 => PixelEffect::Saido(level()),
            1 => PixelEffect::Meido([0; 3].map(|_| level().min(255) as u8)),
            _ => PixelEffect::Akarusa(level()),
        };
        let area = Rect::new(left, top, width, height);
        let output = source.apply_native_pixel_effect(area, effect, version, true);
        hash.add_bitmap(&output.unwrap());
    }
    hash.0
}

#[test]
fn cropped_effects_match_their_hashes() {
    check(
        "cropped effects",
        VERSIONS.map(cropped_effects),
        [
            0xa612_1804_d68f_86ae,
            0xd61e_0350_5805_39d9,
            0xd61e_0350_5805_39d9,
            0xd61e_0350_5805_39d9,
            0xd61e_0350_5805_39d9,
        ],
    );
}
