use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

use yuris_core::ypf::Archive;
use yuris_host::{MAX_FILE_BYTES, decode_asset, image_extension};

use super::{SAMPLES, find_game, game_dir};

#[cfg(windows)]
mod frames;
mod image_pixels;

const EXPECTED_IMAGES: [usize; 8] = [388, 5598, 5376, 5554, 3859, 9159, 11515, 10541];

pub(super) fn image_data_directory(name: &OsStr) -> bool {
    let Some(name) = name.to_str() else {
        return false;
    };
    let name = name.to_ascii_lowercase();
    ![
        "backup", "back-up", "patch", "save", "補丁", "补丁", "備份", "备份", "存檔", "存档",
    ]
    .iter()
    .any(|excluded| name.contains(excluded))
}

fn count_images(root: &Path, version: u32) -> (usize, Vec<String>) {
    let mut decoded = 0;
    let mut failed = Vec::new();
    let mut check = |data: io::Result<Vec<u8>>, path: String| match data
        .and_then(|data| decode_asset(&data, version))
    {
        Ok(_) => decoded += 1,
        Err(error) => failed.push(format!("{path}: {error}")),
    };
    let mut pending = vec![root.to_owned()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let kind = entry.file_type().unwrap();
            let path = entry.path();
            if kind.is_dir() {
                if image_data_directory(&entry.file_name()) {
                    pending.push(path);
                }
            } else if kind.is_file() && image_extension(&path) {
                check(
                    read_image(File::open(&path).unwrap()),
                    path.display().to_string(),
                );
            } else if kind.is_file()
                && path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("ypf"))
            {
                let mut file = File::open(&path).unwrap();
                let mut magic = [0; 4];
                if file.read(&mut magic).unwrap() != 4 || &magic != b"YPF\0" {
                    continue;
                }
                let mut archive = Archive::open(file).unwrap();
                for index in 0..archive.entries().len() {
                    let entry = &archive.entries()[index];
                    let (name, _) =
                        encoding_rs::SHIFT_JIS.decode_without_bom_handling(entry.raw_name());
                    if !image_extension(Path::new(name.as_ref())) {
                        continue;
                    }
                    let name = name.into_owned();
                    let bytes = entry.unpacked_size as usize;
                    let data = if bytes <= MAX_FILE_BYTES {
                        let mut data = Vec::with_capacity(bytes);
                        archive
                            .write_entry(index, &mut data)
                            .map(|()| data)
                            .map_err(io::Error::other)
                    } else {
                        Err(io::Error::other("image file exceeds 64 MiB"))
                    };
                    check(data, format!("{}:{name}", path.display()));
                }
            }
        }
    }
    (decoded, failed)
}

fn read_image(file: File) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    file.take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut data)?;
    Ok(data)
}

fn assert_images(path: &Path, version: u32, expected: usize) {
    let (decoded, failed) = count_images(path, version);
    eprintln!(
        "{}: {decoded} decoded, {} failed",
        path.display(),
        failed.len()
    );
    assert!(
        failed.is_empty(),
        "image decoding failures in {}: {:?}",
        path.display(),
        &failed[..failed.len().min(15)]
    );
    assert_eq!(decoded, expected, "{}", path.display());
}

#[test]
fn sample_images_decode() {
    let Some(root) = game_dir(Some("")) else {
        return;
    };
    for (sample, expected) in SAMPLES.iter().zip(EXPECTED_IMAGES) {
        assert_images(
            &find_game(&root.join(sample.directory), sample.name),
            sample.version,
            expected,
        );
    }
}

#[test]
fn erewhon_images_decode() {
    let Some(root) = game_dir(None) else {
        return;
    };
    assert_images(&find_game(&root, "bn.ypf"), 481, 4360);
}

#[test]
fn image_walk_skips_excluded_directories() {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let temp = std::env::temp_dir().canonicalize().unwrap();
    let root = loop {
        let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = temp.join(format!(
            "yuris-image-walk-{}-{sequence}",
            std::process::id()
        ));
        match fs::create_dir(&path) {
            Ok(()) => break Scratch(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => panic!("cannot create image walk fixture: {error}"),
        }
    };
    let data = root.0.join("data");
    fs::create_dir(&data).unwrap();
    let mut bmp = [0; 58];
    bmp[..2].copy_from_slice(b"BM");
    bmp[2..6].copy_from_slice(&58u32.to_le_bytes());
    bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
    bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
    bmp[18..22].copy_from_slice(&1i32.to_le_bytes());
    bmp[22..26].copy_from_slice(&1i32.to_le_bytes());
    bmp[26..28].copy_from_slice(&1u16.to_le_bytes());
    bmp[28..30].copy_from_slice(&24u16.to_le_bytes());
    fs::write(data.join("good.bmp"), bmp).unwrap();
    for name in [
        "backup",
        "BackUp-assets",
        "asset_backup",
        "back-up",
        "patch",
        "PATCH_1",
        "補丁",
        "补丁备份",
        "备份",
        "備份",
        "存档",
        "存檔",
        "save",
        "Savedata",
        "save-data",
    ] {
        let excluded = data.join(name);
        fs::create_dir(&excluded).unwrap();
        fs::write(excluded.join("bad.jpg"), b"not an image").unwrap();
    }
    let (decoded, failed) = count_images(&root.0, 481);
    assert_eq!(decoded, 1, "the allowed data image must be decoded");
    assert!(
        failed.is_empty(),
        "entered an excluded directory: {failed:?}"
    );
    assert_eq!(image_pixels::files(&root.0), [data.join("good.bmp")]);
}
