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
        while let Some(frame) = decoder.next_video().unwrap() {
            assert_eq!(frame.y.len(), frame.stride * frame.height as usize);
            assert!(previous.is_none_or(|time| time <= frame.timing.pts));
            first_video.get_or_insert(frame.timing.pts);
            previous = Some(frame.timing.pts);
            video_frames += 1;
        }
        let mut audio_samples = 0_u64;
        previous = None;
        while let Some(block) = decoder.next_audio().unwrap() {
            assert!(block.samples.iter().all(|s| s.is_finite()));
            assert!(previous.is_none_or(|time| time <= block.timing.pts));
            previous = Some(block.timing.pts);
            audio_samples += block.samples.len() as u64;
        }
        assert_eq!(video_frames != 0, metadata.video.is_some());
        assert_eq!(audio_samples != 0, metadata.audio.is_some());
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
