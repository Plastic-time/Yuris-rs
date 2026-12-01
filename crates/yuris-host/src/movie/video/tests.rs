use super::*;

fn sequence(height: u32) -> Sequence {
    Sequence {
        width: 16,
        height,
        aspect: 1,
        rate: 3,
        intra: INTRA_MATRIX,
        non_intra: [16; 64],
    }
}

fn picture(kind: u8, full: bool) -> Picture {
    Picture {
        temporal: 0,
        kind,
        full: [full; 2],
        residual: [0; 2],
    }
}

#[test]
fn motion_uses_coded_padding_below_the_visible_rectangle() {
    let sequence = sequence(9);
    let picture = picture(2, false);
    let mut source = sequence.frame(&picture, 0).unwrap();
    for (index, value) in source.y.iter_mut().enumerate() {
        *value = (index / 16) as u8;
    }
    let mut output = sequence.frame(&picture, 0).unwrap();
    let state = SliceState {
        quant: 1,
        dc: [128; 3],
        motion: [[0, 8], [0; 2]],
        directions: 8,
    };
    predict(&mut output, 0, &picture, &state, None, Some(&source)).unwrap();
    assert_eq!(output.y[8 * 16], 12);
    assert_eq!(output.y[15 * 16], 15);
}

#[test]
fn half_pel_full_pel_and_b_prediction_round_independently() {
    let sequence = sequence(16);
    for full in [false, true] {
        for mv in [[1, 0], [0, 1], [1, 1], [-1, -1], [25, -25]] {
            for directions in [8, 4, 12] {
                let picture = picture(3, full);
                let mut past = sequence.frame(&picture, 0).unwrap();
                let mut future = sequence.frame(&picture, 0).unwrap();
                for (frame, base) in [(&mut past, 20), (&mut future, 90)] {
                    for (i, v) in frame.y.iter_mut().enumerate() {
                        *v = base + ((i / 16) * 3 + (i % 16) * 5) as u8;
                    }
                    for (i, v) in frame.cb.iter_mut().enumerate() {
                        *v = base + (i / 8 + (i % 8) * 2) as u8;
                    }
                    for (i, v) in frame.cr.iter_mut().enumerate() {
                        *v = base + ((i / 8) * 2 + i % 8) as u8;
                    }
                }
                let mut output = sequence.frame(&picture, 0).unwrap();
                let state = SliceState {
                    quant: 1,
                    dc: [128; 3],
                    motion: [mv; 2],
                    directions,
                };
                predict(&mut output, 0, &picture, &state, Some(&past), Some(&future)).unwrap();
                for (plane, stride) in [(&output.y, 16), (&output.cb, 8), (&output.cr, 8)] {
                    let component = if stride == 16 {
                        0
                    } else if std::ptr::eq(plane, &output.cb) {
                        1
                    } else {
                        2
                    };
                    let scale = if full { 2 } else { 1 };
                    let displacement = if component == 0 {
                        mv.map(|v| v * scale)
                    } else {
                        mv.map(|v| v * scale / 2)
                    };
                    let at = |base: f64, x: i32, y: i32| {
                        let x = f64::from(x.clamp(0, stride as i32 - 1));
                        let y = f64::from(y.clamp(0, stride as i32 - 1));
                        base + match component {
                            0 => y * 3.0 + x * 5.0,
                            1 => y + x * 2.0,
                            _ => y * 2.0 + x,
                        }
                    };
                    for y in 0..stride {
                        for x in 0..stride {
                            let px = x as i32 + displacement[0].div_euclid(2);
                            let py = y as i32 + displacement[1].div_euclid(2);
                            let sx = displacement[0].rem_euclid(2);
                            let sy = displacement[1].rem_euclid(2);
                            let sample = |base| {
                                let mut sum = 0.0;
                                for dy in 0..=sy {
                                    for dx in 0..=sx {
                                        sum += at(base, px + dx, py + dy);
                                    }
                                }
                                (sum / f64::from((sx + 1) * (sy + 1)) + 0.5).floor()
                            };
                            let expected = match directions {
                                8 => sample(20.0),
                                4 => sample(90.0),
                                _ => ((sample(20.0) + sample(90.0)) / 2.0 + 0.5).floor(),
                            };
                            assert_eq!(plane[y * stride + x], expected as u8);
                        }
                    }
                }
            }
        }
    }
}
