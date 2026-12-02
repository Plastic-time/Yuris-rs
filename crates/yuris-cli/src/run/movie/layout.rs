use yuris_core::vm::{MovieBackend, MovieRect};

pub(in crate::run) fn window_gates(
    version: u32,
    method: u8,
    play: bool,
    mci_active: bool,
) -> (bool, bool) {
    // 247: 0x42b529; 290 DS: 0x43c729; 500: 0x445905/0x445bb7.
    // 481/555 have independent movie geometry updates and no old method gate.
    let fullscreen = match version {
        247 => method == 1 && !play,
        290 | 500 => method == 0 || !play,
        _ => true,
    };
    // 500 WM_SIZE at 0x4499da..0x449a4b restores the original client size.
    let resize = version != 500 || !(method == 0 && mci_active || method == 1 && play);
    (fullscreen, resize)
}

pub(in crate::run) fn setting(bytes: Option<&[u8]>) -> u8 {
    let Some(bytes) = bytes else { return 1 };
    let mut value = [0; 4];
    if let Some(tail) = bytes.get(28..) {
        let n = tail.len().min(4);
        value[..n].copy_from_slice(&tail[..n]);
    }
    match u32::from_le_bytes(value) {
        0 => 1,
        1 => 2,
        2 => 3,
        3 => 0,
        _ => 1,
    }
}

#[derive(Clone, Copy)]
pub(in crate::run) struct Layout {
    pub version: u32,
    pub backend: MovieBackend,
    pub rect: MovieRect,
    pub game: (i32, i32),
    pub logical: (u32, u32),
    pub setting: u8,
    pub initial_client: (i32, i32),
    pub initial_fit: bool,
}
impl Layout {
    pub fn rect(self, mut client: (i32, i32), mut fit: bool) -> MovieRect {
        // 481 at 0x45d3f8 moves its boolean MCI active value as a window;
        // it does not issue the destination PUT added by 555 at 0x572eac.
        if self.version == 481 && self.backend == MovieBackend::Mci {
            client = self.initial_client;
            fit = self.initial_fit;
        }
        let mci_fit = self.version >= 481 && self.backend == MovieBackend::Mci && self.setting == 2;
        let aspect = if mci_fit {
            (self.game.0 as u32, self.game.1 as u32)
        } else {
            self.logical
        };
        let port = if fit || mci_fit {
            yuris_desktop::Viewport::fit(aspect, client)
        } else {
            Some(yuris_desktop::Viewport {
                x: 0,
                y: 0,
                width: client.0,
                height: client.1,
            })
        };
        let port = port.unwrap_or(yuris_desktop::Viewport {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        });
        placement(
            self.version,
            self.backend,
            self.rect,
            self.game,
            MovieRect {
                x: port.x,
                y: port.y,
                width: port.width,
                height: port.height,
            },
            client != self.initial_client,
        )
    }
}

/// Stretch to the native command rectangle; the stream's pixel aspect ratio
/// does not change VMR-7's measured aspect mode 0.
pub(in crate::run) fn placement(
    version: u32,
    backend: MovieBackend,
    rect: MovieRect,
    game: (i32, i32),
    viewport: MovieRect,
    resized: bool,
) -> MovieRect {
    if version < 481 {
        return rect;
    }
    let extent = |value: i32, physical: i32, logical: i32| {
        if logical == 0 && version != 500 {
            value
        } else {
            value
                .wrapping_mul(physical)
                .checked_div(logical)
                .unwrap_or(i32::MIN)
        }
    };
    let position = |value: i32, physical: i32, logical: i32, offset: i32| {
        if backend == MovieBackend::DirectShow && (version >= 555 || resized && version == 481) {
            let ratio = if logical == 0 {
                1.0
            } else {
                f64::from(physical) / f64::from(logical)
            };
            let n = (f64::from(value) * ratio + f64::from(offset)).trunc();
            if n < f64::from(i32::MIN) || n > f64::from(i32::MAX) {
                i32::MIN
            } else {
                n as i32
            }
        } else {
            offset.wrapping_add(value)
        }
    };
    MovieRect {
        x: position(rect.x, viewport.width, game.0, viewport.x),
        y: position(rect.y, viewport.height, game.1, viewport.y),
        width: extent(rect.width, viewport.width, game.0),
        height: extent(rect.height, viewport.height, game.1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn v247_window_gates_follow_method_and_play() {
        assert_eq!(window_gates(247, 1, false, false), (true, true));
        assert_eq!(window_gates(247, 1, true, false), (false, true));
        assert_eq!(window_gates(247, 0, false, true), (false, true));
        assert_eq!(window_gates(247, 2, false, false), (false, true));
    }
    #[test]
    fn v290_window_gates_only_block_fullscreen_during_directshow_play() {
        assert_eq!(window_gates(290, 1, false, false), (true, true));
        assert_eq!(window_gates(290, 1, true, false), (false, true));
        assert_eq!(window_gates(290, 0, true, true), (true, true));
    }
    #[test]
    fn v481_window_gates_do_not_read_movie_state() {
        for method in [0, 1] {
            for play in [false, true] {
                for active in [false, true] {
                    assert_eq!(window_gates(481, method, play, active), (true, true));
                }
            }
        }
    }
    #[test]
    fn v500_window_gates_distinguish_play_from_retained_mci_activity() {
        assert_eq!(window_gates(500, 1, false, false), (true, true));
        assert_eq!(window_gates(500, 1, true, false), (false, false));
        assert_eq!(window_gates(500, 0, false, true), (true, false));
        assert_eq!(window_gates(500, 0, true, false), (true, true));
        assert_eq!(window_gates(500, 1, false, true), (true, true));
    }
    #[test]
    fn v555_window_gates_do_not_read_movie_state() {
        for method in [0, 1] {
            for play in [false, true] {
                for active in [false, true] {
                    assert_eq!(window_gates(555, method, play, active), (true, true));
                }
            }
        }
    }
    #[test]
    fn mci_layout_two_fits_the_game_aspect_and_keeps_481_destination_unchanged() {
        for version in [481, 500, 555] {
            let layout = Layout {
                version,
                backend: MovieBackend::Mci,
                rect: MovieRect {
                    x: 10,
                    y: -5,
                    width: 800,
                    height: 600,
                },
                game: (800, 600),
                logical: (1600, 900),
                setting: 2,
                initial_client: (1600, 900),
                initial_fit: false,
            };
            let first = layout.rect((1600, 900), false);
            assert_eq!(
                first,
                MovieRect {
                    x: 210,
                    y: -5,
                    width: 1200,
                    height: 900
                }
            );
            let resized = layout.rect((1000, 1000), false);
            assert_eq!(
                resized,
                if version == 481 {
                    first
                } else {
                    MovieRect {
                        x: 10,
                        y: 120,
                        width: 1000,
                        height: 750,
                    }
                }
            );
        }
        let mut bytes = vec![0; 32];
        for (value, expected) in [(0u32, 1), (1, 2), (2, 3), (3, 0), (99, 1)] {
            bytes[28..].copy_from_slice(&value.to_le_bytes());
            assert_eq!(setting(Some(&bytes)), expected);
        }
        assert_eq!(setting(None), 1);
        assert_eq!(setting(Some(&[])), 1);
    }
    #[test]
    fn five_movie_layouts_keep_initial_resize_and_backend_differences() {
        let rect = MovieRect {
            x: 21,
            y: -11,
            width: 640,
            height: 480,
        };
        let port = MovieRect {
            x: 19,
            y: 31,
            width: 1200,
            height: 900,
        };
        for (version, initial_x, initial_y, resize_x, resize_y, width) in [
            (247, 21, -11, 21, -11, 640),
            (290, 21, -11, 21, -11, 640),
            (481, 40, 20, 50, 14, 960),
            (500, 40, 20, 40, 20, 960),
            (555, 50, 14, 50, 14, 960),
        ] {
            let initial = placement(
                version,
                MovieBackend::DirectShow,
                rect,
                (800, 600),
                port,
                false,
            );
            let resized = placement(
                version,
                MovieBackend::DirectShow,
                rect,
                (800, 600),
                port,
                true,
            );
            assert_eq!(
                (initial.x, initial.y, initial.width),
                (initial_x, initial_y, width)
            );
            assert_eq!((resized.x, resized.y), (resize_x, resize_y));
            let mci = placement(version, MovieBackend::Mci, rect, (800, 600), port, false);
            assert_eq!(
                (mci.x, mci.y),
                if version < 481 { (21, -11) } else { (40, 20) }
            );
        }
    }
    #[test]
    fn movie_extents_keep_low_word_multiply_and_signed_division() {
        let rect = MovieRect {
            x: -1,
            y: -1,
            width: i32::MAX,
            height: -3,
        };
        let port = MovieRect {
            x: 0,
            y: 0,
            width: 3,
            height: 3,
        };
        for version in [481, 500, 555] {
            let result = placement(version, MovieBackend::DirectShow, rect, (2, 2), port, false);
            assert_eq!((result.width, result.height), (1073741822, -4));
        }
        let result = placement(555, MovieBackend::DirectShow, rect, (0, 0), port, false);
        assert_eq!(result, rect);
    }
}
