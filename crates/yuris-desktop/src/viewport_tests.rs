use super::Viewport;

#[test]
fn configured_viewports_match_native_positive_dimension_cases() {
    // Recorded 555 calculator outputs, in file-setting order. The last bool
    // represents a maximized window, which always selects containment.
    let cases = [
        (
            (1280, 720),
            (1920, 1200),
            (2560, 1440),
            false,
            [[1920, 1080], [2133, 1200], [1920, 1200], [1280, 720]],
        ),
        (
            (1280, 720),
            (1920, 900),
            (2560, 1440),
            false,
            [[1600, 900], [1920, 1080], [1920, 900], [1280, 720]],
        ),
        (
            (1280, 720),
            (1920, 1080),
            (2560, 1440),
            false,
            [[1920, 1080], [1920, 1080], [1920, 1080], [1280, 720]],
        ),
        (
            (1280, 720),
            (800, 600),
            (2560, 1440),
            false,
            [[800, 450], [1066, 600], [800, 600], [1280, 720]],
        ),
        (
            (1365, 767),
            (1921, 1081),
            (2560, 1440),
            false,
            [[1921, 1079], [1923, 1081], [1921, 1081], [1365, 767]],
        ),
        (
            (1280, 720),
            (1920, 1200),
            (1600, 900),
            false,
            [[1600, 900], [2133, 1200], [1600, 900], [1280, 720]],
        ),
        (
            (1280, 720),
            (1920, 1200),
            (2560, 1440),
            true,
            [[1920, 1080]; 4],
        ),
        (
            (3840, 2160),
            (1920, 1080),
            (1920, 1080),
            false,
            [[1920, 1080]; 4],
        ),
    ];
    for (logical, client, limit, maximized, expected) in cases {
        for (setting, [width, height]) in expected.into_iter().enumerate() {
            let mode = if maximized { 1 } else { [1, 2, 3, 0][setting] };
            let actual = Viewport::scaled(logical, client, limit, mode).unwrap();
            assert_eq!(
                [actual.width, actual.height],
                [width, height],
                "{logical:?} {client:?} setting {setting}"
            );
            assert_eq!(
                (actual.x, actual.y),
                ((client.0 - width) / 2, (client.1 - height) / 2)
            );
        }
    }
}

#[test]
fn configured_viewports_reject_empty_drawable_areas() {
    for mode in 0..4 {
        assert!(Viewport::scaled((0, 720), (1920, 1080), (1920, 1080), mode).is_none());
        assert!(Viewport::scaled((1280, 0), (1920, 1080), (1920, 1080), mode).is_none());
        for size in [(0, 1080), (1920, 0), (-1, 1080), (1920, -1)] {
            assert!(Viewport::scaled((1280, 720), size, (1920, 1080), mode).is_none());
            assert!(Viewport::scaled((1280, 720), (1920, 1080), size, mode).is_none());
        }
    }
}
