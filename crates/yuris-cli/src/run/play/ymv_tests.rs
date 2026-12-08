use super::*;
use crate::run::{Display, TextHost, layer, sound, text_font, ymv};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use yuris_core::vm::{Host, VisualOperand, YmvOperation, YmvTarget};

use crate::run::ymv_support as support;

pub(in crate::run) struct Fixture(PathBuf);

impl Fixture {
    pub(in crate::run) fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = loop {
            let path = std::env::temp_dir().join(format!(
                "yuris-ymv-play-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => break path,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("cannot create fixture directory: {error}"),
            }
        };
        let bytes = support::movie(
            1,
            &[
                (
                    support::jpeg((9, 3), &[33, 97, 171]),
                    support::jpeg((9, 3), &[255]),
                ),
                (
                    support::jpeg((9, 3), &[0, 0, 0]),
                    support::jpeg((9, 3), &[37]),
                ),
            ],
        );
        fs::write(root.join("clip.ymv"), bytes).unwrap();
        fs::write(
            root.join("damaged.ymv"),
            support::movie(0, &[(vec![0, 0], Vec::new())]),
        )
        .unwrap();
        Self(root)
    }

    pub(in crate::run) fn host(&self, version: u32) -> TextHost<Vec<u8>, Vec<u8>> {
        let play = Play::new(
            Options::default(),
            (17, 11),
            b"YMV frame regression",
            true,
            0,
        )
        .unwrap();
        let mut host = TextHost {
            processors: 1,
            scan: None,
            oracle: None,
            stdout: Vec::new(),
            stderr: Vec::new(),
            trace: false,
            choices: None,
            choices_shown: 0,
            product_code: None,
            saves: None,
            assets: Assets::new(&self.0).unwrap(),
            fonts: text_font::FontState::new(BTreeMap::new()),
            layers: layer::Layers::default(),
            sound: sound::SoundHost::new(None),
            ymv: ymv::Global::default(),
            movie: super::super::movie::MovieHost::default(),
            dimensions: (17, 11),
            display: Some(Display::Desktop(Box::new(play))),
            steps: 0,
            words: 0,
            commands: [false; 256],
            stubs: BTreeMap::new(),
        };
        host.script_version(version);
        visual(&mut host, b"FPS", &[], &[(b"SET", 1000), (b"SKIP", 0)]);
        visual(
            &mut host,
            b"CG",
            &[(b"ID", b"plane"), (b"FILE", b"")],
            &[(b"SX", 1), (b"SY", 1)],
        );
        host
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn play(host: &TextHost<Vec<u8>, Vec<u8>>) -> &Play {
    let Some(Display::Desktop(play)) = &host.display else {
        panic!("no desktop host")
    };
    play
}

fn visual(
    host: &mut TextHost<Vec<u8>, Vec<u8>>,
    name: &[u8],
    strings: &[(&[u8], &[u8])],
    numbers: &[(&[u8], i64)],
) {
    let mut operands: Vec<_> = strings
        .iter()
        .map(|(name, value)| VisualOperand::new(name, VisualResult::Text(value.to_vec())))
        .collect();
    operands.extend(
        numbers
            .iter()
            .map(|(name, value)| VisualOperand::new(name, VisualResult::Integer(*value))),
    );
    host.visual(
        Site {
            script: 0,
            offset: 0,
            line: 0,
            opcode: 0,
        },
        VisualCommand { name, operands },
    )
    .unwrap();
}

fn command(host: &mut TextHost<Vec<u8>, Vec<u8>>, version: u32, operation: YmvOperation<'_>) {
    host.ymv(
        version,
        Some(YmvTarget {
            id: b"plane",
            number: None,
        }),
        operation,
    )
    .unwrap();
}

fn snapshot(host: &TextHost<Vec<u8>, Vec<u8>>) -> Vec<u8> {
    let (size, bytes) =
        yuris_desktop::testing::presented_frame(&play(host).views[0].as_ref().unwrap().native)
            .unwrap();
    assert_eq!(size, (17, 11));
    bytes
}

fn same_frame(host: &TextHost<Vec<u8>, Vec<u8>>, before: &[u8], version: u32, phase: &str) {
    let after = snapshot(host);
    assert!(
        after == before,
        "{version} {phase}: presenter changed; first pixel {:?} -> {:?}",
        &before[..4],
        &after[..4]
    );
}

fn hit(host: &mut TextHost<Vec<u8>, Vec<u8>>, alpha: bool) -> i64 {
    let query = VisualCommand {
        name: b"CGINFO",
        operands: vec![
            VisualOperand::new(b"ID", VisualResult::Text(b"plane".to_vec())),
            VisualOperand::new(
                if alpha { b"ONMOUSE2" } else { b"ONMOUSE" },
                VisualResult::Integer(0),
            ),
            VisualOperand::new(b"SET", VisualResult::Integer(0)),
            VisualOperand::new(b"SET2", VisualResult::Integer(0)),
        ],
    };
    match host
        .visual_query(
            Site {
                script: 0,
                offset: 0,
                line: 0,
                opcode: 0,
            },
            query,
        )
        .unwrap()
    {
        VisualResult::Integer(value) => value,
        _ => panic!("noninteger hit result"),
    }
}

#[test]
fn ymv_desktop_frame_redraws_and_refreshes_live_pixel_consumers() {
    yuris_desktop::testing::on_hidden_desktop(|| {
        let fixture = Fixture::new();
        let mut stale_presenter = Vec::new();
        let mut stale_drag = Vec::new();
        for version in [481, 500, 555] {
            let mut host = fixture.host(version);
            command(&mut host, version, YmvOperation::Load(b"clip.ymv"));
            command(&mut host, version, YmvOperation::Frame(0));
            visual(
                &mut host,
                b"WINDOW",
                &[(b"DRAGID", b"plane"), (b"REGIONID", b"plane")],
                &[],
            );
            host.next_frame().unwrap().unwrap();
            let initial = if version == 500 {
                // 500's packed marked-alpha row uses a 255/256 source weight.
                [32, 96, 170, 255]
            } else {
                [33, 97, 171, 255]
            };
            assert_eq!(&snapshot(&host)[..4], &initial, "initial {version}");
            assert!(!play(&host).dirty);
            assert_eq!(hit(&mut host, false), 0x2161ab);
            assert_eq!(hit(&mut host, true), 255);
            let native = &play(&host).views[0].as_ref().unwrap().native;
            assert!(yuris_desktop::testing::drag_hit(native, (0, 0)));
            assert_eq!(
                yuris_desktop::testing::region_contains(native, (0, 0)),
                Some(true)
            );

            command(&mut host, version, YmvOperation::Frame(1));
            // Hit queries read the replaced CPU bitmap before the next draw.
            assert_eq!(hit(&mut host, false), 0);
            assert_eq!(hit(&mut host, true), 37);
            host.next_frame().unwrap().unwrap();
            if snapshot(&host)[..4] != [0, 0, 0, 255] {
                stale_presenter.push(version);
            }
            if yuris_desktop::testing::drag_hit(
                &play(&host).views[0].as_ref().unwrap().native,
                (0, 0),
            ) {
                stale_drag.push(version);
            }
            // REGIONID consumes a snapshot each time WINDOW is issued.
            // Issue it after the FRAME-only presentation and drag checks.
            visual(&mut host, b"WINDOW", &[(b"REGIONID", b"plane")], &[]);
            assert_eq!(
                yuris_desktop::testing::region_contains(
                    &play(&host).views[0].as_ref().unwrap().native,
                    (0, 0)
                ),
                Some(false)
            );
            let cached = snapshot(&host);
            command(&mut host, version, YmvOperation::Frame(1));
            assert!(play(&host).dirty, "cached FRAME did not dirty {version}");
            host.next_frame().unwrap().unwrap();
            assert!(!play(&host).dirty);
            same_frame(&host, &cached, version, "cache hit");

            for operation in [
                YmvOperation::Load(b"clip.ymv"),
                YmvOperation::Info,
                YmvOperation::End,
                YmvOperation::Frame(0),
            ] {
                let before = snapshot(&host);
                command(&mut host, version, operation);
                assert!(!play(&host).dirty, "nonpixel operation dirtied {version}");
                host.next_frame().unwrap().unwrap();
                same_frame(&host, &before, version, "nonpixel operation");
            }
            let before = snapshot(&host);
            assert!(
                host.ymv(
                    version,
                    Some(YmvTarget {
                        id: b"absent",
                        number: None
                    }),
                    YmvOperation::Frame(0),
                )
                .is_err()
            );
            assert!(!play(&host).dirty, "failed lookup dirtied {version}");
            command(&mut host, version, YmvOperation::Load(b"damaged.ymv"));
            assert!(!play(&host).dirty);
            assert!(
                host.ymv(
                    version,
                    Some(YmvTarget {
                        id: b"plane",
                        number: None
                    }),
                    YmvOperation::Frame(0),
                )
                .is_err()
            );
            assert!(!play(&host).dirty, "failed decode dirtied {version}");
            host.next_frame().unwrap().unwrap();
            same_frame(&host, &before, version, "failed frame");
        }
        assert!(
            stale_presenter.is_empty(),
            "FRAME did not reach HWND presenter in {stale_presenter:?}; stale drag masks in {stale_drag:?}"
        );
        assert!(
            stale_drag.is_empty(),
            "FRAME did not refresh drag masks in {stale_drag:?}"
        );
    });
}

#[test]
fn movie_files_that_cannot_be_opened_are_missing_and_settings_reach_the_vm() {
    yuris_desktop::testing::on_hidden_desktop(|| {
        use std::os::windows::fs::OpenOptionsExt;
        let fixture = Fixture::new();
        let mut host = fixture.host(555);
        assert!(host.movie_file(b"clip.ymv").unwrap().is_some());
        assert!(host.movie_file(b"absent.ymv").unwrap().is_none());
        assert!(host.movie_file(b"../clip.ymv").unwrap().is_none());
        assert!(host.movie_file(b"\x81").unwrap().is_none());
        let exclusive = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(fixture.0.join("clip.ymv"))
            .unwrap();
        assert!(host.movie_file(b"clip.ymv").unwrap().is_none());
        drop(exclusive);
        assert!(host.movie_file(b"clip.ymv").unwrap().is_some());
        host.movie.settings = Some(vec![0; 4]);
        let config = host.movie_config(555);
        assert_eq!((config.width, config.height, config.method), (17, 11, 0));
        assert_eq!(host.movie_config(247).method, 1);
    });
}
