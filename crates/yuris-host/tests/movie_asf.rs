//! Optional decode-only checks for system ASF codecs. No output device is used.
use std::fs::File;
use yuris_host::movie::MovieDecoder;

#[test]
fn decode_every_system_sample_and_rewind_without_a_device() {
    let Some(path) = std::env::var_os("YURIS_MOVIE_ASF") else {
        return;
    };
    let opened = MovieDecoder::open(File::open(&path).unwrap(), File::open(&path).unwrap());
    #[cfg(not(windows))]
    {
        assert_eq!(
            opened.err().unwrap().kind(),
            std::io::ErrorKind::Unsupported
        );
    }
    #[cfg(windows)]
    {
        let mut decoder = opened.unwrap();
        assert!(decoder.metadata().duration.is_none());
        decoder.scan_duration().unwrap();
        assert!(decoder.metadata().duration.is_some());
        let metadata = decoder.metadata().clone();
        let mut first_video = None;
        let mut previous = None;
        let mut video_frames = 0_u64;
        let mut end = metadata.start;
        while let Some(frame) = decoder.next_video().unwrap() {
            assert_eq!(frame.y.len(), frame.stride * frame.height as usize);
            assert!(previous.is_none_or(|time| time <= frame.timing.pts));
            first_video.get_or_insert(frame.timing.pts);
            previous = Some(frame.timing.pts);
            end = end.max(
                frame
                    .timing
                    .pts
                    .add_units(
                        i64::from(frame.format.frame_rate.unwrap().denominator()),
                        u64::from(frame.format.frame_rate.unwrap().numerator()),
                    )
                    .unwrap(),
            );
            video_frames += 1;
        }
        let mut audio_samples = 0_u64;
        previous = None;
        while let Some(block) = decoder.next_audio().unwrap() {
            assert!(block.samples.iter().all(|s| s.is_finite()));
            assert!(previous.is_none_or(|time| time <= block.timing.pts));
            previous = Some(block.timing.pts);
            end = end.max(
                block
                    .timing
                    .pts
                    .add_units(
                        (block.samples.len() / usize::from(block.channels)) as i64,
                        u64::from(block.sample_rate),
                    )
                    .unwrap(),
            );
            audio_samples += block.samples.len() as u64;
        }
        assert_eq!(video_frames != 0, metadata.video.is_some());
        assert_eq!(audio_samples != 0, metadata.audio.is_some());
        for (key, actual) in [
            ("YURIS_ASF_EXPECT_VIDEO", video_frames),
            ("YURIS_ASF_EXPECT_AUDIO", audio_samples),
        ] {
            if let Ok(expected) = std::env::var(key) {
                assert_eq!(actual, expected.parse::<u64>().unwrap(), "{key}");
            }
        }
        assert_eq!(decoder.diagnostics().total, 0);
        assert_eq!(
            metadata.duration,
            Some(end.checked_sub(metadata.start).unwrap())
        );
        eprintln!(
            "metadata={metadata:?} video_frames={video_frames} audio_samples={audio_samples}"
        );
        decoder.rewind().unwrap();
        assert_eq!(
            decoder.next_video().unwrap().map(|f| f.timing.pts),
            first_video
        );
    }
}

#[cfg(windows)]
mod failure_fixture {
    use super::*;
    use std::io::{self, Read, Seek, SeekFrom};
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    struct Once {
        file: File,
        armed: Arc<AtomicBool>,
    }
    impl Read for Once {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            if self.armed.load(Ordering::Acquire) {
                return Err(io::Error::other("injected metadata read failure"));
            }
            self.file.read(out)
        }
    }
    impl Seek for Once {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.file.seek(to)
        }
    }
    #[test]
    fn a_failed_duration_scan_still_rewinds_to_decodable_output() {
        let Some(path) = std::env::var_os("YURIS_MOVIE_ASF") else {
            return;
        };
        let armed = Arc::new(AtomicBool::new(false));
        let input = || Once {
            file: File::open(&path).unwrap(),
            armed: armed.clone(),
        };
        let mut movie = MovieDecoder::open(input(), input()).unwrap();
        let first = movie.next_video().unwrap().unwrap().timing.pts;
        armed.store(true, Ordering::Release);
        assert!(movie.scan_duration().is_err());
        armed.store(false, Ordering::Release);
        movie.rewind().unwrap();
        let restarted = movie.next_video().unwrap().unwrap();
        assert_eq!(restarted.timing.pts, first);
        assert!(movie.next_audio().unwrap().is_some());
        movie.scan_duration().unwrap();
        assert!(movie.metadata().duration.is_some());
        assert_eq!(movie.next_video().unwrap().unwrap().timing.pts, first);
    }
}
