use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

use yuris_core::ypf::Archive;
use yuris_host::{MAX_FILE_BYTES, decode_asset, image_extension};

use super::{SAMPLES, find_game, game_dir};

#[cfg(windows)]
mod frames;

const EXPECTED_IMAGES: [usize; 8] = [388, 5598, 5376, 5554, 3859, 9159, 11515, 10541];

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
                pending.push(path);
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
    assert_images(&find_game(&root, "bn.ypf"), 481, 4488);
}
