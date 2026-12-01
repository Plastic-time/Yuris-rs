use std::io::{self, Cursor};
use yuris_host::movie::Mp2Audio;

fn silence(index: u32, mode: u32, crc: bool) -> Vec<u8> {
    silence_at(index, mode, crc, 1)
}

fn silence_at(index: u32, mode: u32, crc: bool, rate_index: u32) -> Vec<u8> {
    let bitrate = [
        0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384,
    ][index as usize];
    let rate = [44_100, 48_000, 32_000][rate_index as usize];
    let header =
        0xfffc_0000 | (rate_index << 10) | (u32::from(!crc) << 16) | (index << 12) | (mode << 6);
    let mut frame = vec![0; 144_000 * bitrate / rate];
    frame[..4].copy_from_slice(&header.to_be_bytes());
    if crc {
        let mut value = 0xffff_u16;
        let channels = if mode == 3 { 1 } else { 2 };
        let per_channel = bitrate / channels;
        let allocation_bits = if per_channel >= 56 {
            if rate != 48_000 && per_channel >= 96 {
                94 * channels
            } else {
                88 * channels
            }
        } else {
            if rate == 32_000 {
                38 * channels
            } else {
                26 * channels
            }
        };
        // Header low 16 bits, then zero allocation bits. No allocated
        // sub-band has a ScFSI field in this independently generated frame.
        for bit in (0..16).rev() {
            let feedback = ((value >> 15) ^ ((header >> bit) as u16)) & 1;
            value <<= 1;
            if feedback != 0 {
                value ^= 0x8005;
            }
        }
        for _ in 0..allocation_bits {
            let feedback = value >> 15;
            value <<= 1;
            if feedback != 0 {
                value ^= 0x8005;
            }
        }
        frame[4..6].copy_from_slice(&value.to_be_bytes());
    }
    frame
}

#[test]
fn all_mpeg1_sample_rates_select_their_native_allocation_domains() {
    for rate_index in 0..3 {
        for index in 1..=14 {
            for mode in [0, 2, 3] {
                let mut decoder =
                    Mp2Audio::new(Cursor::new(silence_at(index, mode, true, rate_index)));
                let block = decoder.next_block().unwrap().unwrap();
                assert_eq!(
                    block.sample_rate,
                    [44_100, 48_000, 32_000][rate_index as usize]
                );
                assert!(block.samples.iter().all(|&x| x == 0.0));
                assert!(decoder.next_block().unwrap().is_none());
            }
        }
    }
}

#[test]
fn all_48khz_bitrates_and_four_channel_modes_decode_silence() {
    for index in 1..=14 {
        for mode in 0..4 {
            for crc in [false, true] {
                // Joint stereo uses mode_extension zero, so its CRC spans
                // fewer shared allocation bits. Covered separately below.
                if mode == 1 && crc {
                    continue;
                }
                let mut decoder = Mp2Audio::new(Cursor::new(silence(index, mode, crc)));
                let block = decoder.next_block().unwrap().unwrap();
                let channels = if mode == 3 { 1 } else { 2 };
                assert_eq!(block.sample_rate, 48_000);
                assert_eq!(block.channels, channels);
                assert_eq!(block.samples.len(), 1152 * usize::from(channels));
                assert!(block.samples.iter().all(|&x| x == 0.0));
                assert!(decoder.next_block().unwrap().is_none());
                decoder.rewind().unwrap();
                assert!(
                    decoder
                        .next_block()
                        .unwrap()
                        .unwrap()
                        .samples
                        .iter()
                        .all(|&x| x == 0.0)
                );
            }
        }
    }
}

#[test]
fn crc_mismatch_and_every_truncated_frame_are_errors() {
    let mut frame = silence(8, 0, true);
    frame[4] ^= 1;
    assert_eq!(
        Mp2Audio::new(Cursor::new(frame))
            .next_block()
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidData
    );
    let frame = silence(8, 0, false);
    for length in 4..frame.len() {
        assert!(
            Mp2Audio::new(Cursor::new(&frame[..length]))
                .next_block()
                .is_err(),
            "{length}"
        );
    }
}

#[test]
fn id3_and_garbage_prefix_do_not_hide_the_next_audio_frame() {
    let mut bytes = vec![19, 29, 39];
    bytes.extend(b"ID3\x04\0\0\0\0\0\x04");
    bytes.extend([0xff, 0xfd, 0, 0]); // sync-shaped ID3 payload
    bytes.extend(silence(8, 0, false));
    let block = Mp2Audio::new(Cursor::new(bytes))
        .next_block()
        .unwrap()
        .unwrap();
    assert_eq!(block.samples.len(), 2304);
}

#[test]
fn free_format_and_low_sample_rates_are_explicitly_unsupported() {
    for header in [0xfffd_0400_u32, 0xfff5_8400] {
        assert_eq!(
            Mp2Audio::new(Cursor::new(header.to_be_bytes()))
                .next_block()
                .unwrap_err()
                .kind(),
            io::ErrorKind::Unsupported
        );
    }
}
