use yuris_core::vm::{MovieBackend, MovieRect};

/// Explicit provisional renderer policy: stretch the movie to its native
/// command rectangle without applying the stream's sample aspect ratio.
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
