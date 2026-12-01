use std::cmp::Ordering;
use yuris_host::movie::MediaTime;

#[test]
fn system_ticks_and_44100_hz_audio_keep_an_exact_common_timebase() {
    let start = MediaTime::new(1234567, 10_000_000).unwrap();
    let end = start.add_units(1152, 44100).unwrap();
    assert_eq!(end.rate(), 4_410_000_000_u64);
    assert_eq!(
        end.checked_sub(start).unwrap(),
        MediaTime::new(1152, 44100).unwrap()
    );
}

#[test]
fn time_keeps_source_units_and_adds_audio_frames_exactly() {
    let time = MediaTime::new(47_911, 90_000).unwrap();
    let next = time.add_units(1152, 44_100).unwrap();
    assert_eq!(next.rate(), 4_410_000);
    assert_eq!(next.ticks(), 47_911 * 49 + 1152 * 100);
    assert_eq!(
        MediaTime::new(1, 2).unwrap(),
        MediaTime::new(50_000, 100_000).unwrap()
    );
    assert_eq!(time.cmp(&next), Ordering::Less);
    assert_eq!(
        next.checked_sub(time).unwrap(),
        MediaTime::new(1152, 44_100).unwrap()
    );
    assert!(MediaTime::new(1, 0).is_err());
    assert!(
        MediaTime::new(i64::MAX, 1)
            .unwrap()
            .add_units(1, 1)
            .is_err()
    );
}
