use super::*;

#[test]
fn yscfg_scale_modes_reach_the_viewport_and_cached_window_paint() {
    yuris_desktop::testing::on_hidden_desktop(|| {
        let mut play = Play::new(
            Options::default(),
            (300, 100),
            b"Scale settings",
            false,
            555,
        )
        .unwrap();
        play.script_version(555);
        play.views[0]
            .as_mut()
            .unwrap()
            .native
            .set_fullscreen(true)
            .unwrap();
        play.views[0].as_ref().unwrap().native.show(true);
        let client = play.views[0]
            .as_ref()
            .unwrap()
            .native
            .client_size()
            .unwrap();
        let contain = Viewport::fit((300, 100), client).unwrap();
        assert!(contain.y > 0, "the fixture must expose letterbox pixels");
        let expected = [
            contain,
            Viewport {
                x: (client.0 - client.1 * 3) / 2,
                y: 0,
                width: client.1 * 3,
                height: client.1,
            },
            Viewport {
                x: 0,
                y: 0,
                width: client.0,
                height: client.1,
            },
            Viewport {
                x: (client.0 - 300) / 2,
                y: (client.1 - 100) / 2,
                width: 300,
                height: 100,
            },
        ];
        // Three vertical bands make the centered cover crop observable.
        let rgba: Vec<u8> = (0..300 * 100)
            .flat_map(|pixel| match (pixel % 300) / 100 {
                0 => [255, 0, 0, 255],
                1 => [0, 255, 0, 255],
                _ => [0, 0, 255, 255],
            })
            .collect();
        for (mode, expected) in expected.into_iter().enumerate() {
            let mut config = [0; 128];
            config[28..32].copy_from_slice(&(mode as u32).to_le_bytes());
            play.movie_settings(Some(&config));
            let view = play.views[0].as_ref().unwrap();
            let viewport = view.viewport((300, 100)).unwrap().unwrap();
            assert_eq!(viewport, expected, "yscfg mode {mode}");
            assert_eq!(
                viewport.point((client.0 / 2, client.1 / 2), (300, 100)).0,
                (150, 50)
            );
            if mode == 2 {
                assert_eq!(
                    viewport.point((client.0 / 4, client.1 / 4), (300, 100)),
                    ((75, 25), true)
                );
            }
            view.native.present((300, 100), &rgba).unwrap();
            assert_eq!(
                yuris_desktop::testing::client_pixel(&view.native, (client.0 / 2, client.1 / 2))
                    .unwrap(),
                0x0000_ff00
            );
            assert_eq!(
                yuris_desktop::testing::client_pixel(&view.native, (0, 0)).unwrap(),
                if mode == 1 || mode == 2 {
                    0x0000_00ff
                } else {
                    0
                }
            );
        }
        let view = play.views[0].as_mut().unwrap();
        view.native.set_fullscreen(false).unwrap();
        view.native.toggle_maximize().unwrap();
        assert!(messages());
        assert!(view.native.maximized());
        assert_eq!(
            view.viewport((300, 100)).unwrap(),
            Viewport::fit((300, 100), view.native.client_size().unwrap())
        );
    });
}
