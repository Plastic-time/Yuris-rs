use super::*;

#[test]
fn upsampling_preserves_visible_edges_odd_widths_and_rounding() {
    for width in 1..=17usize {
        for height in 1..=5usize {
            let stride = width + 3;
            let mut samples = vec![255; stride * height];
            for y in 0..height {
                for x in 0..width {
                    samples[y * stride + x] = ((x * 71 + y * 113) & 255) as u8;
                }
            }
            let plane = Plane {
                samples: &samples,
                width,
                height,
                stride,
                h: 1,
                v: 1,
            };
            for horizontal in [1, 2, 4] {
                for vertical in [1, 2, 4] {
                    for output_width in [width * horizontal, width * horizontal - horizontal + 1] {
                        for y in 0..height * vertical {
                            let mut actual = vec![0; output_width];
                            expand_row(
                                &plane,
                                [horizontal, vertical],
                                y,
                                |x, value| actual[x] = value,
                                output_width,
                            );
                            let sample = |x: usize, y: usize| {
                                u16::from(samples[y.min(height - 1) * stride + x])
                            };
                            for (x, &value) in actual.iter().enumerate() {
                                let row = y / vertical;
                                let column = x / horizontal;
                                let expected = if horizontal != 2 || width <= 2 || vertical > 2 {
                                    sample(column, row)
                                } else {
                                    let even = x.is_multiple_of(2);
                                    let side = if even {
                                        column.saturating_sub(1)
                                    } else {
                                        (column + 1).min(width - 1)
                                    };
                                    if vertical == 1 {
                                        (3 * sample(column, row)
                                            + sample(side, row)
                                            + if even { 1 } else { 2 })
                                            >> 2
                                    } else {
                                        let far = if y.is_multiple_of(2) {
                                            row.saturating_sub(1)
                                        } else {
                                            row + 1
                                        };
                                        let center = 3 * sample(column, row) + sample(column, far);
                                        let edge = 3 * sample(side, row) + sample(side, far);
                                        (3 * center + edge + if even { 8 } else { 7 }) >> 4
                                    }
                                };
                                assert_eq!(
                                    u16::from(value),
                                    expected,
                                    "{width}x{height}, expansion {horizontal}x{vertical}, ({x},{y})"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn grayscale_plane_matches_rgba_for_scan_types_restarts_and_versioned_overflow() {
    for bytes in [
        restarted_jpeg(false),
        restarted_jpeg(true),
        bytes(WIDE),
        bytes(EXTREME),
    ] {
        for version in [None, Some(247), Some(290), Some(481), Some(500), Some(555)] {
            let gray = decode_gray(&bytes, version).unwrap();
            let rgba = decode(&bytes, version).unwrap();
            assert_eq!(gray.dimensions(), rgba.dimensions());
            for (gray, rgba) in gray.pixels().zip(rgba.pixels()) {
                assert_eq!(rgba.0, [gray[0], gray[0], gray[0], 255]);
            }
        }
    }
}
