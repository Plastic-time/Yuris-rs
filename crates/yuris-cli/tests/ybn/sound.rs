use super::{Command, Temp, bundle, file, fs, script_with_arguments, success, write_archive};

fn game(paused: bool) -> Temp {
    let folder = Temp::new();
    let table =
        b"SOUND\0\x05ID\0\x01\0FILE\0\x01\0PLAY\0\0\x03LOOP\0\0\x01PAUSE\0\0\x03WAIT\0\x01TIME\0\0\0END\0\0";
    let mut data = Vec::new();
    let mut values = vec![
        (0, 3, b"M\x03\0\"x\"".to_vec()),
        (1, 3, b"M\x0a\0\"tone.wav\"".to_vec()),
        (2, 1, b"B\x01\0\x01".to_vec()),
        (3, 1, b"B\x01\0\x01".to_vec()),
    ];
    let instructions = if paused {
        values.extend([
            (0, 1, b"B\x01\0\x15".to_vec()),
            (0, 3, b"M\x03\0\"x\"".to_vec()),
            (4, 1, b"B\x01\0\x01".to_vec()),
            (0, 1, b"B\x01\0\x01".to_vec()),
            (0, 3, b"M\x03\0\"x\"".to_vec()),
            (4, 1, b"B\x01\0\x00".to_vec()),
            (0, 1, b"B\x01\0\x28".to_vec()),
            (0, 1, b"B\x01\0\x0b".to_vec()),
        ]);
        vec![
            [0, 4, 0, 0],
            [1, 1, 0, 0],
            [0, 2, 0, 0],
            [1, 1, 0, 0],
            [0, 2, 0, 0],
            [1, 1, 0, 0],
            [1, 1, 0, 0],
            [2, 0, 0, 0],
        ]
    } else {
        values.extend([
            (0, 1, b"B\x01\0\x25".to_vec()),
            (0, 1, b"B\x01\0\x0b".to_vec()),
        ]);
        vec![[0, 4, 0, 0], [1, 1, 0, 0], [1, 1, 0, 0], [2, 0, 0, 0]]
    };
    let descriptors = values
        .into_iter()
        .map(|(id, kind, value)| {
            let descriptor = (id, kind, value.len() as u32, data.len() as u32);
            data.extend(value);
            descriptor
        })
        .collect::<Vec<_>>();
    let script = script_with_arguments(&instructions, descriptors.into_iter(), &data);
    let mut members = bundle(481, 3, table, &[("SYSTEM_START", 0)], &[0, 0], script);
    let mut config = file(b"YSCF");
    config.resize(78, 0);
    config[16..20].copy_from_slice(&17u32.to_le_bytes());
    config[20..24].copy_from_slice(&11u32.to_le_bytes());
    config[0x30] = 1;
    members.push(("yscfg.ybn", config));
    fs::create_dir(folder.0.join("pac")).unwrap();
    write_archive(&folder.0.join("pac/bn.ypf"), &members);
    let mut wave = b"RIFF".to_vec();
    let rate: u32 = if paused { 44100 } else { 1000 };
    wave.extend((36 + rate * 4).to_le_bytes());
    wave.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    wave.extend(rate.to_le_bytes());
    wave.extend((rate * 4).to_le_bytes());
    wave.extend([4, 0, 16, 0]);
    wave.extend(b"data");
    wave.extend((rate * 4).to_le_bytes());
    for _ in 0..rate {
        wave.extend(1001i16.to_le_bytes());
        wave.extend((-2003i16).to_le_bytes());
    }
    fs::write(folder.0.join("tone.wav"), wave).unwrap();
    folder
}

#[test]
fn render_sound_exports_the_captured_time_and_preserves_png_without_a_device() {
    let folder = game(false);
    let mut waves = Vec::new();
    let mut pngs = Vec::new();
    for index in 0..3 {
        let png = folder.0.join(format!("frame-{index}.png"));
        let wav = folder.0.join(format!("sound-{index}.wav"));
        let mut command = Command::new(env!("CARGO_BIN_EXE_yuris"));
        command
            .arg("render")
            .arg(&folder.0)
            .args(["--at", "frame:2", "--out"])
            .arg(&png);
        if index != 2 {
            command.arg("--sound").arg(&wav);
        }
        success(command.output().unwrap());
        pngs.push(fs::read(png).unwrap());
        if index != 2 {
            waves.push(fs::read(wav).unwrap());
        }
    }
    assert_eq!(pngs[0], pngs[1]);
    assert_eq!(pngs[0], pngs[2]);
    assert_eq!(waves[0], waves[1]);
    let wave = &waves[0];
    // Frame 1 covers t=0, frame 2 covers t=37. floor(37*44100/1000)=1631.
    assert_eq!(wave.len(), 44 + 1631 * 4);
    assert_eq!(&wave[..4], b"RIFF");
    assert_eq!(u32::from_le_bytes(wave[24..28].try_into().unwrap()), 44100);
    assert_eq!(
        u32::from_le_bytes(wave[40..44].try_into().unwrap()),
        1631 * 4
    );
    // PLAY starts the buffer muted; the first worker fade at 20 ms sends 0 dB.
    assert!(wave[44..44 + 882 * 4].iter().all(|&byte| byte == 0));
    for frame in wave[44 + 882 * 4..].as_chunks::<4>().0 {
        assert_eq!(i16::from_le_bytes([frame[0], frame[1]]), 1001);
        assert_eq!(i16::from_le_bytes([frame[2], frame[3]]), -2003);
    }
    assert!(!folder.0.join("sound-2.wav").exists());
}

#[test]
fn render_sound_requires_its_own_path_and_a_value() {
    let folder = game(false);
    for args in [vec!["--sound"], vec!["--sound", "same", "--out", "same"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_yuris"))
            .arg("render")
            .arg(&folder.0)
            .args(["--at", "frame:2"])
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(!String::from_utf8_lossy(&output.stderr).contains("unknown render option"));
    }
}

#[test]
fn render_sound_starts_resume_at_the_buffer_cursor_without_a_ring_tail_blip() {
    let folder = game(true);
    let png = folder.0.join("resume.png");
    let wav = folder.0.join("resume.wav");
    success(
        Command::new(env!("CARGO_BIN_EXE_yuris"))
            .arg("render")
            .arg(&folder.0)
            .args(["--at", "frame:4", "--out"])
            .arg(&png)
            .arg("--sound")
            .arg(&wav)
            .output()
            .unwrap(),
    );
    let wave = fs::read(wav).unwrap();
    assert_eq!(wave.len(), 44 + 2734 * 4); // t=62 ms.
    // Resume at 22 ms starts at floor(22*44.1)=970, with no interpolation
    // against the zero-filled ring tail before the new buffer's first frame.
    for frame in wave[44 + 970 * 4..].as_chunks::<4>().0 {
        assert_eq!(i16::from_le_bytes([frame[0], frame[1]]), 1001);
        assert_eq!(i16::from_le_bytes([frame[2], frame[3]]), -2003);
    }
}

