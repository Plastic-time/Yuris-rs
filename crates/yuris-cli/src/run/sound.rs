use std::collections::BTreeMap;
use std::io;

use encoding_rs::SHIFT_JIS;
use yuris_core::vm::{SoundAsset, SoundFile};
use yuris_host::{AudioDecoder, AudioInfo, probe_stream_audio};

use super::assets::{Assets, ResourceData};

const MAX_AUDIO_BYTES: usize = 512 * 1024 * 1024;
const MAX_DECODED_ENTRIES: usize = 16;
const MAX_DECODED_BYTES: usize = 128 * 1024 * 1024;
const MAX_METADATA_ENTRIES: usize = 8192;
const MAX_METADATA_BYTES: usize = 8 * 1024 * 1024;

pub(super) struct SoundHost {
    version: u32,
    request_247: u8,
    request: u8,
    slots: [u8; 2],
    cfg40: u8,
    metadata: BTreeMap<Vec<u8>, SoundAsset>,
    metadata_bytes: usize,
    /// Most recently used first.
    decoded: Vec<Decoded>,
    /// The file `asset` read last. Whoever plays it need not read it again.
    last: Option<(Vec<u8>, ResourceData)>,
    output: Option<output::Output>,
    #[cfg(any(windows, test))]
    live: Option<live::LiveSound>,
}

struct Decoded {
    name: Vec<u8>,
    decoder: Option<AudioDecoder>,
    frame: u64,
    samples: Vec<i16>,
}

#[cfg(any(windows, test))]
pub(super) mod live;
mod output;

impl SoundHost {
    pub(super) fn new(config: Option<&[u8]>) -> Self {
        let byte = |offset| {
            config
                .and_then(|bytes| bytes.get(offset))
                .copied()
                .unwrap_or(0)
        };
        Self {
            version: 0,
            request_247: byte(0x24),
            request: byte(0x30),
            slots: [byte(0x24), byte(0x25)],
            cfg40: byte(0x40),
            metadata: BTreeMap::new(),
            metadata_bytes: 0,
            decoded: Vec::new(),
            last: None,
            output: None,
            #[cfg(any(windows, test))]
            live: None,
        }
    }

    pub(super) fn script_version(&mut self, version: u32) {
        if self.version != version {
            self.version = version;
            self.metadata.clear();
            self.metadata_bytes = 0;
            self.decoded.clear();
            self.last = None;
        }
    }

    pub(super) fn enabled(&self) -> bool {
        #[cfg(any(windows, test))]
        if let Some(live) = &self.live {
            return live.enabled();
        }
        self.requested()
    }

    fn requested(&self) -> bool {
        let request = if self.version == 247 {
            self.request_247
        } else {
            self.request
        };
        (request as i8) > 0
    }

    pub(super) fn pack_first(&self) -> bool {
        // Standalone 247/290/481 use loose-first lookup. Selected 500 uses
        // that host policy; its native mode writer's provenance remains open.
        // In standalone 555, cfg40=0 selects packs. This host does not register
        // embedded EXE resources, where cfg44 can also affect the order.
        self.version == 555 && self.cfg40 == 0
    }

    fn candidates(&self, name: &[u8]) -> Vec<Vec<u8>> {
        if self.version == 247 {
            return [b"".as_slice(), b".wav", b".ogg"]
                .into_iter()
                .map(|suffix| [name, suffix].concat())
                .collect();
        }
        if extension_type(name) != 0 {
            return vec![name.to_vec()];
        }
        self.slots
            .into_iter()
            .filter_map(|slot| {
                let suffix: &[u8] = match (self.version, slot) {
                    (290, 1) | (481 | 500 | 555, 2) => b".wav",
                    (290, 2) | (481 | 500 | 555, 1) => b".ogg",
                    _ => return None,
                };
                Some([name, suffix].concat())
            })
            .collect()
    }

    pub(super) fn asset(&mut self, assets: &mut Assets, name: &[u8]) -> io::Result<SoundAsset> {
        let name = canonical_name(name)?;
        if let Some(asset) = self.metadata.get(&name) {
            return Ok(asset.clone());
        }
        let mut asset = SoundAsset::Missing;
        for candidate in self.candidates(&name) {
            if candidate.is_empty() {
                continue;
            }
            let data = match assets.read_native_resource(
                &candidate,
                MAX_AUDIO_BYTES,
                self.version,
                self.pack_first(),
            ) {
                Ok(data) => data,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            let file_type = self.file_type(&candidate, &data);
            asset = if source_format(&data.bytes, file_type) {
                probe_stream_audio(&data.bytes)
                    .ok()
                    .and_then(|stream| file_info(&candidate, file_type, &[stream]))
                    .map(SoundAsset::Loaded)
            } else {
                None
            }
            .unwrap_or_else(|| SoundAsset::Invalid {
                name: native_name(&candidate),
                file_type,
            });
            if data.bytes.len() <= MAX_DECODED_BYTES {
                self.last = Some((candidate, data));
            }
            break;
        }
        self.remember(name, asset.clone());
        Ok(asset)
    }

    fn file_type(&self, name: &[u8], data: &ResourceData) -> i8 {
        match (self.version, data.archive_type) {
            (247 | 290, Some(6)) | (481 | 500 | 555, Some(5)) => 2,
            (247 | 290, Some(7)) | (481 | 500 | 555, Some(6)) => 1,
            (_, Some(_)) => 0,
            (247, None) => signature_type(&data.bytes),
            (_, None) => extension_type(name),
        }
    }

    fn remember(&mut self, name: Vec<u8>, asset: SoundAsset) {
        let asset_name = match &asset {
            SoundAsset::Loaded(file) => file.name.len(),
            SoundAsset::Invalid { name, .. } => name.len(),
            SoundAsset::Missing => 0,
        };
        let Some(bytes) = name
            .len()
            .checked_add(asset_name)
            .and_then(|bytes| bytes.checked_add(std::mem::size_of::<SoundAsset>()))
        else {
            return;
        };
        if bytes > MAX_METADATA_BYTES {
            return;
        }
        if self.metadata.len() == MAX_METADATA_ENTRIES
            || self.metadata_bytes > MAX_METADATA_BYTES - bytes
        {
            self.metadata.clear();
            self.metadata_bytes = 0;
        }
        self.metadata_bytes += bytes;
        self.metadata.insert(name, asset);
    }

    /// Playing needs only the metadata. Like the original, which fills half a
    /// ring at first, it does not notice a broken packet further on.
    pub(super) fn prepare(&mut self, assets: &mut Assets, name: &[u8]) -> io::Result<bool> {
        match self.asset(assets, name)? {
            SoundAsset::Loaded(_) => Ok(true),
            SoundAsset::Invalid { .. } => Ok(false),
            SoundAsset::Missing => Err(io::Error::new(
                io::ErrorKind::NotFound,
                "sound asset was not found",
            )),
        }
    }

    /// Keep source parsers and a single frame, rather than entire PCM files.
    /// A decoder retains its packet overlap so sequential DATA queries do not
    /// restart synthesis. Different channels share the same cached frame.
    fn decode(&mut self, assets: &mut Assets, name: &[u8]) -> io::Result<&mut Decoded> {
        let name = canonical_name(name)?;
        if let Some(index) = self.decoded.iter().position(|old| old.name == name) {
            self.decoded[..=index].rotate_right(1);
            // Reading can have grown a decoder.
            self.trim_decoded(MAX_DECODED_BYTES);
            return Ok(&mut self.decoded[0]);
        }
        let decoded = self.read_decoder(assets, name, MAX_AUDIO_BYTES)?;
        self.decoded.insert(0, decoded);
        self.trim_decoded(MAX_DECODED_BYTES);
        Ok(&mut self.decoded[0])
    }

    /// Another decoder of the same file, whose bytes a new one can share.
    fn same_file(&self, name: &[u8]) -> Option<AudioDecoder> {
        let decoded = self.decoded.iter();
        #[cfg(any(windows, test))]
        let decoded = decoded.chain(self.output.iter().flat_map(|output| output.live_decoders()));
        decoded
            .filter(|old| old.name == name)
            .find_map(|old| AudioDecoder::new(old.decoder.as_ref()?.encoded().clone()).ok())
    }

    fn read_decoder(
        &mut self,
        assets: &mut Assets,
        name: Vec<u8>,
        limit: usize,
    ) -> io::Result<Decoded> {
        if let Some(decoder) = self.same_file(&name) {
            return Ok(Decoded::new(name, Some(decoder)));
        }
        let last = self.last.take().filter(|(last, _)| *last == name);
        let data = match last {
            Some((_, data)) if data.bytes.len() <= limit => data,
            _ => assets.read_native_resource(&name, limit, self.version, self.pack_first())?,
        };
        let file_type = self.file_type(&name, &data);
        let decoder = if source_format(&data.bytes, file_type) {
            AudioDecoder::new(data.bytes).ok()
        } else {
            None
        };
        Ok(Decoded::new(name, decoder))
    }

    fn trim_decoded(&mut self, budget: usize) {
        self.decoded.truncate(MAX_DECODED_ENTRIES);
        let mut bytes = 0usize;
        let kept = self
            .decoded
            .iter()
            .take_while(|decoded| {
                bytes = bytes.saturating_add(decoded.resident_bytes());
                bytes <= budget
            })
            .count()
            .max(1);
        self.decoded.truncate(kept);
    }

    pub(super) fn sample(
        &mut self,
        assets: &mut Assets,
        name: &[u8],
        frame: u64,
        channel: u16,
    ) -> io::Result<Option<i16>> {
        let decoded = self.decode(assets, name)?;
        Ok(decoded.sample(frame, channel))
    }
}

impl Decoded {
    fn new(name: Vec<u8>, decoder: Option<AudioDecoder>) -> Self {
        Self {
            name,
            decoder,
            frame: u64::MAX,
            samples: Vec::new(),
        }
    }

    fn resident_bytes(&self) -> usize {
        self.decoder
            .as_ref()
            .map_or(0, AudioDecoder::resident_bytes)
            .saturating_add(self.samples.capacity() * 2)
            .saturating_add(self.name.capacity())
    }

    fn sample(&mut self, frame: u64, channel: u16) -> Option<i16> {
        let decoder = self.decoder.as_mut()?;
        if frame >= decoder.info().frames || channel >= decoder.info().channels {
            return None;
        }
        if frame != self.frame {
            self.frame = u64::MAX;
            self.samples.resize(usize::from(decoder.info().channels), 0);
            if decoder.position() != frame {
                decoder.seek_frame(frame).ok()?;
            }
            if decoder.read_frames(&mut self.samples).ok()? != 1 {
                return None;
            }
            self.frame = frame;
        }
        self.samples.get(usize::from(channel)).copied()
    }
}

fn canonical_name(raw: &[u8]) -> io::Result<Vec<u8>> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "invalid sound asset path");
    if raw.starts_with(b"/")
        || raw.starts_with(b"\\")
        || raw.contains(&b':')
        || raw.contains(&0)
        || SHIFT_JIS
            .decode_without_bom_handling_and_without_replacement(raw)
            .is_none()
    {
        return Err(invalid());
    }
    // Split only single-byte separators. A CP932 trail byte can be 0x5c.
    let mut components = Vec::new();
    let mut start = 0;
    let mut position = 0;
    while position <= raw.len() {
        if position == raw.len() || matches!(raw[position], b'/' | b'\\') {
            let part = &raw[start..position];
            if part == b".." {
                if components.pop().is_none() {
                    return Err(invalid());
                }
            } else if !part.is_empty() && part != b"." {
                components.push(part);
            }
            start = position + 1;
        } else if matches!(raw[position], 0x81..=0x9f | 0xe0..=0xfc) {
            position += 1;
        }
        position += 1;
    }
    let mut name = components.join(&b'/');
    let mut position = 0;
    while position < name.len() {
        if matches!(name[position], 0x81..=0x9f | 0xe0..=0xfc) {
            position += 2;
        } else {
            name[position].make_ascii_lowercase();
            position += 1;
        }
    }
    Ok(name)
}

fn native_name(name: &[u8]) -> Vec<u8> {
    let mut name = name.to_vec();
    let mut position = 0;
    while position < name.len() {
        if matches!(name[position], 0x81..=0x9f | 0xe0..=0xfc) {
            position += 2;
        } else {
            if name[position] == b'/' {
                name[position] = 0x5c;
            }
            position += 1;
        }
    }
    name
}

fn extension_type(name: &[u8]) -> i8 {
    match name.get(name.len().saturating_sub(4)..) {
        Some(extension) if extension.eq_ignore_ascii_case(b".wav") => 2,
        Some(extension) if extension.eq_ignore_ascii_case(b".ogg") => 1,
        _ => 0,
    }
}

fn signature_type(bytes: &[u8]) -> i8 {
    if bytes.starts_with(b"OggS") {
        1
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) != Some(b"AVI ") {
        2
    } else {
        0
    }
}

fn source_format(bytes: &[u8], file_type: i8) -> bool {
    if signature_type(bytes) != file_type || file_type == 0 {
        return false;
    }
    if file_type == 1 {
        return true;
    }
    if bytes.get(8..12) != Some(b"WAVE") {
        return false;
    }
    // Non-PCM WAV uses the original ACM conversion path. The sample corpus
    // contains PCM only; do not report ACM/float sources as codec 0.
    let mut position = 12usize;
    while let Some(header) = bytes.get(position..position.saturating_add(8)) {
        let size = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        let Some(start) = position.checked_add(8) else {
            return false;
        };
        if &header[..4] == b"fmt " {
            return size >= 16 && bytes.get(start..start.saturating_add(2)) == Some(&[1, 0]);
        }
        let Some(next) = start
            .checked_add(size)
            .and_then(|next| next.checked_add(size & 1))
        else {
            return false;
        };
        position = next;
    }
    false
}

fn file_info(name: &[u8], file_type: i8, streams: &[AudioInfo]) -> Option<SoundFile> {
    let [stream] = streams else {
        return None;
    };
    if stream.channels == 0 || stream.sample_rate == 0 {
        return None;
    }
    let duration = (stream.frames as f64 / f64::from(stream.sample_rate) * 1000.0).trunc();
    let total_ms =
        if (-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&duration) {
            duration as i64
        } else {
            i64::MIN
        };
    Some(SoundFile {
        name: native_name(name),
        file_type,
        codec: i8::from(file_type == 1),
        channels: stream.channels,
        bits_per_sample: stream.bits_per_sample,
        sample_rate: stream.sample_rate,
        frames: stream.frames,
        total_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run::Partial;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use yuris_core::vm::SoundFile;

    mod archive_hash {
        include!(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/common/mod.rs"));
    }

    pub(super) struct Scratch(pub(super) PathBuf);

    impl Scratch {
        pub(super) fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let temp = std::env::temp_dir().canonicalize().unwrap();
            loop {
                let number = NEXT.fetch_add(1, Ordering::Relaxed);
                let path = temp.join(format!("yuris-sound-{}-{number}", std::process::id()));
                match fs::create_dir(&path) {
                    Ok(()) => {
                        fs::create_dir(path.join("pac")).unwrap();
                        return Self(path);
                    }
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(error) => panic!("cannot create sound test directory: {error}"),
                }
            }
        }

        pub(super) fn loose(&self, name: &str, data: &[u8]) {
            let path = self.0.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, data).unwrap();
        }

        fn pack(&self, name: &str, members: &[(&[u8], &[u8])]) {
            self.pack_kind(name, members, 5);
        }

        fn pack_kind(&self, name: &str, members: &[(&[u8], &[u8])], file_type: u8) {
            let index_end = 32
                + members
                    .iter()
                    .map(|(name, _)| 27 + name.len())
                    .sum::<usize>();
            let mut bytes = b"YPF\0".to_vec();
            bytes.extend(481u32.to_le_bytes());
            bytes.extend((members.len() as u32).to_le_bytes());
            bytes.extend((index_end as u32).to_le_bytes());
            bytes.resize(32, 0);
            let mut offset = index_end as u64;
            for &(name, data) in members {
                let mut length = name.len() as u8;
                for (a, b) in [
                    (3, 72),
                    (6, 53),
                    (9, 11),
                    (12, 16),
                    (13, 19),
                    (17, 25),
                    (21, 27),
                    (28, 30),
                    (32, 35),
                    (38, 41),
                    (44, 47),
                    (46, 50),
                ] {
                    if length == a {
                        length = b;
                        break;
                    }
                    if length == b {
                        length = a;
                        break;
                    }
                }
                bytes.extend(archive_hash::murmur2(name).to_le_bytes());
                bytes.push(!length);
                bytes.extend(name.iter().map(|byte| byte ^ 0xff));
                bytes.extend([file_type, 0]);
                bytes.extend((data.len() as u32).to_le_bytes());
                bytes.extend((data.len() as u32).to_le_bytes());
                bytes.extend(offset.to_le_bytes());
                bytes.extend(0u32.to_le_bytes());
                offset += data.len() as u64;
            }
            for &(_, data) in members {
                bytes.extend(data);
            }
            fs::write(self.0.join("pac").join(name), bytes).unwrap();
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    pub(super) fn wave(channels: u16, bits: u16, rate: u32, samples: &[u8]) -> Vec<u8> {
        let block = channels * (bits / 8);
        let mut bytes = b"RIFF".to_vec();
        bytes.extend((36 + samples.len() as u32 + (samples.len() as u32 & 1)).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(channels.to_le_bytes());
        bytes.extend(rate.to_le_bytes());
        bytes.extend((rate * u32::from(block)).to_le_bytes());
        bytes.extend(block.to_le_bytes());
        bytes.extend(bits.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((samples.len() as u32).to_le_bytes());
        bytes.extend(samples);
        if samples.len() & 1 != 0 {
            bytes.push(0);
        }
        bytes
    }

    fn config(version: u32, slots: [u8; 4], request: u8, pack_first: bool) -> Vec<u8> {
        let mut bytes = vec![0; 0x50];
        bytes[..4].copy_from_slice(b"YSCF");
        bytes[4..8].copy_from_slice(&version.to_le_bytes());
        bytes[0x24..0x28].copy_from_slice(&slots);
        bytes[if version == 247 { 0x24 } else { 0x30 }] = request;
        // Without embedded resources, cfg40 selects loose before pack.
        bytes[0x40] = u8::from(!pack_first);
        bytes
    }

    pub(super) fn host(version: u32, slots: [u8; 4], pack_first: bool) -> SoundHost {
        let mut host = SoundHost::new(Some(&config(version, slots, 1, pack_first)));
        host.script_version(version);
        host
    }

    pub(super) fn loaded(asset: SoundAsset) -> SoundFile {
        let SoundAsset::Loaded(file) = asset else {
            panic!("expected a loaded sound, got {asset:?}");
        };
        file
    }

    #[test]
    fn sound_metadata_preserves_native_bits_and_samples_are_normalized_before_gain() {
        let dir = Scratch::new();
        dir.loose("tone.wav", &wave(1, 8, 11025, &[0, 127, 128, 255]));
        let mut assets = Assets::new(&dir.0).unwrap();
        let mut host = host(555, [1, 2, 0, 0], false);
        let file = loaded(host.asset(&mut assets, b"tone.wav").unwrap());
        assert_eq!((file.file_type, file.codec), (2, 0));
        assert_eq!(
            (file.channels, file.bits_per_sample, file.sample_rate),
            (1, 8, 11025)
        );
        assert_eq!((file.frames, file.total_ms), (4, 0));
        for (frame, expected) in [(0, -32768), (1, -256), (2, 0), (3, 32512)] {
            assert_eq!(
                host.sample(&mut assets, &file.name, frame, 0).unwrap(),
                Some(expected)
            );
        }
        assert_eq!(host.sample(&mut assets, &file.name, 4, 0).unwrap(), None);
        assert_eq!(host.sample(&mut assets, &file.name, 0, 1).unwrap(), None);
    }

    #[test]
    fn sound_prepare_reads_metadata_and_reports_codec_failure_separately_from_access_errors() {
        let dir = Scratch::new();
        dir.loose("tone.wav", &wave(1, 16, 1000, &19i16.to_le_bytes()));
        dir.loose("bad.wav", b"broken wave");
        let mut assets = Assets::new(&dir.0).unwrap();
        let mut host = host(555, [1, 2, 0, 0], false);
        let file = loaded(host.asset(&mut assets, b"tone.wav").unwrap());
        assert!(host.prepare(&mut assets, &file.name).unwrap());
        assert!(host.decoded.is_empty());
        host.sample(&mut assets, &file.name, 0, 0).unwrap();
        fs::remove_file(dir.0.join("tone.wav")).unwrap();
        assert!(host.prepare(&mut assets, &file.name).unwrap());
        assert_eq!(
            host.sample(&mut assets, &file.name, 0, 0).unwrap(),
            Some(19)
        );
        assert!(!host.prepare(&mut assets, b"bad.wav").unwrap());
        assert_eq!(
            host.prepare(&mut assets, b"missing.wav")
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn sound_levels_keep_a_few_recent_sources_decoded() {
        let dir = Scratch::new();
        let mut assets = Assets::new(&dir.0).unwrap();
        let mut host = host(555, [1, 2, 0, 0], false);
        let mut name = b"0.wav".to_vec();
        for index in 0..=MAX_DECODED_ENTRIES {
            name[0] = b'a' + index as u8;
            let path = String::from_utf8(name.clone()).unwrap();
            dir.loose(&path, &wave(1, 16, 1000, &(index as i16).to_le_bytes()));
        }
        let mut sample = |index: usize| {
            name[0] = b'a' + index as u8;
            host.sample(&mut assets, &name, 0, 0)
        };
        for index in 0..MAX_DECODED_ENTRIES {
            assert_eq!(sample(index).unwrap(), Some(index as i16));
        }
        // Using the oldest entry makes the second oldest the one to drop.
        assert_eq!(sample(0).unwrap(), Some(0));
        let last = MAX_DECODED_ENTRIES;
        assert_eq!(sample(last).unwrap(), Some(last as i16));
        for index in 0..=last {
            let name = char::from(b'a' + index as u8);
            fs::remove_file(dir.0.join(format!("{name}.wav"))).unwrap();
        }
        for index in [0, last] {
            assert_eq!(sample(index).unwrap(), Some(index as i16));
        }
        assert!(sample(1).is_err());
        host.script_version(481);
        assert!(host.sample(&mut assets, b"a.wav", 0, 0).is_err());
    }

    #[test]
    fn the_file_that_was_probed_is_not_read_again_to_play_it() {
        let dir = Scratch::new();
        let mut assets = Assets::new(&dir.0).unwrap();
        let mut host = host(555, [1, 2, 0, 0], false);
        for (name, value) in [("a.wav", 5i16), ("b.wav", 6)] {
            dir.loose(name, &wave(1, 16, 1000, &value.to_le_bytes()));
            host.asset(&mut assets, name.as_bytes()).unwrap();
            fs::remove_file(dir.0.join(name)).unwrap();
        }
        // Only the last one is kept, and only until it is used.
        assert!(host.sample(&mut assets, b"a.wav", 0, 0).is_err());
        assert!(host.sample(&mut assets, b"b.wav", 0, 0).is_err());
        dir.loose("c.wav", &wave(1, 16, 1000, &[7, 0]));
        host.asset(&mut assets, b"c.wav").unwrap();
        fs::remove_file(dir.0.join("c.wav")).unwrap();
        assert_eq!(host.sample(&mut assets, b"c.wav", 0, 0).unwrap(), Some(7));
        assert!(host.last.is_none());
        // A decoder that is still held shares its bytes with a new one.
        assert!(host.read_decoder(&mut assets, b"c.wav".to_vec(), 0).is_ok());
        host.decoded.clear();
        assert!(
            host.read_decoder(&mut assets, b"c.wav".to_vec(), 99)
                .is_err()
        );
        dir.loose("e.wav", &wave(1, 16, 1000, &[7, 0]));
        host.asset(&mut assets, b"e.wav").unwrap();
        assert!(
            host.read_decoder(&mut assets, b"e.wav".to_vec(), 9)
                .is_err()
        );
        // Another version may look for the file elsewhere.
        dir.loose("d.wav", &wave(1, 16, 1000, &[7, 0]));
        host.asset(&mut assets, b"d.wav").unwrap();
        fs::remove_file(dir.0.join("d.wav")).unwrap();
        host.script_version(481);
        assert!(host.sample(&mut assets, b"d.wav", 0, 0).is_err());
    }

    #[test]
    fn sound_stream_cache_charges_all_resident_bytes_and_keeps_its_newest_entry() {
        let dir = Scratch::new();
        for name in ["old.wav", "new.wav"] {
            dir.loose(name, &wave(1, 16, 1000, &7i16.to_le_bytes()));
        }
        let mut assets = Assets::new(&dir.0).unwrap();
        let mut host = host(555, [1, 2, 0, 0], false);
        host.sample(&mut assets, b"old.wav", 0, 0).unwrap();
        host.sample(&mut assets, b"new.wav", 0, 0).unwrap();
        let mut bytes = 0;
        for decoded in &mut host.decoded {
            decoded.samples = vec![0; 1000];
            let held = decoded.decoder.as_ref().unwrap().resident_bytes()
                + decoded.samples.capacity() * 2
                + decoded.name.capacity();
            assert_eq!(decoded.resident_bytes(), held);
            bytes += held;
        }
        host.trim_decoded(bytes);
        assert_eq!(host.decoded.len(), 2);
        host.trim_decoded(bytes - 1);
        assert_eq!(host.decoded.len(), 1);
        assert_eq!(host.decoded[0].name, b"new.wav");
        host.trim_decoded(0);
        assert_eq!(host.decoded.len(), 1);
    }

    #[test]
    fn sound_metadata_cache_limits_entries_and_resets_accounting_after_clear() {
        let mut host = SoundHost::new(None);
        let entry_bytes = std::mem::size_of::<usize>() + std::mem::size_of::<SoundAsset>();
        for index in 0..MAX_METADATA_ENTRIES {
            host.remember(index.to_le_bytes().to_vec(), SoundAsset::Missing);
        }
        assert_eq!(host.metadata.len(), MAX_METADATA_ENTRIES);
        assert_eq!(host.metadata_bytes, MAX_METADATA_ENTRIES * entry_bytes);
        let key = MAX_METADATA_ENTRIES.to_le_bytes().to_vec();
        host.remember(key.clone(), SoundAsset::Missing);
        assert_eq!(host.metadata.len(), 1);
        assert_eq!(host.metadata_bytes, entry_bytes);
        assert!(host.metadata.contains_key(&key));
        assert!(!host.metadata.contains_key(0usize.to_le_bytes().as_slice()));
    }

    #[test]
    fn sound_metadata_cache_limits_payload_bytes_and_skips_oversized_entries() {
        let mut host = SoundHost::new(None);
        let entry_bytes = 1 + std::mem::size_of::<SoundAsset>();
        host.remember(
            b"a".to_vec(),
            SoundAsset::Invalid {
                name: vec![b'x'; MAX_METADATA_BYTES - entry_bytes],
                file_type: 1,
            },
        );
        assert_eq!(host.metadata.len(), 1);
        assert_eq!(host.metadata_bytes, MAX_METADATA_BYTES);
        host.remember(b"b".to_vec(), SoundAsset::Missing);
        assert_eq!(host.metadata.len(), 1);
        assert_eq!(host.metadata_bytes, entry_bytes);
        assert!(!host.metadata.contains_key(b"a".as_slice()));
        assert!(host.metadata.contains_key(b"b".as_slice()));
        host.remember(vec![b'x'; MAX_METADATA_BYTES], SoundAsset::Missing);
        assert_eq!(host.metadata.len(), 1);
        assert_eq!(host.metadata_bytes, entry_bytes);
        assert!(host.metadata.contains_key(b"b".as_slice()));
    }

    #[test]
    fn sound_stereo_samples_and_native_duration_use_source_frames() {
        let dir = Scratch::new();
        let samples: Vec<u8> = [7i16, -19, 300, -32768]
            .into_iter()
            .flat_map(i16::to_le_bytes)
            .collect();
        dir.loose("stereo.wav", &wave(2, 16, 1000, &samples));
        let mut assets = Assets::new(&dir.0).unwrap();
        let mut host = host(481, [1, 2, 0, 0], false);
        let file = loaded(host.asset(&mut assets, b"stereo").unwrap());
        assert_eq!(file.name, b"stereo.wav");
        assert_eq!(
            (file.frames, file.total_ms, file.bits_per_sample),
            (2, 2, 16)
        );
        assert_eq!(
            host.sample(&mut assets, &file.name, 0, 1).unwrap(),
            Some(-19)
        );
        assert_eq!(
            host.sample(&mut assets, &file.name, 1, 0).unwrap(),
            Some(300)
        );
        assert_eq!(
            host.sample(&mut assets, &file.name, 1, 1).unwrap(),
            Some(-32768)
        );
    }

    /// One channel at 1000 Hz, 91 silent frames.
    pub(in crate::run::sound) const OGG: &[u8] =
        b"OggS\0\x02\0\0\0\0\0\0\0\0\x01\0\0\0\0\0\0\0\xe2\xa15\xe7\x01\x1e\x01vorbis\0\0\0\0\
        \x01\xe8\x03\0\0\0\0\0\0\0\0\0\0\0\0\0\0v\x01OggS\0\0\0\0\0\0\0\0\0\0\x01\0\0\0\x01\
        \0\0\0\xb6N\xe6\xe3\x02\x108\x03vorbis\0\0\0\0\0\0\0\0\x01\x05vorbis\0BCV\x01\0\x01\
        \0\0\0\0\0\0\x80\0\0\x80\x01\x02\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\x10\0\0\0\0\0\
        \x08\0\0\0\0\x10OggS\0\x04[\0\0\0\0\0\0\0\x01\0\0\0\x02\0\0\0\xa5\xbfM\xad\x03\x01\
        \x01\x01\0\x02\0";

    #[test]
    fn sound_archive_kinds_and_suffix_slots_follow_the_version() {
        for (version, wave_kind, ogg_kind) in [
            (247, 6, 7),
            (290, 6, 7),
            (481, 5, 6),
            (500, 5, 6),
            (555, 5, 6),
        ] {
            let dir = Scratch::new();
            let pcm = wave(1, 16, 1000, &7i16.to_le_bytes());
            dir.pack_kind(
                "ogg.ypf",
                &[(b"voice.ogg", OGG), (b"both.ogg", OGG)],
                ogg_kind,
            );
            dir.pack_kind(
                "wave.ypf",
                &[(b"tone.wav", &pcm), (b"both.wav", &pcm)],
                wave_kind,
            );
            dir.pack_kind("mixed.ypf", &[(b"mixed.ogg", OGG)], wave_kind);
            let mut assets = Assets::new(&dir.0).unwrap();
            let (first, second) = if version == 290 { (2, 1) } else { (1, 2) };
            let mut ogg_first = host(version, [first, second, 0, 0], true);
            let voice = loaded(ogg_first.asset(&mut assets, b"voice").unwrap());
            assert_eq!(voice.name, b"voice.ogg");
            assert_eq!((voice.file_type, voice.codec, voice.frames), (1, 1, 91));
            assert_eq!((voice.total_ms, voice.bits_per_sample), (91, 16));
            let tone = loaded(ogg_first.asset(&mut assets, b"tone").unwrap());
            assert_eq!((tone.name, tone.file_type), (b"tone.wav".to_vec(), 2));
            // The kind comes from the archive, not from the name or bytes.
            assert_eq!(
                ogg_first.asset(&mut assets, b"mixed.ogg").unwrap(),
                SoundAsset::Invalid {
                    name: b"mixed.ogg".to_vec(),
                    file_type: 2,
                }
            );
            let both = loaded(ogg_first.asset(&mut assets, b"both").unwrap());
            let mut wave_first = host(version, [second, first, 0, 0], true);
            let other = loaded(wave_first.asset(&mut assets, b"both").unwrap());
            if version == 247 {
                assert_eq!((both.file_type, other.file_type), (2, 2));
            } else {
                assert_eq!((both.file_type, other.file_type), (1, 2));
            }
            assert_eq!(
                ogg_first.sample(&mut assets, &voice.name, 90, 0).unwrap(),
                Some(0)
            );
            assert_eq!(
                ogg_first.sample(&mut assets, &voice.name, 91, 0).unwrap(),
                None
            );
        }
    }

    #[test]
    fn sound_caches_do_not_outlive_the_script_version() {
        let dir = Scratch::new();
        let pcm = wave(1, 16, 1000, &7i16.to_le_bytes());
        dir.pack_kind("wave.ypf", &[(b"tone.wav", &pcm)], 6);
        let mut assets = Assets::new(&dir.0).unwrap();
        let mut host = host(290, [1, 2, 0, 0], true);
        loaded(host.asset(&mut assets, b"tone.wav").unwrap());
        host.script_version(290);
        assert_eq!(host.metadata.len(), 1);
        // Kind 6 is an Ogg from 481 onward.
        host.script_version(481);
        assert_eq!(
            host.asset(&mut assets, b"tone.wav").unwrap(),
            SoundAsset::Invalid {
                name: b"tone.wav".to_vec(),
                file_type: 1,
            }
        );
    }

    #[test]
    fn sound_names_keep_trailing_bytes_that_look_like_upper_case() {
        let dir = Scratch::new();
        dir.loose("\u{30a2}.wav", &wave(1, 16, 1000, &31i16.to_le_bytes()));
        let mut assets = Assets::new(&dir.0).unwrap();
        let mut host = host(555, [1, 2, 0, 0], false);
        let file = loaded(host.asset(&mut assets, b"\x83A.WAV").unwrap());
        assert_eq!(file.name, b"\x83A.wav");
        assert_eq!(
            host.sample(&mut assets, &file.name, 0, 0).unwrap(),
            Some(31)
        );
    }

    #[test]
    fn sound_waves_are_pcm_and_skip_padded_chunks() {
        let dir = Scratch::new();
        let mut padded = wave(1, 16, 1000, &7i16.to_le_bytes());
        padded.splice(12..12, *b"LIST\x03\0\0\0abc\0");
        let size = padded.len() as u32 - 8;
        padded[4..8].copy_from_slice(&size.to_le_bytes());
        dir.loose("padded.wav", &padded);
        let mut float = wave(1, 32, 1000, &0.5f32.to_le_bytes());
        float[20] = 3;
        dir.loose("float.wav", &float);
        let mut assets = Assets::new(&dir.0).unwrap();
        let mut host = host(555, [1, 2, 0, 0], false);
        assert_eq!(
            loaded(host.asset(&mut assets, b"padded.wav").unwrap()).frames,
            1
        );
        assert_eq!(
            host.asset(&mut assets, b"float.wav").unwrap(),
            SoundAsset::Invalid {
                name: b"float.wav".to_vec(),
                file_type: 2,
            }
        );
        assert_eq!(host.sample(&mut assets, b"float.wav", 0, 0).unwrap(), None);
        assert!(!host.prepare(&mut assets, b"float.wav").unwrap());
    }

    #[test]
    fn sound_sources_are_bounded_files() {
        let dir = Scratch::new();
        let pcm = wave(1, 16, 1000, &7i16.to_le_bytes());
        dir.loose("loose.wav", &pcm);
        fs::create_dir(dir.0.join("folder.wav")).unwrap();
        dir.pack("pack.ypf", &[(b"packed.wav", &pcm), (b"folder.wav", &pcm)]);
        let mut assets = Assets::new(&dir.0).unwrap();
        for name in [b"loose.wav".as_slice(), b"packed.wav"] {
            assert!(
                assets
                    .read_native_resource(name, pcm.len(), 555, false)
                    .is_ok()
            );
            assert_eq!(
                assets
                    .read_native_resource(name, pcm.len() - 1, 555, false)
                    .err()
                    .unwrap()
                    .kind(),
                io::ErrorKind::InvalidData
            );
        }
        // A directory does not hide the packed file.
        let found = assets.read_native_resource(b"folder.wav", pcm.len(), 555, false);
        assert_eq!(found.unwrap().archive_type, Some(5));
    }

    #[test]
    fn sound_names_the_file_system_cannot_hold_are_missing() {
        let dir = Scratch::new();
        dir.loose("tone.wav", &wave(1, 16, 1000, &7i16.to_le_bytes()));
        let mut assets = Assets::new(&dir.0).unwrap();
        for name in [b"to?ne".to_vec(), b"*/tone".to_vec(), vec![b'x'; 300]] {
            for version in [247, 290, 481, 500, 555] {
                let found = host(version, [1, 2, 0, 0], false).asset(&mut assets, &name);
                assert!(matches!(found.unwrap(), SoundAsset::Missing));
            }
        }
    }

    #[test]
    fn sound_extension_order_is_versioned_and_stops_at_a_found_invalid_candidate() {
        let dir = Scratch::new();
        let pcm = wave(1, 16, 1000, &7i16.to_le_bytes());
        dir.loose("tone.wav", &pcm);
        dir.loose("tone.ogg", b"invalid ogg");
        let mut assets = Assets::new(&dir.0).unwrap();
        for version in [247, 290] {
            let mut host = host(version, [1, 2, 0, 0], false);
            assert_eq!(
                loaded(host.asset(&mut assets, b"tone").unwrap()).name,
                b"tone.wav"
            );
        }
        for version in [481, 500, 555] {
            let mut host = host(version, [1, 2, 0, 0], false);
            assert_eq!(
                host.asset(&mut assets, b"tone").unwrap(),
                SoundAsset::Invalid {
                    name: b"tone.ogg".to_vec(),
                    file_type: 1,
                }
            );
        }
        let mut reverse = host(555, [2, 1, 0, 0], false);
        assert_eq!(
            loaded(reverse.asset(&mut assets, b"tone").unwrap()).name,
            b"tone.wav"
        );
        let mut disabled_slots = host(555, [0, 0, 2, 1], false);
        assert_eq!(
            disabled_slots.asset(&mut assets, b"tone").unwrap(),
            SoundAsset::Missing
        );
        assert!(matches!(
            disabled_slots.asset(&mut assets, b"tone.wav").unwrap(),
            SoundAsset::Loaded(_)
        ));
    }

    #[test]
    fn sound_empty_file_names_still_try_native_suffix_candidates() {
        let dir = Scratch::new();
        let mut assets = Assets::new(&dir.0).unwrap();
        let mut empty = host(247, [1, 2, 0, 0], false);
        let asset = empty.asset(&mut assets, b"");
        assert!(asset.is_ok());
        assert_eq!(asset.unwrap(), SoundAsset::Missing);

        dir.loose(".wav", &wave(1, 16, 1000, &23i16.to_le_bytes()));
        let mut suffix = host(247, [1, 2, 0, 0], false);
        let asset = suffix.asset(&mut assets, b"");
        assert!(matches!(&asset, Ok(SoundAsset::Loaded(_))));
        let file = loaded(asset.unwrap());
        assert_eq!(file.name, b".wav");
        assert_eq!(
            suffix.sample(&mut assets, &file.name, 0, 0).unwrap(),
            Some(23)
        );
    }

    #[test]
    fn sound_parent_components_can_resolve_inside_the_asset_root() {
        let dir = Scratch::new();
        dir.loose("voice/tone.wav", &wave(1, 16, 1000, &29i16.to_le_bytes()));
        let mut assets = Assets::new(&dir.0).unwrap();
        let mut host = host(290, [1, 2, 0, 0], false);
        let asset = host.asset(&mut assets, b"se//../voice/TONE");
        assert!(matches!(&asset, Ok(SoundAsset::Loaded(_))));
        let file = loaded(asset.unwrap());
        assert_eq!(file.name, b"voice\\tone.wav");
        assert_eq!(
            host.sample(&mut assets, &file.name, 0, 0).unwrap(),
            Some(29)
        );
        let asset = host.asset(&mut assets, b"se//../voice/missing");
        assert!(asset.is_ok());
        assert_eq!(asset.unwrap(), SoundAsset::Missing);
        for path in [
            b"../voice/tone".as_slice(),
            b"se//../../voice/tone",
            b"/se//../voice/tone",
            b"\\se//../voice/tone",
            b"C:se//../voice/tone",
            b"se\0//../voice/tone",
            b"\x81\x7f/../voice/tone",
        ] {
            assert!(host.asset(&mut assets, path).is_err());
        }
    }

    #[test]
    fn sound_247_tries_the_exact_name_before_suffixes_and_modern_files_follow_extension_type() {
        let dir = Scratch::new();
        let pcm = wave(1, 8, 1000, &[128, 129]);
        dir.loose("bare", &pcm);
        dir.loose("bare.wav", b"broken");
        dir.loose("wrong.ogg", &pcm);
        dir.loose("riff", b"RIFF\x08\0\0\0JUNK....");
        dir.loose("avi", b"RIFF\x08\0\0\0AVI ....");
        let mut assets = Assets::new(&dir.0).unwrap();
        let mut legacy = host(247, [1, 2, 0, 0], false);
        assert_eq!(
            loaded(legacy.asset(&mut assets, b"bare").unwrap()).name,
            b"bare"
        );
        for (name, file_type) in [(b"riff".as_slice(), 2), (b"avi".as_slice(), 0)] {
            assert_eq!(
                legacy.asset(&mut assets, name).unwrap(),
                SoundAsset::Invalid {
                    name: name.to_vec(),
                    file_type,
                }
            );
        }
        let mut modern = host(555, [1, 2, 0, 0], false);
        assert_eq!(
            modern.asset(&mut assets, b"bare").unwrap(),
            SoundAsset::Invalid {
                name: b"bare.wav".to_vec(),
                file_type: 2,
            }
        );
        assert_eq!(
            modern.asset(&mut assets, b"wrong.ogg").unwrap(),
            SoundAsset::Invalid {
                name: b"wrong.ogg".to_vec(),
                file_type: 1,
            }
        );
        assert_eq!(
            modern.asset(&mut assets, b"missing").unwrap(),
            SoundAsset::Missing
        );
        let packed = Scratch::new();
        packed.pack_kind("voice.ypf", &[(b"tone.wav", &pcm)], 3);
        let mut assets = Assets::new(&packed.0).unwrap();
        let mut modern = host(555, [1, 2, 0, 0], true);
        assert_eq!(
            modern.asset(&mut assets, b"tone.wav").unwrap(),
            SoundAsset::Invalid {
                name: b"tone.wav".to_vec(),
                file_type: 0,
            }
        );
    }

    #[test]
    fn sound_source_order_uses_config_and_fixed_update_archive_precedence() {
        let base = wave(1, 16, 1000, &1i16.to_le_bytes());
        let one = wave(1, 16, 2000, &2i16.to_le_bytes());
        let three = wave(1, 16, 3000, &3i16.to_le_bytes());
        let loose = wave(1, 16, 4000, &4i16.to_le_bytes());
        let loose_only = Scratch::new();
        fs::remove_dir(loose_only.0.join("pac")).unwrap();
        loose_only.loose("tone.wav", &loose);
        let mut assets = Assets::new(&loose_only.0).unwrap();
        let mut packed = host(555, [1, 2, 0, 0], true);
        let asset = packed.asset(&mut assets, b"tone.wav");
        assert!(
            matches!(&asset, Ok(SoundAsset::Loaded(file)) if file.sample_rate == 4000),
            "loose-only sound lookup: {asset:?}"
        );
        for version in [247, 290, 481, 500, 555] {
            let dir = Scratch::new();
            let kind = if version <= 290 { 6 } else { 5 };
            dir.pack_kind("voice.ypf", &[(b"tone.wav", &base)], kind);
            dir.pack_kind("update1.ypf", &[(b"tone.wav", &one)], kind);
            dir.pack_kind("update3.ypf", &[(b"tone.wav", &three)], kind);
            let mut assets = Assets::new(&dir.0).unwrap();
            let mut packed = host(version, [1, 2, 0, 0], true);
            if version == 247 {
                assert!(packed.asset(&mut assets, b"tone.wav").is_err());
            } else {
                assert_eq!(
                    loaded(packed.asset(&mut assets, b"tone.wav").unwrap()).sample_rate,
                    3000
                );
            }
            // The existing image/asset reader still selects sorted-first.
            assert_eq!(assets.read(b"tone.wav", 4096).unwrap(), one);
            dir.loose("tone.wav", &loose);
            let mut preferred_pack = host(version, [1, 2, 0, 0], true);
            let expected = if version == 555 { 3000 } else { 4000 };
            assert_eq!(
                loaded(preferred_pack.asset(&mut assets, b"tone.wav").unwrap()).sample_rate,
                expected
            );
            let mut preferred_loose = host(version, [1, 2, 0, 0], false);
            assert_eq!(
                loaded(preferred_loose.asset(&mut assets, b"tone.wav").unwrap()).sample_rate,
                4000
            );
            // The image reader retains its existing loose-first behavior.
            assert_eq!(assets.read(b"tone.wav", 4096).unwrap(), loose);
        }
    }

    #[test]
    fn sound_base_archive_collisions_are_rejected_and_247_has_no_update_override() {
        let dir = Scratch::new();
        let pcm = wave(1, 8, 1000, &[128, 129]);
        dir.pack("a.ypf", &[(b"tone.wav", &pcm)]);
        dir.pack("b.ypf", &[(b"tone.wav", &pcm)]);
        let mut assets = Assets::new(&dir.0).unwrap();
        let mut modern = host(555, [1, 2, 0, 0], true);
        assert!(modern.asset(&mut assets, b"tone.wav").is_err());
        drop(assets);
        fs::rename(dir.0.join("pac/b.ypf"), dir.0.join("pac/update1.ypf")).unwrap();
        let mut assets = Assets::new(&dir.0).unwrap();
        let mut legacy = host(247, [1, 2, 0, 0], true);
        assert!(legacy.asset(&mut assets, b"tone.wav").is_err());
        let mut modern = host(555, [1, 2, 0, 0], true);
        assert!(matches!(
            modern.asset(&mut assets, b"tone.wav").unwrap(),
            SoundAsset::Loaded(_)
        ));
        drop(assets);
        fs::rename(dir.0.join("pac/update1.ypf"), dir.0.join("pac/update9.ypf")).unwrap();
        let mut assets = Assets::new(&dir.0).unwrap();
        let mut ninth = host(555, [1, 2, 0, 0], true);
        assert!(matches!(
            ninth.asset(&mut assets, b"tone.wav").unwrap(),
            SoundAsset::Loaded(_)
        ));
        drop(assets);
        fs::rename(
            dir.0.join("pac/update9.ypf"),
            dir.0.join("pac/update10.ypf"),
        )
        .unwrap();
        let mut assets = Assets::new(&dir.0).unwrap();
        let mut tenth = host(555, [1, 2, 0, 0], true);
        assert!(tenth.asset(&mut assets, b"tone.wav").is_err());
    }

    #[test]
    fn sound_configuration_uses_native_request_byte_and_rejects_unsafe_paths() {
        for version in [247, 290, 481, 500, 555] {
            for request in [0, 1, 2, 255] {
                let mut host = SoundHost::new(Some(&config(version, [1, 2, 0, 0], request, false)));
                host.script_version(version);
                assert_eq!(host.enabled(), (request as i8) > 0, "{version}/{request}");
            }
        }
        let dir = Scratch::new();
        let mut assets = Assets::new(&dir.0).unwrap();
        let mut host = host(555, [1, 2, 0, 0], false);
        dir.loose("Vo/ソ.wav", &wave(1, 16, 1000, &73i16.to_le_bytes()));
        let file = loaded(host.asset(&mut assets, b"VO/\x83\x5c.WAV").unwrap());
        assert_eq!(file.name, b"vo\x5c\x83\x5c.wav");
        assert_eq!(
            host.sample(&mut assets, &file.name, 0, 0).unwrap(),
            Some(73)
        );
        for path in [
            b"../tone.wav".as_slice(),
            b"C:outside.wav",
            b"/outside.wav",
            b"bad\0.wav",
        ] {
            assert!(host.asset(&mut assets, path).is_err(), "{path:?}");
        }
        let mut absent = SoundHost::new(None);
        absent.script_version(555);
        assert!(!absent.enabled());
    }

    #[test]
    fn sound_native_metadata_rejects_chains_and_uses_f64_duration_truncation() {
        let info = AudioInfo {
            sample_rate: 44100,
            channels: 2,
            bits_per_sample: 16,
            frames: 1001,
            comments: Vec::new(),
        };
        let file = file_info(b"tone.ogg", 1, std::slice::from_ref(&info)).unwrap();
        assert_eq!((file.frames, file.total_ms, file.codec), (1001, 22, 1));
        assert!(file_info(b"chain.ogg", 1, &[info.clone(), info]).is_none());
        assert!(file_info(b"empty.ogg", 1, &[]).is_none());
    }

    #[test]
    fn sound_output_copies_unaligned_source_bytes_and_raw_zero_padding() {
        use yuris_core::vm::{SoundBuffer, SoundOutput};
        let dir = Scratch::new();
        dir.loose(
            "tone.wav",
            &wave(1, 16, 1000, &[0x35, 0x12, 0x98, 0xed, 7, 0x80]),
        );
        let mut assets = Assets::new(&dir.0).unwrap();
        let mut host = host(555, [1, 2, 0, 0], false);
        let file = loaded(host.asset(&mut assets, b"tone.wav").unwrap());
        let wav = dir.0.join("export.wav");
        host.export(Partial::unchecked(wav.clone()).unwrap())
            .unwrap();
        for operation in [
            SoundBuffer::Create {
                file: &file,
                bytes: 6,
                private_wave: false,
            },
            SoundBuffer::Write {
                offset: 0,
                source: Some(1),
                bytes: 5,
            },
            SoundBuffer::Write {
                offset: 5,
                source: None,
                bytes: 1,
            },
            SoundBuffer::Frequency(44100),
            SoundBuffer::Play {
                reserved: 0,
                priority: 0,
                flags: 1,
            },
        ] {
            if let SoundBuffer::Write {
                source: Some(source),
                bytes,
                ..
            } = operation
            {
                assert!(
                    host.output_read(&mut assets, &file.name, source, bytes)
                        .unwrap()
                );
            }
            host.output(SoundOutput::Buffer {
                id: b"x",
                operation,
            })
            .unwrap();
        }
        host.output(SoundOutput::Interval {
            audio_ms: 1,
            game_ms: 1,
        })
        .unwrap();
        host.output(SoundOutput::Advance { audio_ms: 1 }).unwrap();
        assert_eq!(host.cursor(b"x").unwrap().bytes, 4);
        host.finish_output().unwrap().unwrap().keep().unwrap();
        let bytes = fs::read(wav).unwrap();
        assert_eq!(bytes.len(), 44 + 45 * 4);
        // Raw ring bytes are 12 98 ed 07 80 00, interpreted as signed16.
        let expected = [-26606i16, 2029, 128];
        for (index, frame) in bytes[44..].as_chunks::<4>().0.iter().enumerate() {
            assert_eq!(
                i16::from_le_bytes([frame[0], frame[1]]),
                expected[index % 3]
            );
            assert_eq!(
                i16::from_le_bytes([frame[2], frame[3]]),
                expected[index % 3]
            );
        }
    }

    #[test]
    fn sound_output_defers_damage_and_distinguishes_codec_failure_from_asset_io() {
        use yuris_core::vm::{SoundBuffer, SoundOutput};
        let dir = Scratch::new();
        dir.loose("tone.wav", &wave(1, 16, 1000, &73i16.to_le_bytes()));
        // The last header page is repeated, so its number is out of order.
        let mut broken = OGG.to_vec();
        let starts: Vec<usize> = broken
            .windows(4)
            .enumerate()
            .filter_map(|(at, bytes)| (bytes == b"OggS").then_some(at))
            .collect();
        let [.., header, audio] = starts[..] else {
            unreachable!()
        };
        broken.splice(audio..audio, OGG[header..audio].iter().copied());
        dir.loose("broken.ogg", &broken);
        let mut assets = Assets::new(&dir.0).unwrap();
        let mut host = host(555, [1, 2, 0, 0], false);
        let bad = loaded(host.asset(&mut assets, b"broken.ogg").unwrap());
        assert_eq!(bad.frames, 91);
        assert!(host.prepare(&mut assets, &bad.name).unwrap());
        assert!(host.decoded.is_empty());
        host.export(Partial::unchecked(dir.0.join("bad.wav")).unwrap())
            .unwrap();
        assert!(host.output_read(&mut assets, b"tone.wav", 0, 2).unwrap());
        assert!(!host.output_read(&mut assets, &bad.name, 0, 2).unwrap());
        let good = loaded(host.asset(&mut assets, b"tone.wav").unwrap());
        host.output(SoundOutput::Buffer {
            id: b"x",
            operation: SoundBuffer::Create {
                file: &good,
                bytes: 2,
                private_wave: false,
            },
        })
        .unwrap();
        // A failed prefill discards even its previously accepted prefix.
        assert!(
            host.output(SoundOutput::Buffer {
                id: b"x",
                operation: SoundBuffer::Write {
                    offset: 0,
                    source: Some(0),
                    bytes: 2
                }
            })
            .is_err()
        );
        assert_eq!(host.sample(&mut assets, &bad.name, 0, 0).unwrap(), None);
        assert_eq!(
            host.output_read(&mut assets, b"missing.ogg", 0, 2)
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
        assert!(host.cursor(b"x").is_some());
        host.dispose_output(b"x");
        assert_eq!(host.cursor(b"x"), None);
        // Removed failed-prefill objects must not exhaust the live-ring cap.
        for id in 0..4097_u32 {
            let id = id.to_le_bytes();
            host.output(SoundOutput::Buffer {
                id: &id,
                operation: SoundBuffer::Create {
                    file: &good,
                    bytes: 2,
                    private_wave: false,
                },
            })
            .unwrap();
            host.dispose_output(&id);
        }
        host.finish_output().unwrap().unwrap().keep().unwrap();
    }

    #[test]
    fn data_starts_at_a_requested_frame_and_retains_exactly_sixteen_recent_sources() {
        let dir = Scratch::new();
        for index in 0..18_i16 {
            let data = [1001 + index, -2003 - index, 3007 + index]
                .into_iter()
                .flat_map(i16::to_le_bytes)
                .collect::<Vec<_>>();
            dir.loose(&format!("s{index}.wav"), &wave(1, 16, 1000, &data));
        }
        let mut assets = Assets::new(&dir.0).unwrap();
        let mut host = host(555, [1, 2, 0, 0], false);
        for index in 0..18_i16 {
            let name = format!("s{index}.wav");
            assert_eq!(
                host.sample(&mut assets, name.as_bytes(), 1, 0).unwrap(),
                Some(-2003 - index)
            );
            assert_eq!(
                host.sample(&mut assets, name.as_bytes(), 0, 0).unwrap(),
                Some(1001 + index)
            );
            assert_eq!(host.decoded.len(), (index as usize + 1).min(16));
        }
        assert_eq!(
            host.sample(&mut assets, b"s3.wav", 0, 0).unwrap(),
            Some(1004)
        );
        assert_eq!(
            host.sample(&mut assets, b"s1.wav", 0, 0).unwrap(),
            Some(1002)
        );
        assert_eq!(
            host.decoded
                .iter()
                .map(|entry| entry.name.as_slice())
                .take(4)
                .collect::<Vec<_>>(),
            [b"s1.wav".as_slice(), b"s3.wav", b"s17.wav", b"s16.wav"]
        );
    }
}
