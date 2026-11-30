use super::*;
use crate::audio::ogg::{CHAINED_STREAM, Reader};

/// Frames between two marks, and how many marks are kept before every second
/// one is dropped.
const MARK_FRAMES: u64 = 32768;
const MAX_MARKS: usize = 1024;

/// Where a packet walk can resume. The reader stands before an audio packet,
/// which provides the first half of the overlap and ends at `end`.
struct Mark {
    end: u64,
    position: u64,
    reader: Reader,
    trim: Trim,
}

/// The block before the next packet of a seek.
enum Before<'a> {
    Nothing,
    Packet(Packet<'a>, FrameHeader),
    Decoded,
}

pub(in crate::audio) struct Stream {
    headers: Headers,
    info: AudioInfo,
    transforms: [Mdct; 2],
    start: Reader,
    /// Positions that earlier seeks and reads passed, in stream order.
    marks: Vec<Mark>,
    mark_frames: u64,
    #[cfg(test)]
    walked: usize,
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
    let mut reader = reader.resync();
    let mut trim = Trim::default();
    let mut frames = 0u64;
    // The original takes the length from the first and last granules, which
    // still count the pages that a gap has lost.
    let mut first = None;
    let mut whole = None;
    loop {
        let packet = match reader.next(bytes) {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(error) if error == CHAINED_STREAM => return Err(error),
            // This index is advisory for damaged files. Opening only validates
            // the headers; a real read will report the error at its own cursor.
            Err(_) => break,
        };
        if reader.take_gap() {
            whole.get_or_insert(frames);
        }
        match headers.audio_header(&mut Bits::new(&packet.data)) {
            Ok(Some(frame)) => {
                frames += trim.block(frame.n, packet.granule, packet.eos).len() as u64
            }
            Ok(None) => trim.skip(),
            Err(_) => trim.skip(),
        }
        if let Some(position) = trim.position {
            first.get_or_insert(position - i128::from(frames));
        }
    }
    if reader.take_gap() {
        whole.get_or_insert(frames);
    }
    if let Some(whole) = whole {
        let last = reader.granule().map(i128::from);
        let counted = first.zip(last).map_or(0, |(first, last)| last - first);
        frames = whole.max(u64::try_from(counted).unwrap_or(0));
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
            marks: Vec::new(),
            mark_frames: MARK_FRAMES,
            #[cfg(test)]
            walked: 0,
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
            + self.marks.capacity() * std::mem::size_of::<Mark>()
            + self.output.capacity() * std::mem::size_of::<i16>()
            + self.previous.as_ref().map_or(0, |block| block.capacity() * std::mem::size_of::<Vec<f64>>()
                + block.iter().map(|channel| channel.capacity() * std::mem::size_of::<f64>()).sum::<usize>())
    }

    /// Search packet headers, then synthesize only the two blocks surrounding
    /// the requested frame. No PCM from the skipped prefix is retained. The
    /// search starts at the nearest earlier point that is already known, so
    /// queries that follow playback do not walk the file again and again.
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
        let channels = self.headers.identification.channels;
        let first = self.position - (self.consumed / channels) as u64;
        let last = first + (self.output.len() / channels) as u64;
        if (first..last).contains(&frame) {
            self.consumed = (frame - first) as usize * channels;
            self.position = frame;
            return Ok(());
        }
        let mut reader = self.start.clone();
        let mut trim = Trim::default();
        let mut position = 0u64;
        let mut previous = Before::Nothing;
        let mark = self.marks.partition_point(|mark| mark.end <= frame);
        if let Some(mark) = mark.checked_sub(1).map(|index| &self.marks[index]) {
            reader = mark.reader.clone();
            trim = mark.trim.clone();
            position = mark.position;
        }
        // The current block is a better start, unless the stream ended there.
        if self.previous.is_some() && !self.finished && position <= last && last <= frame {
            reader = self.reader.clone();
            trim = self.trim.clone();
            position = last;
            previous = Before::Decoded;
        }
        loop {
            let before = self
                .mark_due(position)
                .then(|| (reader.clone(), trim.clone()));
            let Some(packet) = reader.next(bytes)? else {
                return Err("Vorbis seek exceeds decoded frames".into());
            };
            #[cfg(test)]
            {
                self.walked += 1;
            }
            let Some(mut header) = self.headers.audio_header(&mut Bits::new(&packet.data))? else {
                trim.skip();
                continue;
            };
            let long = self.headers.identification.blocks[1];
            if header.n == long {
                header.previous_long = trim.previous.is_none_or(|n| n == long);
            }
            let played = trim.block(header.n, packet.granule, packet.eos);
            let end = position + played.len() as u64;
            if frame < end {
                let synthesized;
                let old = match &mut previous {
                    Before::Nothing => return Err("Vorbis seek has no preceding block".into()),
                    Before::Decoded => self
                        .previous
                        .as_ref()
                        .ok_or("Vorbis seek has no preceding block")?,
                    Before::Packet(packet, old) => {
                        if old.n == long {
                            old.next_long = header.n == long;
                        }
                        synthesized = self.synthesize(packet, old)?;
                        &synthesized
                    }
                };
                if header.n == long {
                    header.next_long = self.next_long(bytes, &reader);
                }
                let block = self.synthesize(&packet, &header)?;
                self.output = overlap(old, &block, played);
                self.consumed = (frame - position) as usize * channels;
                self.previous = Some(block);
                self.trim = trim;
                self.reader = reader;
                self.position = frame;
                self.finished = false;
                return Ok(());
            }
            if let Some((reader, trim)) = before {
                self.mark(Mark {
                    end,
                    position,
                    reader,
                    trim,
                })?;
            }
            position = end;
            previous = Before::Packet(packet, header);
        }
    }

    fn mark_due(&self, position: u64) -> bool {
        position >= self.marks.last().map_or(0, |mark| mark.end) + self.mark_frames
    }

    fn mark(&mut self, mark: Mark) -> Result<(), String> {
        if self.marks.len() == MAX_MARKS {
            let mut kept = false;
            self.marks.retain(|_| {
                kept = !kept;
                kept
            });
            self.mark_frames = self.mark_frames.saturating_mul(2);
        }
        self.marks
            .try_reserve(1)
            .map_err(|_| "Vorbis seek index allocation failed")?;
        self.marks.push(mark);
        Ok(())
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
                self.finished = true;
                self.reader = reader;
                return Ok(());
            };
            let mut bits = Bits::new(&packet.data);
            let header = match self.headers.audio_header(&mut bits) {
                Ok(header) => header,
                Err(error) => return self.undecodable(error),
            };
            let Some(mut frame) = header else {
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
            let block = match self
                .headers
                .setup
                .frame(&mut bits, id, &frame, &self.transforms)
            {
                Ok(block) => block,
                Err(error) => return self.undecodable(error.to_string()),
            };
            if self.mark_due(self.position) {
                self.mark(Mark {
                    end: self.position + played.len() as u64,
                    position: self.position,
                    reader: self.reader.clone(),
                    trim: self.trim.clone(),
                })?;
            }
            self.trim = trim;
            if let Some(old) = &self.previous {
                self.output = overlap(old, &block, played);
            }
            self.previous = Some(block);
            self.reader = reader;
            return Ok(());
        }
    }

    /// Once every frame was read, a packet has none to add.
    fn undecodable(&mut self, error: String) -> Result<(), String> {
        if self.position != self.info.frames {
            return Err(error);
        }
        self.finished = true;
        Ok(())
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
    use crate::audio::tests::{page, silent_ogg};

    /// Many silent packets of 32 frames on pages of 200.
    fn long_ogg(pages: u32) -> Vec<u8> {
        let mut bytes = silent_ogg(13, 2, 32003);
        bytes.truncate(bytes.len() - 33);
        for index in 0..pages {
            bytes.extend_from_slice(&page(
                13,
                3 + index,
                if index + 1 == pages { 4 } else { 0 },
                u64::from((index + 1) * 200 - 1) * 32,
                &[1; 200],
                &[0; 200],
            ));
        }
        bytes
    }

    fn walk(decoder: &mut Stream, bytes: &[u8], frame: u64) -> usize {
        decoder.walked = 0;
        decoder.seek(bytes, frame).unwrap();
        assert_eq!(decoder.position(), frame);
        let mut pcm = [12345; 2];
        assert_eq!(decoder.read(bytes, &mut pcm).unwrap(), 1);
        assert_eq!(pcm, [0; 2]);
        decoder.walked
    }

    #[test]
    fn seeks_start_at_the_nearest_known_packet() {
        let bytes = long_ogg(100);
        let mut decoder = Stream::new(&bytes).unwrap();
        let frames = decoder.info().frames;
        assert_eq!(frames, 19_999 * 32);
        // Later queries in the same block or the next ones.
        walk(&mut decoder, &bytes, frames - 2000);
        for step in 1..20 {
            assert!(walk(&mut decoder, &bytes, frames - 2000 + step * 17) <= 1);
        }
        let first = decoder.position();
        assert_eq!(walk(&mut decoder, &bytes, first + 640), 20);
        // Two positions of the same file in turn.
        for step in 0..200 {
            for at in [100_000, 500_000] {
                assert!(walk(&mut decoder, &bytes, at + step * 641) <= 1026, "{at}");
            }
        }
        // The same after the packets were read and not walked over.
        let mut decoder = Stream::new(&bytes).unwrap();
        let mut pcm = vec![0; 400_000 * 2];
        assert_eq!(decoder.read(&bytes, &mut pcm).unwrap(), 400_000);
        assert!(walk(&mut decoder, &bytes, 300_000) <= 1026);
        walk(&mut decoder, &bytes, 600_000);
        assert!(walk(&mut decoder, &bytes, 410_000) <= 1026);
        decoder.seek(&bytes, frames).unwrap();
        assert!(walk(&mut decoder, &bytes, 590_000) <= 1026);
    }

    #[test]
    fn the_next_block_size_is_looked_up_past_packets_without_audio() {
        use crate::audio::tests::setup_with;
        for (packets, long) in [
            (&[0x02u8][..], true),
            (&[0x00], false),
            // A packet that is not audio, then the next block.
            (&[0x01, 0x00], false),
            (&[0x01, 0x01, 0x02], true),
            (&[0x01, 0x02, 0x00], true),
            // Nothing follows, or a mode that does not exist.
            (&[0x01], true),
            (&[0x06, 0x00], true),
        ] {
            let mut bytes = crate::audio::tests::streaming_headers_with_setup(&setup_with(&[(
                "mode.count",
                2,
            )]));
            bytes.extend_from_slice(&page(13, 3, 4, 0, &vec![1; packets.len()], packets));
            let decoder = Stream::new(&bytes).unwrap();
            assert_eq!(
                decoder.next_long(&bytes, &decoder.start),
                long,
                "{packets:?}"
            );
        }
    }

    #[test]
    fn a_packet_that_fails_to_decode_ends_the_stream_only_after_its_last_frame() {
        use crate::audio::tests::{BitWriter, busy_ogg};
        let mut empty = BitWriter::default();
        for (value, width) in [(0x564342, 24), (1, 16), (1, 24), (0, 1), (1, 1), (0, 1)] {
            empty.put(value, width);
        }
        empty.put(0, 4);
        // The end granule trims the last packet away as a whole.
        let mut bytes = busy_ogg(0x1234_5679, [0, 2, 2, 2, 0, 0]);
        // A short block that uses its floors.
        let packet = bytes.len() - 96;
        bytes[packet..].fill(0xff);
        bytes[packet] = 0xfc;
        let last = bytes.windows(4).rposition(|at| at == b"OggS").unwrap();
        bytes[last + 6..last + 14].copy_from_slice(&224u64.to_le_bytes());
        let crc = crate::audio::ogg::checksum(&bytes[last..]);
        bytes[last + 22..last + 26].copy_from_slice(&crc.to_le_bytes());
        for frames in [223, 224] {
            let mut decoder = Stream::new(&bytes).unwrap();
            assert_eq!(decoder.info().frames, 224);
            let mut pcm = vec![0; frames * 3];
            assert_eq!(decoder.read(&bytes, &mut pcm).unwrap(), frames);
            for book in &mut decoder.headers.setup.books {
                *book = Book::read(&mut Bits::new(&empty.bytes), &mut 4096).unwrap();
            }
            if frames == 223 {
                decoder.info.frames = 225;
                assert_eq!(decoder.read(&bytes, &mut pcm[..3]).unwrap(), 1);
                assert!(decoder.read(&bytes, &mut pcm[..3]).is_err());
            } else {
                assert_eq!(decoder.read(&bytes, &mut pcm[..3]).unwrap(), 0);
                assert!(decoder.finished);
            }
        }
    }

    #[test]
    fn a_full_seek_index_drops_every_second_mark_and_stays_valid() {
        let bytes = long_ogg(100);
        let frames = 19_999 * 32;
        let mut decoder = Stream::new(&bytes).unwrap();
        decoder.mark_frames = 64;
        walk(&mut decoder, &bytes, frames - 1);
        assert!(decoder.marks.len() <= MAX_MARKS && decoder.marks.len() > MAX_MARKS / 2);
        assert!(decoder.mark_frames > 64);
        let ends: Vec<_> = decoder.marks.iter().map(|mark| mark.end).collect();
        assert!(ends.is_sorted_by(|a, b| a < b));
        let spacing = 2 * decoder.mark_frames as usize / 32;
        for end in ends.into_iter().step_by(7) {
            for at in [end - 1, end, end + 1] {
                let mut fresh = Stream::new(&bytes).unwrap();
                fresh.marks = std::mem::take(&mut decoder.marks);
                assert!(walk(&mut fresh, &bytes, at) <= spacing, "{at}");
                let mut rest = vec![0; 1 << 16];
                let mut total = at + 1;
                if at.is_multiple_of(63) {
                    while let count @ 1.. = fresh.read(&bytes, &mut rest).unwrap() {
                        total += count as u64;
                    }
                    assert_eq!(total, frames, "{at}");
                }
                decoder.marks = std::mem::take(&mut fresh.marks);
            }
        }
        assert!(decoder.resident_bytes() >= MAX_MARKS / 2 * std::mem::size_of::<Mark>());
    }
}
