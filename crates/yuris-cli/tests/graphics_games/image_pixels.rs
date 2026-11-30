//! Complete image sweeps. Only counts and hashes leave memory.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use yuris_core::ypf::Archive;
use yuris_host::{Bitmap, MAX_FILE_BYTES, decode_asset, image_extension};

use super::super::{SAMPLES, find_game, game_dir};
use super::image_data_directory;

// Full RGBA digests measured before the scanline optimization.
const EXPECTED: [&str; 8] = [
    "9d6e2bd0ea7ffabff844c475d9e99dd771933ab11f39b28b1a286512df7520ad",
    "55472ef81c46a0db109cb22f56a2afb1f59456caafcbc5b82d2b1dec1f158466",
    "b2de0846a600384d0e5d92cb13d39c06454ed987d1a54cdad182818fe171bf92",
    "e8d9d45f48b01e999b5a8b64a1978e179de43e761806f9b038b1661d508991f6",
    "6f8a55535d082924cc920147ee72bcf3441eb06f41770dfd563247fdb329e29c",
    "818e105b867594d9230f16dc1946050ef4eb07551fc047307c4478c983ac5c4c",
    "abb2227065589c9151b1f78cbad6ddd25fbf98b3e451c8bae2e7b330c01aa44c",
    "944d0162ef9e43d5651f54fb054d1d6b47e8b215fe1c604c003b1f15b941fc79",
];
const EREWHON_EXPECTED: &str = "f90b648e9eed29b78a6032eb428ec6aa44b78bad57b2edfe38a7de06425baf2e";

fn hash_bytes(digest: &mut Sha256, bytes: &[u8]) {
    digest.update((bytes.len() as u64).to_le_bytes());
    digest.update(bytes);
}

fn hash_path(digest: &mut Sha256, path: &Path) {
    digest.update((path.components().count() as u64).to_le_bytes());
    for component in path.components() {
        hash_bytes(digest, component.as_os_str().as_encoded_bytes());
    }
}

fn raw_image_extension(name: &[u8]) -> bool {
    let Some(dot) = name.iter().rposition(|&byte| byte == b'.') else {
        return false;
    };
    let extension = &name[dot + 1..];
    [b"png".as_slice(), b"bmp", b"jpg", b"jpeg", b"gif", b"webp"]
        .iter()
        .any(|candidate| extension.eq_ignore_ascii_case(candidate))
}

pub(super) fn files(root: &Path) -> Vec<PathBuf> {
    let mut pending = vec![root.to_owned()];
    let mut files = Vec::new();
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                if image_data_directory(&entry.file_name()) {
                    pending.push(entry.path());
                }
            } else if kind.is_file() {
                files.push(entry.path());
            }
        }
    }
    // Path/OsStr ordering preserves exact names. Display decoding is never an ID.
    files.sort_unstable();
    files
}

struct Sweep {
    version: u32,
    candidates: usize,
    decoded: usize,
    failed: Vec<String>,
    digest: Sha256,
}

impl Sweep {
    fn check(&mut self, data: io::Result<Vec<u8>>, path: &Path, member: Option<(usize, &[u8])>) {
        self.candidates += 1;
        let bitmap = match data.and_then(|data| decode_asset(&data, self.version)) {
            Ok(bitmap) => bitmap,
            Err(error) => {
                self.failed
                    .push(format!("{path:?}, member {member:?}: {error}"));
                return;
            }
        };
        let has_alpha = bitmap.has_alpha();
        let Bitmap::Image { pixels, alpha } = bitmap else {
            self.failed
                .push(format!("{path:?}, member {member:?}: no image"));
            return;
        };
        self.digest.update([u8::from(member.is_some())]);
        hash_path(&mut self.digest, path);
        if let Some((index, raw_name)) = member {
            self.digest.update((index as u64).to_le_bytes());
            hash_bytes(&mut self.digest, raw_name);
        }
        self.digest.update(pixels.width().to_le_bytes());
        self.digest.update(pixels.height().to_le_bytes());
        // Keep the stored native flag distinct from a flag inferred from pixels.
        self.digest.update([match alpha {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        }]);
        self.digest.update([u8::from(has_alpha)]);
        hash_bytes(&mut self.digest, pixels.as_raw());
        self.decoded += 1;
    }
}

fn assert_pixels(root: &Path, version: u32, expected: &str) {
    let mut sweep = Sweep {
        version,
        candidates: 0,
        decoded: 0,
        failed: Vec::new(),
        digest: Sha256::new(),
    };
    sweep.digest.update(b"yuris-image-pixels-v1\0");
    sweep.digest.update(version.to_le_bytes());
    for path in files(root) {
        let relative = path.strip_prefix(root).unwrap();
        if image_extension(&path) {
            let data = File::open(&path).and_then(|file| {
                let mut data = Vec::new();
                file.take(MAX_FILE_BYTES as u64 + 1)
                    .read_to_end(&mut data)?;
                Ok(data)
            });
            sweep.check(data, relative, None);
        } else if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("ypf"))
        {
            let mut file = File::open(&path).unwrap();
            let mut magic = [0; 4];
            if file.read(&mut magic).unwrap() != 4 || &magic != b"YPF\0" {
                continue;
            }
            let mut archive = Archive::open(file).unwrap();
            // Every physical member is visited in original index order, even
            // when another archive/member would override its runtime name.
            for index in 0..archive.entries().len() {
                let entry = &archive.entries()[index];
                if !raw_image_extension(entry.raw_name()) {
                    continue;
                }
                let raw_name = entry.raw_name().to_owned();
                let size = entry.unpacked_size as usize;
                let data = if size <= MAX_FILE_BYTES {
                    let mut data = Vec::with_capacity(size);
                    archive
                        .write_entry(index, &mut data)
                        .map(|()| data)
                        .map_err(io::Error::other)
                } else {
                    Err(io::Error::other("image file exceeds 64 MiB"))
                };
                sweep.check(data, relative, Some((index, &raw_name)));
            }
        }
    }
    let actual = format!("{:x}", sweep.digest.finalize());
    eprintln!(
        "image pixels {}: version={version} physical_candidates={} decoded={} failed={} sha256={actual}",
        root.display(),
        sweep.candidates,
        sweep.decoded,
        sweep.failed.len()
    );
    assert!(
        sweep.failed.is_empty(),
        "{:?}",
        &sweep.failed[..sweep.failed.len().min(15)]
    );
    assert!(sweep.decoded > 0, "no images below {}", root.display());
    assert_eq!(sweep.candidates, sweep.decoded);
    assert_eq!(actual, expected, "{}", root.display());
}

#[test]
fn sample_image_pixels() {
    let Some(root) = game_dir(Some("")) else {
        return;
    };
    for (sample, expected) in SAMPLES.iter().zip(EXPECTED) {
        assert_pixels(
            &find_game(&root.join(sample.directory), sample.name),
            sample.version,
            expected,
        );
    }
}

#[test]
fn erewhon_image_pixels() {
    let Some(root) = game_dir(None) else {
        return;
    };
    assert_pixels(&find_game(&root, "bn.ypf"), 481, EREWHON_EXPECTED);
}
