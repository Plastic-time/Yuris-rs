//! Optional complete frame sweeps. No decoded game pixels are saved.

use std::env;
use std::fs;
use std::path::Path;

use sha2::{Digest, Sha256};
use yuris_host::{Bitmap, MAX_FILE_BYTES, Ymv};

fn sweep(pac: &Path, expected_files: usize, expected_frames: usize, expected: &str) {
    let mut files = fs::read_dir(pac)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("ymv"))
        })
        .collect::<Vec<_>>();
    files.sort_by(|a, b| {
        a.file_name()
            .unwrap()
            .to_string_lossy()
            .cmp(&b.file_name().unwrap().to_string_lossy())
    });
    assert_eq!(files.len(), expected_files);
    let mut digest = Sha256::new();
    let mut frames = 0;
    let mut peak_retained = 0;
    for (index, path) in files.iter().enumerate() {
        assert!(fs::metadata(path).unwrap().len() <= MAX_FILE_BYTES as u64);
        let mut source = Ymv::new(fs::read(path).unwrap()).unwrap();
        let info = source.info();
        for value in [info.frames, info.width, info.height, info.fps] {
            digest.update(value.to_le_bytes());
        }
        for frame in 0..info.frames as usize {
            let bitmap = source
                .frame(frame, 555)
                .unwrap_or_else(|error| panic!("source {index}, frame {frame}: {error}"));
            let Bitmap::Image { pixels, .. } = bitmap else {
                panic!("YMV returned no image")
            };
            assert_eq!(pixels.dimensions(), (info.width as u32, info.height as u32));
            digest.update(Sha256::digest(pixels.as_raw()));
            peak_retained = peak_retained.max(source.retained_bytes());
            frames += 1;
        }
    }
    let actual = format!("{:x}", digest.finalize());
    eprintln!(
        "YMV: {expected_files} sources, {frames} frames, {peak_retained} peak retained bytes, RGBA {actual}"
    );
    assert_eq!(frames, expected_frames);
    assert_eq!(actual, expected);
}

#[test]
fn complete_ymv_frame_sweeps_match_independent_jpeg_reference() {
    let Some(root) = env::var_os("YURIS_SAMPLES") else {
        eprintln!("skipped YMV frame sweep: set YURIS_SAMPLES");
        return;
    };
    let root = Path::new(&root);
    // Expected digests come from independently decoding every color/gray plane
    // with a black-box JPEG decoder, then replacing alpha without inversion.
    sweep(
        &root.join("neko-nin/disc-1/data/pac"),
        25,
        3212,
        "a10828e4be6b2519165f28d55bcc7ac90e01ec9e714248dc97fb7930be199731",
    );
    sweep(
        &root.join("drapri/unpacked/竜姫ぐーたらいふ/pac"),
        33,
        5995,
        "d0b62df6281f105c279e2ede9b2b340ae8ee581bf3223d377ae8059816aecd70",
    );
}
