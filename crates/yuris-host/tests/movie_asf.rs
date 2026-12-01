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

#[cfg(windows)]
mod failing {
    use super::*;
    use std::io::{self, Cursor, Read, Seek, SeekFrom};
    use std::sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    };

    /// Cannot be read past a position.
    struct Limited(Cursor<Vec<u8>>, Arc<AtomicU64>);

    impl Read for Limited {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            if self.0.position() + out.len() as u64 > self.1.load(Ordering::Acquire) {
                return Err(io::Error::other("injected read failure"));
            }
            self.0.read(out)
        }
    }

    impl Seek for Limited {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.0.seek(to)
        }
    }

    #[test]
    fn a_failing_input_is_not_taken_for_damage() {
        let Some(path) = std::env::var_os("YURIS_MOVIE_ASF") else {
            return;
        };
        let bytes = std::fs::read(path).unwrap();
        let limit = Arc::new(AtomicU64::new(u64::MAX));
        let limited = || Limited(Cursor::new(bytes.clone()), limit.clone());
        let whole = || Cursor::new(bytes.clone());
        let mut movie = MovieDecoder::open_with_duration(limited(), limited()).unwrap();
        let duration = movie.metadata().duration;
        let first = movie.next_video().unwrap().unwrap().timing.pts;
        limit.store(bytes.len() as u64 / 2, Ordering::Release);
        assert!(movie.scan_duration().is_err());
        assert_eq!(movie.metadata().duration, duration);
        assert!(MovieDecoder::open_with_duration(limited(), whole()).is_err());
        limit.store(u64::MAX, Ordering::Release);
        movie.rewind().unwrap();
        movie.scan_duration().unwrap();
        assert_eq!(movie.metadata().duration, duration);
        assert_eq!(movie.next_video().unwrap().unwrap().timing.pts, first);
        for end in [100, 20_000] {
            limit.store(end, Ordering::Release);
            assert!(MovieDecoder::open(limited(), whole()).is_err());
            assert!(MovieDecoder::open(whole(), limited()).is_err());
        }
    }
}

#[cfg(windows)]
mod damaged {
    use super::*;
    use std::io::Cursor;

    fn source() -> Option<Vec<u8>> {
        let path = std::env::var_os("YURIS_MOVIE_ASF")?;
        Some(std::fs::read(path).unwrap())
    }

    fn open(bytes: &[u8], full: bool) -> std::io::Result<MovieDecoder> {
        let input = || Cursor::new(bytes.to_vec());
        if full {
            MovieDecoder::open_with_duration(input(), input())
        } else {
            MovieDecoder::open(input(), input())
        }
    }

    fn frames(movie: &mut MovieDecoder) -> usize {
        std::iter::from_fn(|| movie.next_video().ok().flatten()).count()
    }

    #[test]
    fn a_damaged_middle_leaves_the_beginning_playable() {
        let Some(mut bytes) = source() else {
            return;
        };
        let whole = open(&bytes, true).unwrap().metadata().duration.unwrap();
        let middle = bytes.len() / 2;
        bytes.drain(middle..middle + 3000);
        for full in [false, true] {
            let mut movie = open(&bytes, full).unwrap();
            assert!(full || movie.metadata().duration.is_none());
            assert!(frames(&mut movie) > 10);
            while let Ok(Some(_)) = movie.next_audio() {}
            assert!(movie.diagnostics().total <= 2);
            movie.rewind().unwrap();
            assert!(frames(&mut movie) > 10);
            assert!(movie.metadata().duration.is_none_or(|end| end <= whole));
            assert_eq!(movie.metadata().duration.is_some(), full);
        }
    }

    /// Replaces the codec of one stream in the file header.
    fn without(bytes: &[u8], kind: u8, tag: usize) -> Vec<u8> {
        let mut guid = [
            0x40, 0x9e, 0x69, 0xf8, 0x4d, 0x5b, 0xcf, 0x11, 0xa8, 0xfd, 0, 0x80, 0x5f, 0x5c, 0x44,
            0x2b,
        ];
        guid[..4].copy_from_slice(match kind {
            0 => &[0xc0, 0xef, 0x19, 0xbc],
            _ => &[0x40, 0x9e, 0x69, 0xf8],
        });
        let offset = bytes.windows(16).position(|w| w == guid).unwrap() + 54 + tag;
        let mut bytes = bytes.to_vec();
        bytes[offset..offset + 2].copy_from_slice(b"zz");
        bytes
    }

    #[test]
    fn a_stream_with_another_codec_leaves_the_other_one_playable() {
        let Some(bytes) = source() else {
            return;
        };
        let count = frames(&mut open(&bytes, false).unwrap());
        let silent = without(&bytes, 1, 0);
        let blind = without(&bytes, 0, 11 + 16);
        for full in [false, true] {
            let mut movie = open(&silent, full).unwrap();
            assert!(movie.metadata().audio.is_none());
            assert!(movie.diagnostics().audio_failure.is_some());
            assert!(movie.diagnostics().video_failure.is_none());
            assert!(movie.next_audio().unwrap().is_none());
            assert_eq!(frames(&mut movie), count);
            assert_eq!(movie.metadata().duration.is_some(), full);
            let mut movie = open(&blind, full).unwrap();
            assert!(movie.metadata().video.is_none());
            assert!(movie.diagnostics().video_failure.is_some());
            assert!(movie.next_video().unwrap().is_none());
            assert!(movie.next_audio().unwrap().is_some());
            assert_eq!(movie.metadata().duration.is_some(), full);
        }
        let neither = without(&silent, 0, 11 + 16);
        assert_eq!(
            open(&neither, false).err().unwrap().kind(),
            std::io::ErrorKind::Unsupported
        );
    }
}
