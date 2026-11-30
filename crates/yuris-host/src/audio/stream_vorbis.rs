use super::*;
use crate::audio::ogg::{CHAINED_STREAM, Reader};

pub(in crate::audio) struct Stream {
    headers: Headers,
    info: AudioInfo,
    transforms: [Mdct; 2],
    start: Reader,
    reader: Reader,
    previous: Option<Vec<Vec<f64>>>,
    trim: Trim,
    output: Vec<i16>,
    consumed: usize,
    position: u64,
    finished: bool,
}

fn open(bytes: &[u8]) -> Result<(Headers, Reader), String> {
    let mut reader = Reader::new(bytes);
    let mut packets = Vec::with_capacity(3);
    for _ in 0..3 {
        packets.push(
            reader
                .next(bytes)?
                .ok_or("Vorbis stream has fewer than three headers")?,
        );
    }
    Ok((headers(&packets)?, reader))
}

fn metadata(bytes: &[u8], headers: &Headers, reader: &Reader) -> Result<AudioInfo, String> {
    let mut reader = reader.metadata();
    let mut trim = Trim::default();
    let mut frames = 0u64;
    loop {
        let packet = match reader.next(bytes) {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(error) if error == CHAINED_STREAM => return Err(error),
            // This index is advisory for damaged files. Opening only validates
            // the headers; a real read will report the error at its own cursor.
            Err(_) => break,
        };
        match headers.audio_header(&mut Bits::new(&packet.data)) {
            Ok(Some(frame)) => {
                frames += trim.block(frame.n, packet.granule, packet.eos).len() as u64
            }
            Ok(None) => trim.skip(),
            Err(_) => trim.skip(),
        }
    }
    Ok(AudioInfo {
        sample_rate: headers.identification.rate,
        channels: headers.identification.channels as u16,
        bits_per_sample: 16,
        frames,
        comments: headers.comments.clone(),
    })
}

impl Stream {
    pub(in crate::audio) fn new(bytes: &[u8]) -> Result<Self, String> {
        let (headers, reader) = open(bytes)?;
        let info = metadata(bytes, &headers, &reader)?;
        let id = &headers.identification;
        let transforms = [
            Mdct::new(id.blocks[0], id.blocks[0]),
            Mdct::new(id.blocks[1], id.blocks[0]),
        ];
        Ok(Self {
            headers,
            info,
            transforms,
            start: reader.clone(),
            reader,
            previous: None,
            trim: Trim::default(),
            output: Vec::new(),
            consumed: 0,
            position: 0,
            finished: false,
        })
    }

    pub(in crate::audio) fn probe(bytes: &[u8]) -> Result<AudioInfo, String> {
        let (headers, reader) = open(bytes)?;
        metadata(bytes, &headers, &reader)
    }

    pub(in crate::audio) fn info(&self) -> &AudioInfo {
        &self.info
    }
    pub(in crate::audio) fn position(&self) -> u64 {
        self.position
    }

    pub(in crate::audio) fn buffered_samples(&self) -> usize {
        self.output.capacity()
            + self
                .previous
                .as_ref()
                .map_or(0, |block| block.iter().map(Vec::capacity).sum())
    }

    pub(in crate::audio) fn resident_bytes(&self) -> usize {
        let id = &self.headers.identification;
        let comments = |comments: &Vec<Vec<u8>>| {
            comments.capacity() * std::mem::size_of::<Vec<u8>>()
                + comments.iter().map(Vec::capacity).sum::<usize>()
        };
        std::mem::size_of::<Self>() + self.headers.setup.allocation_bound
            + comments(&self.headers.comments) + comments(&self.info.comments)
            // Reverse indices, complex rotations/roots, and four windows.
            + (id.blocks[0] + id.blocks[1]) * 96 + 1024
            + self.start.resident_bytes() + self.reader.resident_bytes()
            + self.output.capacity() * std::mem::size_of::<i16>()
            + self.previous.as_ref().map_or(0, |block| block.capacity() * std::mem::size_of::<Vec<f64>>()
                + block.iter().map(|channel| channel.capacity() * std::mem::size_of::<f64>()).sum::<usize>())
    }

    /// Search packet headers, then synthesize only the two blocks surrounding
    /// the requested frame. No PCM from the skipped prefix is retained.
    pub(in crate::audio) fn seek(&mut self, bytes: &[u8], frame: u64) -> Result<(), String> {
        if frame == self.position {
            return Ok(());
        }
        if frame == self.info.frames {
            self.position = frame;
            self.finished = true;
            self.output.clear();
            self.consumed = 0;
            self.previous = None;
            return Ok(());
        }
        let id = &self.headers.identification;
        let mut reader = self.start.clone();
        let mut trim = Trim::default();
        let mut previous: Option<(Packet<'_>, FrameHeader)> = None;
        let mut position = 0u64;
        loop {
            let Some(packet) = reader.next(bytes)? else {
                return Err("Vorbis seek exceeds decoded frames".into());
            };
            let Some(mut header) = self.headers.audio_header(&mut Bits::new(&packet.data))? else {
                trim.skip();
                continue;
            };
            if header.n == id.blocks[1] {
                header.previous_long = trim.previous.is_none_or(|n| n == id.blocks[1]);
            }
            let played = trim.block(header.n, packet.granule, packet.eos);
            check_work(&trim, id.channels)?;
            let end = position + played.len() as u64;
            if frame < end {
                let (old_packet, mut old_header) =
                    previous.ok_or("Vorbis seek has no preceding block")?;
                if old_header.n == id.blocks[1] {
                    old_header.next_long = header.n == id.blocks[1];
                }
                if header.n == id.blocks[1] {
                    header.next_long = self.next_long(bytes, &reader);
                }
                let old = self.synthesize(&old_packet, &old_header)?;
                let block = self.synthesize(&packet, &header)?;
                self.output = overlap(&old, &block, played);
                self.consumed = (frame - position) as usize * id.channels;
                self.previous = Some(block);
                self.trim = trim;
                self.reader = reader;
                self.position = frame;
                self.finished = false;
                return Ok(());
            }
            position = end;
            previous = Some((packet, header));
        }
    }

    pub(in crate::audio) fn read(
        &mut self,
        bytes: &[u8],
        output: &mut [i16],
    ) -> Result<usize, String> {
        let channels = self.headers.identification.channels;
        let mut written = 0;
        while written < output.len() {
            if self.consumed == self.output.len() {
                if self.finished {
                    break;
                }
                if let Err(error) = self.next_block(bytes) {
                    // A read that already returned PCM stops before the error.
                    // The cursor is left at the damaged boundary for next time.
                    if written == 0 {
                        return Err(error);
                    }
                    return Ok(written / channels);
                }
                if self.output.is_empty() {
                    continue;
                }
            }
            let count = (output.len() - written).min(self.output.len() - self.consumed);
            output[written..written + count]
                .copy_from_slice(&self.output[self.consumed..self.consumed + count]);
            self.consumed += count;
            written += count;
            self.position += (count / channels) as u64;
        }
        Ok(written / channels)
    }

    fn next_block(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.output.clear();
        self.consumed = 0;
        loop {
            // Commit the cursor only once this packet has decoded. This also
            // makes an error repeatable after a partially filled output read.
            let mut reader = self.reader.clone();
            let Some(packet) = reader.next(bytes)? else {
                if self.trim.raw_frames == 0 {
                    return Err("Vorbis stream has no audio".into());
                }
                self.finished = true;
                self.reader = reader;
                return Ok(());
            };
            let mut bits = Bits::new(&packet.data);
            let Some(mut frame) = self.headers.audio_header(&mut bits)? else {
                self.trim.skip();
                self.reader = reader;
                continue;
            };
            let id = &self.headers.identification;
            if frame.n == id.blocks[1] {
                frame.previous_long = self.trim.previous.is_none_or(|n| n == id.blocks[1]);
                frame.next_long = self.next_long(bytes, &reader);
            }
            let mut trim = self.trim.clone();
            let played = trim.block(frame.n, packet.granule, packet.eos);
            check_work(&trim, id.channels)?;
            let block = self
                .headers
                .setup
                .frame(&mut bits, id, &frame, &self.transforms)
                .map_err(|error| error.to_string())?;
            self.trim = trim;
            if let Some(old) = &self.previous {
                self.output = overlap(old, &block, played);
            }
            self.previous = Some(block);
            self.reader = reader;
            return Ok(());
        }
    }

    fn synthesize(
        &self,
        packet: &Packet<'_>,
        frame: &FrameHeader,
    ) -> Result<Vec<Vec<f64>>, String> {
        let mut bits = Bits::new(&packet.data);
        self.headers.audio_header(&mut bits)?;
        self.headers
            .setup
            .frame(
                &mut bits,
                &self.headers.identification,
                frame,
                &self.transforms,
            )
            .map_err(|error| error.to_string())
    }

    fn next_long(&self, bytes: &[u8], reader: &Reader) -> bool {
        let mut reader = reader.clone();
        while let Ok(Some(packet)) = reader.next(bytes) {
            match self.headers.audio_header(&mut Bits::new(&packet.data)) {
                Ok(Some(frame)) => return frame.n == self.headers.identification.blocks[1],
                Ok(None) => {}
                Err(_) => break,
            }
        }
        // A later error belongs to that later read, not the current block.
        true
    }
}

fn check_work(trim: &Trim, channels: usize) -> Result<(), String> {
    if trim.raw_frames.saturating_mul(channels as u64) > MAX_PCM_SAMPLES as u64 {
        return Err("decoded Vorbis exceeds the PCM sample limit".into());
    }
    Ok(())
}

fn overlap(previous: &[Vec<f64>], current: &[Vec<f64>], played: Range<usize>) -> Vec<i16> {
    let old_n = previous[0].len();
    let new_n = current[0].len();
    let frames = old_n / 4 + new_n / 4;
    let mut output = Vec::with_capacity(played.len() * current.len());
    for frame in played {
        for (old, new) in previous.iter().zip(current) {
            let first = old.get(old_n / 2 + frame).copied().unwrap_or(0.0);
            let second = (new_n / 2 + frame)
                .checked_sub(frames)
                .and_then(|index| new.get(index))
                .copied()
                .unwrap_or(0.0);
            output.push(pcm(first + second));
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::tests::silent_ogg;

    #[test]
    fn raw_work_limit_counts_channels_and_precedes_eos_trimming() {
        for channels in [1, 2, 3, 255] {
            let mut trim = Trim {
                raw_frames: MAX_PCM_SAMPLES as u64 / channels as u64,
                ..Trim::default()
            };
            assert!(check_work(&trim, channels).is_ok());
            trim.raw_frames += 1;
            assert!(check_work(&trim, channels).is_err());
        }
        let bytes = silent_ogg(13, 2, 32003);
        let mut decoder = Stream::new(&bytes).unwrap();
        decoder.trim.raw_frames = MAX_PCM_SAMPLES as u64 / 2 - 48;
        decoder.next_block(&bytes).unwrap(); // First block adds no frames.
        decoder.next_block(&bytes).unwrap(); // Short -> long adds exactly 48.
        assert_eq!(decoder.trim.raw_frames, MAX_PCM_SAMPLES as u64 / 2);
        let buffered = decoder.buffered_samples();
        assert!(buffered <= 2 * (128 + 64));
        // The final granule drops five frames. The entire raw span still counts.
        assert_eq!(
            decoder.next_block(&bytes).unwrap_err(),
            "decoded Vorbis exceeds the PCM sample limit"
        );
        assert_eq!(decoder.trim.raw_frames, MAX_PCM_SAMPLES as u64 / 2);
        assert!(decoder.buffered_samples() <= buffered);
        assert!(decoder.next_block(&bytes).is_err());
    }
}
