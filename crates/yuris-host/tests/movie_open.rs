use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use std::time::Instant;
use yuris_host::movie::MovieDecoder;

struct Counted {
    file: File,
    bytes: Arc<AtomicU64>,
}
impl Read for Counted {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let size = self.file.read(out)?;
        self.bytes.fetch_add(size as u64, Ordering::Relaxed);
        Ok(size)
    }
}
impl Seek for Counted {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.file.seek(to)
    }
}

#[test]
fn measure_movie_open_without_an_output_device() {
    let Some(path) = std::env::var_os("YURIS_MOVIE_OPEN") else {
        return;
    };
    for full in [false, true] {
        for repetition in 0..3 {
            let bytes = Arc::new(AtomicU64::new(0));
            let source = || Counted {
                file: File::open(&path).unwrap(),
                bytes: bytes.clone(),
            };
            let started = Instant::now();
            let movie = if full {
                MovieDecoder::open_with_duration(source(), source())
            } else {
                MovieDecoder::open(source(), source())
            }
            .unwrap();
            assert_eq!(movie.metadata().duration.is_some(), full);
            println!(
                "full={full} repetition={repetition} elapsed_ms={:.3} bytes={} video={} audio={} issues={}",
                started.elapsed().as_secs_f64() * 1000.0,
                bytes.load(Ordering::Relaxed),
                movie.metadata().video.is_some(),
                movie.metadata().audio.is_some(),
                movie.diagnostics().total
            );
        }
    }
}
