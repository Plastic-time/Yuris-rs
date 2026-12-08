use std::collections::{HashMap, VecDeque};

use super::super::{Fault, Host};
use super::names;
use super::{Decoded, SoundAsset, SoundFile, SoundSamplePosition};

#[path = "output.rs"]
pub(super) mod output;

#[derive(Clone, Copy)]
enum Operation {
    Start(i32),
    Restart(i32),
    End(i32),
    Loop(i32),
    Pan(i32),
    Pitch(i32),
    Volume(i32),
    Target(i32),
    Play(i32),
    Stop(i32),
    Pause(bool),
    Speed,
}

struct Pending {
    id: Vec<u8>,
    operation: Operation,
}

struct FadeOutput(Option<i32>);

#[derive(Clone, PartialEq)]
struct Node {
    private_uid: bool,
    file: SoundFile,
    enabled: i8,
    paused: bool,
    state: u8,
    start: i32,
    restart: i32,
    end: i32,
    loops: i32,
    loop_count: i32,
    decoder_loops: i32,
    volume: i32,
    origin: i32,
    target: i32,
    reference: i32,
    pan: i32,
    pitch: i32,
    // The pitch of the current buffer. A new buffer plays at the source's rate.
    buffer_pitch: i32,
    slope: i32,
    fade_start: u32,
    completed: u32,
    pause_tick: u32,
    buffer: bool,
    prepared: bool,
    // A failed state-0 load retains the native source allocation.
    source_failed: bool,
    position: i64,
    frame_fraction: i64,
    position_tick: i64,
    seam: Option<(i32, i32)>,
    decoder_position: i64,
    // The bytes since the start of the source, which END is compared with.
    decoder_time: i64,
    silence_bytes: i64,
    // The buffer's play cursor, and the one that the worker counted last.
    ring_position: i64,
    counted_position: i64,
    refill_half: u8,
    pcm: super::spans::Window,
}

impl Node {
    fn new() -> Self {
        Self {
            private_uid: false,
            file: SoundFile {
                name: Vec::new(),
                file_type: 0,
                codec: 0,
                channels: 0,
                bits_per_sample: 0,
                sample_rate: 0,
                frames: 0,
                total_ms: 0,
            },
            enabled: 1,
            paused: false,
            state: 0,
            start: 0,
            restart: 0,
            end: 0,
            loops: 0,
            loop_count: 0,
            decoder_loops: 0,
            volume: 256,
            origin: 0,
            target: 256,
            reference: 256,
            pan: 256,
            pitch: 0,
            buffer_pitch: 256,
            slope: 0,
            fade_start: 0,
            completed: 0,
            pause_tick: 0,
            buffer: false,
            prepared: false,
            source_failed: false,
            position: 0,
            frame_fraction: 0,
            position_tick: 0,
            seam: None,
            decoder_position: 0,
            decoder_time: 0,
            silence_bytes: 0,
            ring_position: 0,
            counted_position: 0,
            refill_half: 1,
            pcm: super::spans::Window::default(),
        }
    }

    fn block_align(&self) -> i64 {
        i64::from(self.file.channels) * i64::from(self.file.bits_per_sample / 8)
    }

    fn uses_private_wave(&self, version: u32) -> bool {
        self.private_uid && (version != 247 || self.file.file_type != 1)
    }

    /// Whether the system creates a DirectSound buffer for the source.
    fn creatable(&self) -> bool {
        matches!(self.file.channels, 1 | 2)
            && matches!(self.file.bits_per_sample, 8 | 16 | 24 | 32)
            && (100..=200_000).contains(&self.file.sample_rate)
    }

    fn byte_rate(&self) -> i64 {
        i64::from((self.block_align() as u32).wrapping_mul(self.file.sample_rate))
    }

    fn ring_bytes(&self, version: u32) -> i64 {
        self.byte_rate() * if matches!(version, 481 | 555) { 1 } else { 2 }
    }

    fn time(&self) -> i64 {
        let rate = self.byte_rate();
        if rate == 0 {
            0
        } else {
            self.position.wrapping_mul(1000) / rate
        }
    }

    fn playing(&self) -> bool {
        (2..=4).contains(&self.state)
    }

    /// Whether the worker finds no buffer where it expects one.
    fn released(&self) -> bool {
        self.playing() && !self.paused && !self.buffer
    }

    fn cleanup(&mut self) {
        self.buffer = false;
        self.prepared = false;
        self.source_failed = false;
        self.start = 0;
        self.restart = 0;
        self.pcm.clear();
    }

    fn delete_file(&mut self) {
        if self.state != 0 {
            self.file.name.clear();
            self.cleanup();
            self.state = 0;
        }
    }

    /// Move the decoder to a time and return its byte position.
    fn seek_decoder(&mut self, requested: i32) -> i64 {
        let requested = if i64::from(requested) >= self.file.total_ms {
            (self.file.total_ms as i32).wrapping_sub(10)
        } else {
            requested
        };
        let position = i64::from(requested).wrapping_mul(self.byte_rate()) / 1000;
        let align = self.block_align();
        let source_frame = if align == 0 { 0 } else { position / align };
        // ov_time_seek takes seconds.
        let decoder_frame = if self.file.file_type == 1 {
            (f64::from(requested) / 1000.0 * f64::from(self.file.sample_rate)) as i64
        } else {
            source_frame
        };
        self.decoder_position = decoder_frame.max(0).wrapping_mul(align);
        self.decoder_time = position;
        self.silence_bytes = source_frame.min(0).wrapping_neg().wrapping_mul(align);
        position
    }

    fn seek(&mut self, requested: i32) {
        self.position = self.seek_decoder(requested);
        self.frame_fraction = 0;
        self.ring_position = 0;
        self.counted_position = 0;
        self.refill_half = 1;
        self.pcm.clear();
    }

    fn fade(&mut self, now: i64, version: u32) -> FadeOutput {
        if !matches!(self.state, 2 | 4) {
            return FadeOutput(None);
        }
        let tick = now as u32;
        if self.paused {
            self.freeze_fade(now);
            return FadeOutput(None);
        }
        let elapsed = tick.wrapping_sub(self.fade_start) as i32;
        if self.state == 2 && elapsed < 0 {
            return FadeOutput(Some(2));
        }
        let current = self
            .origin
            .wrapping_add(elapsed.wrapping_mul(self.slope) / 1024);
        let complete = if self.slope >= 0 {
            current >= self.target
        } else {
            current <= self.target
        };
        self.volume = if complete { self.target } else { current };
        let output = self.volume;
        if complete {
            self.completed = tick;
        }
        if self.completed == 0 {
            return FadeOutput(Some(output));
        }
        self.completed = 0;
        if self.state == 2 {
            self.state = 3;
        } else {
            if version >= 481 {
                self.volume = 256;
                self.origin = 0;
                self.target = 256;
                self.reference = 256;
            }
            self.state = 0;
            self.cleanup();
        }
        FadeOutput(Some(output))
    }

    fn freeze_fade(&mut self, now: i64) {
        if matches!(self.state, 2 | 4) {
            let tick = now as u32;
            self.fade_start = self
                .fade_start
                .wrapping_add(tick.wrapping_sub(self.pause_tick));
            self.pause_tick = tick;
        }
    }

    fn set_fade(
        &mut self,
        now: i64,
        base: i32,
        target: i32,
        fade: i32,
        state: u8,
    ) -> Result<(), Fault> {
        self.origin = self.volume;
        self.target = target;
        let numerator = target.wrapping_sub(base).wrapping_shl(10);
        self.slope = if fade == 0 {
            numerator
        } else {
            numerator
                .checked_div(fade)
                .ok_or(Fault::Invalid("sound fade division"))?
        };
        self.fade_start = now as u32;
        self.completed = 0;
        self.state = state;
        Ok(())
    }

    /// Move the buffer's play cursor. The worker counts its movement later.
    fn advance_cursor(&mut self, now: i64, version: u32) -> Result<(), Fault> {
        let elapsed = now.saturating_sub(self.position_tick).max(0);
        self.position_tick = now;
        if !self.playing() || !self.buffer {
            return Ok(());
        }
        let base = self.file.sample_rate as i32;
        let pitch = if (0..=512).contains(&self.buffer_pitch) {
            self.buffer_pitch
        } else {
            256
        };
        let frequency = base.wrapping_add(pitch.wrapping_sub(256).wrapping_mul(base / 2) / 256);
        if frequency <= 0 {
            return Err(Fault::Invalid("sound playback frequency"));
        }
        let frames = i128::from(elapsed) * i128::from(frequency) + i128::from(self.frame_fraction);
        self.frame_fraction = (frames % 1000) as i64;
        let frames = (frames / 1000) as i64;
        let bytes = frames.wrapping_mul(self.block_align());
        if self.ring_bytes(version) != 0 {
            self.ring_position = self
                .ring_position
                .wrapping_add(bytes)
                .rem_euclid(self.ring_bytes(version));
        }
        Ok(())
    }

    /// Add the cursor's movement since the last call to the position, or take
    /// the host's. Returns whether the host gave one.
    fn count_position(
        &mut self,
        id: &[u8],
        version: u32,
        host: &mut impl Host,
    ) -> Result<bool, Fault> {
        output::buffer(
            host,
            id,
            output::SoundBuffer::GetCurrentPosition {
                play: true,
                write: true,
            },
        )?;
        let moved = self.ring_position - self.counted_position;
        self.counted_position = self.ring_position;
        if !host.owns_sound_cursor()
            && !self.uses_private_wave(version)
            && let Some(position) = host.sound_position(id).map_err(Fault::Host)?
        {
            self.position = position.time_bytes;
            return Ok(true);
        }
        if moved != 0 {
            self.position = self
                .position
                .wrapping_add(moved.rem_euclid(self.ring_bytes(version)));
        }
        Ok(false)
    }

    fn natural_end(
        &mut self,
        id: &[u8],
        version: u32,
        host: &mut impl Host,
    ) -> Result<bool, Fault> {
        if !self.playing() || !self.buffer || self.paused {
            return Ok(false);
        }
        let positioned = self.count_position(id, version, host)?;
        let (end, restart) = self.seam.unwrap_or((self.end, self.restart));
        if self.time() < i64::from(end) {
            return Ok(positioned);
        }
        self.seam = None;
        let count = self.loop_count.wrapping_add(1);
        self.loop_count = count;
        if count == self.loops {
            self.state = 0;
            self.position = 0;
            if version >= 481 {
                self.loops = 0;
                self.loop_count = 0;
            }
            self.cleanup();
        } else {
            self.position = i64::from(restart).wrapping_mul(self.byte_rate()) / 1000;
        }
        Ok(positioned)
    }

    /// The length of the next read from the source.
    fn read_length(&self, align: i64) -> i64 {
        let end = i64::from(self.end).wrapping_mul(self.byte_rate()) / 1000;
        let requested = if self.decoder_time + 4096 < end {
            4096
        } else {
            let remaining = end - self.decoder_time;
            remaining - remaining % align
        };
        // END can move before the decoder. The original then copies a
        // negative length, which writes outside its buffer.
        if requested < 0 || self.file.file_type == 1 && requested < 32 {
            return 0;
        }
        if self.file.file_type != 1 {
            return requested;
        }
        let left = (self.file.frames as i64).wrapping_mul(align) - self.decoder_position;
        requested.min(left.max(0))
    }

    fn prefill(&mut self, version: u32) -> Result<(), Fault> {
        self.fill_half(version, 0)
    }

    fn fill_half(&mut self, version: u32, destination: i64) -> Result<(), Fault> {
        let align = self.block_align();
        if align == 0 {
            return Ok(());
        }
        let half = self.ring_bytes(version) / 2;
        while self.pcm.pending_bytes() < half {
            let remaining = half - self.pcm.pending_bytes();
            if self.silence_bytes > 0 {
                let length = self.silence_bytes.min(remaining);
                self.silence_bytes -= length;
                self.decoder_time += length;
                self.pcm.push(None, length)?;
                continue;
            }
            let length = self.read_length(align);
            if length > 0 {
                self.pcm.push(Some(self.decoder_position), length)?;
                self.decoder_position += length;
                self.decoder_time += length;
                continue;
            }
            if self.decoder_loops != 0 && self.decoder_loops < 2 {
                self.pcm.push(None, remaining)?;
                break;
            }
            self.decoder_loops = self.decoder_loops.wrapping_sub(1).max(0);
            if matches!(version, 481 | 555) && self.end != 0 {
                self.seam = Some((self.end, self.restart));
            }
            if version >= 481 && self.restart >= self.end {
                self.restart = 0;
            }
            self.seek_decoder(self.restart);
            if self.silence_bytes == 0 && self.read_length(align) == 0 {
                return Err(Fault::Invalid("sound loop has no PCM frames"));
            }
        }
        self.pcm.copy_half(destination, half)
    }

    fn refill(&mut self, version: u32) -> Result<(), Fault> {
        if !self.playing() || !self.buffer || self.paused {
            return Ok(());
        }
        let half = self.ring_bytes(version) / 2;
        let first = self.ring_position < half;
        if first && self.refill_half == 1 || self.ring_position > half && self.refill_half == 2 {
            self.refill_half = if first { 2 } else { 1 };
            self.fill_half(version, if first { half } else { 0 })?;
        }
        Ok(())
    }
}

fn private_wave(version: u32, name: Vec<u8>) -> SoundFile {
    let old = matches!(version, 247 | 290 | 500);
    SoundFile {
        name,
        file_type: 2,
        codec: 0,
        channels: if old { 2 } else { 1 },
        bits_per_sample: if old { 16 } else { 8 },
        sample_rate: if old { 44100 } else { 8000 },
        frames: if old { 468 } else { 4000 },
        total_ms: if old { 10 } else { 500 },
    }
}

pub(super) struct Runtime {
    version: u32,
    play_retry: super::SoundPlayRetry,
    pub(super) enabled: bool,
    nodes: HashMap<Vec<u8>, Node>,
    order: Vec<Vec<u8>>,
    active: Vec<Vec<u8>>,
    queue: VecDeque<Pending>,
    now: i64,
    next_worker: i64,
    output_attached: bool,
    global_paused: bool,
    window: Option<(bool, bool, bool)>,
}

impl Runtime {
    pub(super) fn set_play_retry(&mut self, play_retry: super::SoundPlayRetry) {
        if self.version == 555 {
            self.play_retry = play_retry;
        }
    }

    pub(super) fn new(version: u32, enabled: bool) -> Result<Self, Fault> {
        let mut result = Self {
            version,
            play_retry: if version == 555 {
                super::SoundPlayRetry::Acknowledge
            } else {
                super::SoundPlayRetry::Retry
            },
            enabled,
            nodes: HashMap::new(),
            order: Vec::new(),
            active: Vec::new(),
            queue: VecDeque::new(),
            now: 0,
            next_worker: 20,
            output_attached: false,
            global_paused: false,
            window: None,
        };
        if version != 247 {
            result.insert(b"S0/")?;
        }
        if enabled {
            let id: &[u8] = if version == 247 {
                b"YU-RIS_SYSTEM_MUTE_999999999"
            } else {
                b"ROOT"
            };
            result.insert(id)?;
            let root = result
                .nodes
                .get_mut(id)
                .ok_or(Fault::Invalid("private sound root"))?;
            root.private_uid = true;
            root.file = private_wave(version, names::bytes(b" ")?);
            root.end = root.file.total_ms as i32;
            root.volume = 2;
            root.target = 2;
            root.reference = 2;
            root.pitch = 256;
            root.state = 2;
            root.slope = 2048;
            root.buffer = true;
            root.prepared = true;
            root.prefill(version)?;
            result.mark_active(id)?;
        }
        Ok(result)
    }

    fn insert(&mut self, id: &[u8]) -> Result<(), Fault> {
        if names::parents(id).any(|parent| !self.nodes.contains_key(parent)) {
            return Err(Fault::Invalid("sound parent group"));
        }
        self.nodes.try_reserve(1).map_err(Fault::Allocation)?;
        self.order.try_reserve(1).map_err(Fault::Allocation)?;
        self.order.push(names::bytes(id)?);
        self.nodes.insert(names::bytes(id)?, Node::new());
        Ok(())
    }

    /// Queue an operation for the worker's next pass. The worker chose the
    /// length of its sleep from the queue before it slept, and nothing wakes
    /// it early (247 `0x40d715`, 290 `0x40d7f1`, 481 `0x4225ed..0x422604`,
    /// 500 `0x4178b1..0x4178ca`, 555 `0x41c6ed..0x41c731`).
    fn enqueue(&mut self, id: &[u8], operation: Operation) -> Result<(), Fault> {
        let capacity = match self.version {
            247 => 256,
            290 => 2048,
            _ => 1024,
        };
        if self.queue.len() + 1 >= capacity {
            return Err(Fault::Invalid("sound queue full"));
        }
        self.queue.try_reserve(1).map_err(Fault::Allocation)?;
        self.queue.push_back(Pending {
            id: names::bytes(id)?,
            operation,
        });
        Ok(())
    }

    /// Consume the queue at the current time, with every cursor up to date.
    fn consume(&mut self, host: &mut impl Host) -> Result<(), Fault> {
        self.output_tick(host)?;
        for id in &self.active {
            if let Some(node) = self.nodes.get_mut(id) {
                node.observe_cursor(id, self.now, self.version, host)?;
            }
        }
        self.window_pause(host);
        while let Some(pending) = self.queue.pop_front() {
            if self.apply(&pending.id, pending.operation, host)? {
                // The dispatcher keeps the entry at the head and ends this
                // step. The next pass retries it.
                self.queue.push_front(pending);
                break;
            }
        }
        Ok(())
    }

    /// The rest of a worker iteration.
    fn update(&mut self, host: &mut impl Host) -> Result<(), Fault> {
        if self.global_paused {
            for id in &self.active {
                if let Some(node) = self.nodes.get_mut(id) {
                    node.freeze_fade(self.now);
                }
            }
            return Ok(());
        }
        if host.sound_output_enabled() {
            self.output_fades(host)?;
        } else {
            for id in &self.active {
                if let Some(node) = self.nodes.get_mut(id) {
                    node.fade(self.now, self.version);
                }
            }
        }
        let skipped = self.skipped()?;
        let ordered = if host.sound_output_enabled() {
            self.output_order(|id| self.active.iter().any(|active| active == id))?
        } else {
            Vec::new()
        };
        let active = if host.sound_output_enabled() {
            &ordered
        } else {
            &self.active
        };
        let updated = |id: &&Vec<u8>| !skipped.contains(id);
        for id in active.iter().filter(updated) {
            if let Some(node) = self.nodes.get_mut(id) {
                let had_buffer = node.buffer;
                node.natural_end(id, self.version, host)?;
                if had_buffer && !node.buffer {
                    output::stop_release(host, id)?;
                }
            }
        }
        let mut refill_failures = Vec::new();
        for id in active.iter().filter(updated) {
            if self.output_unreached(id, &refill_failures) {
                continue;
            }
            if let Some(node) = self.nodes.get_mut(id) {
                if node.playing() && node.buffer && !node.paused {
                    output::buffer(
                        host,
                        id,
                        output::SoundBuffer::GetCurrentPosition {
                            play: true,
                            write: true,
                        },
                    )?;
                }
                let half = node.refill_half;
                let old_ring = host
                    .sound_output_enabled()
                    .then(|| node.pcm.snapshot_ring())
                    .transpose()?;
                node.refill(self.version)?;
                if node.refill_half != half {
                    let offset = if node.refill_half == 2 {
                        node.ring_bytes(self.version) / 2
                    } else {
                        0
                    };
                    if !node.output_half(id, self.version, offset, host)? {
                        if let Some(ring) = old_ring {
                            node.pcm.restore_ring(ring);
                        }
                        if self.version != 555 {
                            return Err(Fault::Invalid("sound decoding"));
                        }
                        refill_failures.try_reserve(1).map_err(Fault::Allocation)?;
                        refill_failures.push(names::bytes(id)?);
                    }
                }
            }
        }
        self.active
            .retain(|id| self.nodes.get(id).is_some_and(Node::playing));
        Ok(())
    }

    /// The place of an object in its group's list. 290 adds a new object in
    /// front of its siblings.
    fn rank(&self, id: &[u8]) -> Option<i64> {
        let rank = self.order.iter().position(|other| other == id)? as i64;
        Some(if matches!(self.version, 247 | 290) {
            -rank
        } else {
            rank
        })
    }

    /// The active objects that the recursive worker does not reach. It returns
    /// from a group at a playing sound whose buffer was released, for example
    /// by an ancestor's pause.
    fn skipped(&self) -> Result<Vec<Vec<u8>>, Fault> {
        let mut skipped = Vec::new();
        let released = |id: &&Vec<u8>| self.nodes[*id].released();
        if !self.active.iter().any(|id| released(&id)) {
            return Ok(skipped);
        }
        for id in &self.active {
            let unreached = self.active.iter().filter(released).any(|stop| {
                let parent = names::parents(stop).last().unwrap_or_default();
                let sibling = names::parents(id)
                    .chain([id.as_slice()])
                    .find(|name| name.len() > parent.len());
                id.starts_with(parent)
                    && sibling.is_some_and(|sibling| self.rank(sibling) > self.rank(stop))
            });
            if unreached {
                skipped.try_reserve(1).map_err(Fault::Allocation)?;
                skipped.push(names::bytes(id)?);
            }
        }
        Ok(skipped)
    }

    pub(super) fn advance(&mut self, now: i64, host: &mut impl Host) -> Result<(), Fault> {
        if now < self.now {
            return Err(Fault::Invalid("sound clock moved backwards"));
        }
        // The clock saturates, so the last iteration can repeat its time.
        while self.next_worker <= now
            && (!self.queue.is_empty() || !self.active.is_empty())
            && (self.next_worker > self.now || !self.queue.is_empty())
        {
            self.now = self.next_worker;
            self.consume(host)?;
            self.update(host)?;
            // From 481 the worker sleeps 3 ms when the queue is not empty. A
            // retained PLAY retries within its pass, so the queue is empty
            // here in practice; the branch keeps the native rule.
            self.next_worker =
                self.now
                    .saturating_add(if self.queue.is_empty() || self.version <= 290 {
                        20
                    } else {
                        3
                    });
            if !host.sound_output_enabled() {
                cycle::run(self, now, host)?;
            }
        }
        self.now = now;
        if self.active.is_empty() && self.queue.is_empty() {
            self.next_worker = now.saturating_add(20);
        }
        self.output_tick(host)?;
        Ok(())
    }

    /// One iteration of the worker. Every native pass consumes the queue and
    /// then runs the fades, natural ends and refills, whatever it consumed
    /// (247 `0x40d688..0x40d69f`, 290 `0x40d852..0x40d8d8`, 481
    /// `0x422698..0x42289e`, 500 `0x41795c..0x4179e2`, euphoria 1.02
    /// `0x417a58..0x417ade`, 555 `0x41c7cd..0x41c7f6`).
    fn pass(&mut self, host: &mut impl Host) -> Result<(), Fault> {
        self.consume(host)?;
        self.update(host)
    }

    /// The passes that PLAY=1 and PAUSE wait for. A PLAY that the dispatcher
    /// keeps at the head completes in the next pass.
    fn flush(&mut self, host: &mut impl Host) -> Result<(), Fault> {
        self.pass(host)?;
        if !self.queue.is_empty() {
            self.pass(host)?;
        }
        self.next_worker = self.now.saturating_add(20);
        Ok(())
    }

    /// The rest of the pass that FILE or SOUNDEND waits for, after the
    /// operation it queued. The worker then sleeps before its next pass.
    fn waited_pass(&mut self, host: &mut impl Host) -> Result<(), Fault> {
        self.update(host)?;
        self.next_worker = self.now.saturating_add(20);
        Ok(())
    }

    pub(super) fn has_work(&self) -> bool {
        !self.active.is_empty() || !self.queue.is_empty()
    }

    pub(super) fn clock_origin(&mut self, now: i64) {
        self.now = now;
        self.next_worker = now.saturating_add(20);
        for node in self.nodes.values_mut() {
            node.position_tick = now;
            node.fade_start = node.fade_start.wrapping_add(now as u32);
        }
    }

    fn mark_active(&mut self, id: &[u8]) -> Result<(), Fault> {
        if !self.active.iter().any(|active| active == id) {
            self.active.try_reserve(1).map_err(Fault::Allocation)?;
            self.active.push(names::bytes(id)?);
        }
        Ok(())
    }

    /// Run one queued operation. Returns whether the dispatcher keeps it at
    /// the head of the queue.
    fn apply(
        &mut self,
        id: &[u8],
        operation: Operation,
        host: &mut impl Host,
    ) -> Result<bool, Fault> {
        if let Operation::Pause(pause) = operation {
            self.pause(id, pause, host)?;
            return Ok(false);
        }
        if host.sound_output_enabled()
            && matches!(operation, Operation::Play(_))
            && self.nodes.get(id).is_some_and(|node| node.state == 4)
        {
            self.output_clear(id, host)?;
        }
        let mut volume_request = None;
        let mut started = false;
        let Some(node) = self.nodes.get_mut(id) else {
            return Ok(false);
        };
        match operation {
            Operation::Volume(_) | Operation::Target(_)
                if self.version == 247 && node.state == 0 => {}
            Operation::Start(value) | Operation::Restart(value) if node.state != 0 => {
                let value = if self.version >= 481 && i64::from(value) >= node.file.total_ms {
                    0
                } else {
                    value
                };
                if matches!(operation, Operation::Start(_)) {
                    node.start = value;
                } else {
                    node.restart = value;
                }
            }
            Operation::End(value) if node.state != 0 => {
                node.end = if i64::from(value) > node.file.total_ms {
                    node.file.total_ms as i32
                } else {
                    value
                }
            }
            Operation::Loop(value) if node.state != 0 => node.decoder_loops = value,
            Operation::Pan(value) if node.state != 0 => {
                node.pan = value;
                node.output_pan(id, host)?;
            }
            Operation::Pitch(value) if node.state != 0 => {
                node.pitch = value;
                node.buffer_pitch = value;
                node.output_frequency(id, host)?;
            }
            Operation::Volume(value) => {
                node.volume = value;
                node.target = value;
                node.reference = value;
                volume_request = Some(value);
            }
            Operation::Target(value) => {
                node.reference = node.target;
                node.target = value;
            }
            Operation::Play(fade) => {
                if node.state == 4 {
                    if self.version >= 481 {
                        std::mem::swap(&mut node.origin, &mut node.target);
                    }
                    node.state = 0;
                    node.cleanup();
                    // Earlier dispatchers keep this entry after return 0 and
                    // retry it in state 0.
                    return Ok(self.play_retry == super::SoundPlayRetry::Retry);
                }
                match node.state {
                    0 | 1 => {
                        if node.file.name.is_empty() {
                            return Ok(false);
                        }
                        if node.source_failed {
                            return Ok(false);
                        }
                        let create = !node.buffer;
                        if node.state == 0 {
                            node.buffer_pitch = 256;
                            node.start = 0;
                            node.position = 0;
                            node.end = node.file.total_ms as i32;
                        }
                        if !node.uses_private_wave(self.version)
                            && !host.sound_prepare(&node.file.name).map_err(Fault::Host)?
                        {
                            if self.version == 555 {
                                node.source_failed = node.state == 0;
                                return Ok(false);
                            }
                            return Err(Fault::Invalid("sound decoding"));
                        }
                        if self.version >= 481 && node.start >= node.end {
                            node.start = 0;
                        }
                        node.seek(node.start);
                        node.buffer = true;
                        node.prepared = true;
                        node.position_tick = self.now;
                        if create {
                            node.output_create(id, self.version, host)?;
                        }
                        let old_ring = host
                            .sound_output_enabled()
                            .then(|| node.pcm.snapshot_ring())
                            .transpose()?;
                        node.prefill(self.version)?;
                        if !node.output_half(id, self.version, 0, host)? {
                            if let Some(ring) = old_ring {
                                node.pcm.restore_ring(ring);
                            }
                            node.prepared = false;
                            if self.version == 555 {
                                node.source_failed = node.state == 0;
                                return Ok(false);
                            }
                            return Err(Fault::Invalid("sound decoding"));
                        }
                        node.set_fade(self.now, 0, node.target, fade, 2)?;
                        node.origin = 0;
                        started = true;
                    }
                    2 => node.set_fade(self.now, node.reference, node.target, fade, 2)?,
                    3 => node.set_fade(self.now, node.volume, node.target, fade, 2)?,
                    _ => {}
                }
                if node.playing() {
                    self.mark_active(id)?;
                }
            }
            Operation::Stop(fade) if node.playing() => {
                let base = if node.state == 2 {
                    node.reference
                } else {
                    node.volume
                };
                node.set_fade(self.now, base, 0, fade, 4)?;
            }
            _ => {}
        }
        if let Some(volume) = volume_request {
            self.output_apply_volume(id, volume, None, false, host)?;
        }
        if started {
            self.output_start(id, false, host)?;
        }
        Ok(false)
    }

    fn effective_switches(&self, id: &[u8]) -> (i8, bool) {
        let mut enabled = 1;
        let mut paused = false;
        for id in names::parents(id).chain([id]) {
            if let Some(node) = self.nodes.get(id) {
                enabled &= node.enabled;
                paused |= node.paused;
            }
        }
        (enabled, paused)
    }

    fn pause(&mut self, id: &[u8], pause: bool, host: &mut impl Host) -> Result<(), Fault> {
        let Some(node) = self.nodes.get_mut(id) else {
            return Ok(());
        };
        node.paused = pause;
        self.pause_visit(Some(id), pause, host)
    }

    fn pause_visit(
        &mut self,
        id: Option<&[u8]>,
        pause: bool,
        host: &mut impl Host,
    ) -> Result<(), Fault> {
        let mut targets = Vec::new();
        targets
            .try_reserve(self.nodes.len())
            .map_err(Fault::Allocation)?;
        for key in &self.order {
            if id.is_none_or(|id| key == id || descendant(key, id)) {
                targets.push(names::bytes(key)?);
            }
        }
        // A failure ends the recursive visit. 555 ignores it otherwise.
        targets.sort_by_cached_key(|key| {
            names::parents(key)
                .chain([key.as_slice()])
                .map(|name| self.rank(name))
                .collect::<Vec<_>>()
        });
        for key in targets {
            let (enabled, paused) = self.effective_switches(&key);
            let Some(node) = self.nodes.get_mut(&key) else {
                continue;
            };
            let mut resumed = false;
            if !node.playing() {
                continue;
            }
            if pause {
                if node.pause_tick == 0 && node.buffer {
                    node.count_position(&key, self.version, host)?;
                    output::stop_release(host, &key)?;
                    node.buffer = false;
                    node.prepared = false;
                    node.pause_tick = self.now as u32;
                    if matches!(self.version, 290 | 500) {
                        node.start = 0;
                        node.restart = 0;
                    }
                }
            } else if enabled == 1 && !paused && node.pause_tick != 0 {
                let pause_tick = node.pause_tick;
                node.start = node.time() as i32;
                node.position = 0;
                node.counted_position = 0;
                node.silence_bytes = 0;
                node.refill_half = 1;
                node.pcm.forget_pending();
                if (self.version == 555 || id.is_none()) && node.buffer {
                    // A source loaded during the pause occupies the buffer, so
                    // the new one fails.
                    node.end = node.file.total_ms as i32;
                    return Ok(());
                }
                if matches!(self.version, 290 | 500) {
                    node.end = node.file.total_ms as i32;
                }
                if self.version >= 481 && node.start >= node.end {
                    node.start = 0;
                }
                if !node.uses_private_wave(self.version)
                    && !host.sound_prepare(&node.file.name).map_err(Fault::Host)?
                {
                    if self.version == 555 {
                        return Ok(());
                    }
                    return Err(Fault::Invalid("sound decoding"));
                }
                node.seek(node.start);
                if node.buffer {
                    output::stop_release(host, &key)?;
                }
                node.buffer = true;
                node.prepared = true;
                node.buffer_pitch = node.pitch;
                node.pause_tick = 0;
                node.position_tick = self.now;
                node.output_create(&key, self.version, host)?;
                let old_ring = host
                    .sound_output_enabled()
                    .then(|| node.pcm.snapshot_ring())
                    .transpose()?;
                node.prefill(self.version)?;
                if !node.output_half(&key, self.version, 0, host)? {
                    if let Some(ring) = old_ring {
                        node.pcm.restore_ring(ring);
                    }
                    node.prepared = false;
                    node.pause_tick = pause_tick;
                    if self.version == 555 {
                        return Ok(());
                    }
                    return Err(Fault::Invalid("sound decoding"));
                }
                resumed = true;
            }
            if resumed {
                self.output_start(&key, true, host)?;
            }
        }
        Ok(())
    }

    pub(super) fn window_state(&mut self, background: bool, active: bool, forced: bool) {
        self.window = Some((background, active, forced));
    }

    fn window_pause(&mut self, host: &mut impl Host) {
        if self.version == 247 {
            return;
        }
        let Some((background, active, forced)) = self.window else {
            return;
        };
        if self.version == 290 && background {
            return;
        }
        let paused = if self.version == 290 {
            !active
        } else {
            forced || !background && !active
        };
        // With background execution disabled, forced pause revisits the tree
        // each iteration. Inactive-only pause and background mode are latched.
        if paused != self.global_paused || self.version != 290 && !background && forced {
            self.global_paused = paused;
            // Native workers discard this recursive helper's failure after
            // changing the latch. A failed resume is not retried every tick.
            let _ = self.pause_visit(None, paused, host);
        }
    }

    pub(super) fn command(
        &mut self,
        id: &[u8],
        input: &Decoded<'_>,
        host: &mut impl Host,
    ) -> Result<(), Fault> {
        self.output_tick(host)?;
        let group = names::is_group(id);
        if self.version == 247 && group {
            return Err(Fault::Invalid("sound group request"));
        }
        if !self.nodes.contains_key(id) {
            if group && input.file.is_some() {
                return Err(Fault::Invalid("sound group FILE"));
            }
            if !group && input.file.is_none() {
                return Ok(());
            }
            self.insert(id)?;
        }
        if let Some(file) = &input.file {
            // Host policy: the operations queued before FILE run first.
            self.consume(host)?;
            // FILE queues a clear and waits for state zero (247 `0x4274bc`,
            // 290 `0x435202`, 481 `0x44fe32`, 500 `0x43d915`, 555
            // `0x44dc18`), which the pass that consumes the clear sets
            // before its fades. In state zero it queues nothing (555
            // `0x44db7c`).
            let clear = self.nodes.get(id).is_some_and(|node| node.state != 0);
            if clear {
                self.output_clear(id, host)?;
            }
            if let Some(node) = self.nodes.get_mut(id) {
                node.delete_file();
            }
            if clear {
                self.waited_pass(host)?;
            }
            let asset = host.sound_asset(file.get()).map_err(Fault::Host)?;
            if matches!(asset, SoundAsset::Missing) {
                return Ok(());
            }
            let node = self
                .nodes
                .get_mut(id)
                .ok_or(Fault::Invalid("sound object"))?;
            node.start = 0;
            node.restart = 0;
            node.end = 0;
            node.position = 0;
            node.frame_fraction = 0;
            node.seam = None;
            node.decoder_loops = 0;
            node.pan = 256;
            node.pitch = 256;
            node.buffer_pitch = 256;
            let asset = if node.source_failed {
                match asset {
                    SoundAsset::Loaded(file) => SoundAsset::Invalid {
                        name: file.name,
                        file_type: file.file_type,
                    },
                    asset => asset,
                }
            } else if node.private_uid {
                match asset {
                    SoundAsset::Loaded(file) if file.file_type == 2 => {
                        SoundAsset::Loaded(private_wave(self.version, file.name))
                    }
                    SoundAsset::Invalid { name, file_type: 2 } => {
                        SoundAsset::Loaded(private_wave(self.version, name))
                    }
                    SoundAsset::Loaded(file) if self.version != 247 && file.file_type == 1 => {
                        SoundAsset::Invalid {
                            name: file.name,
                            file_type: 1,
                        }
                    }
                    asset => asset,
                }
            } else {
                asset
            };
            match asset {
                SoundAsset::Loaded(file) => {
                    node.end = file.total_ms as i32;
                    node.file = file;
                    if !node.creatable() {
                        node.source_failed = true;
                        if self.version != 555 {
                            return Err(Fault::Invalid("sound decoding"));
                        }
                    } else {
                        node.state = 1;
                        node.buffer = true;
                        node.output_create(id, self.version, host)?;
                    }
                }
                SoundAsset::Invalid { name, file_type } => {
                    node.file.name = name;
                    node.file.file_type = file_type;
                    node.state = 0;
                    if file_type != 0 {
                        node.source_failed = true;
                    }
                    if file_type == 0 || self.version != 555 {
                        return Err(Fault::Invalid("sound decoding"));
                    }
                }
                SoundAsset::Missing => unreachable!(),
            }
            // FILE then queues the load and waits for it (247 `0x42766d`,
            // 290 `0x43531c`, 481 `0x44ff69`, 500 `0x43da31`, 555
            // `0x44dd95`). The rest of that pass runs before the other fields
            // are queued.
            self.waited_pass(host)?;
        }
        self.arguments(id, input, host)
    }

    /// The arguments after FILE.
    fn arguments(
        &mut self,
        id: &[u8],
        input: &Decoded<'_>,
        host: &mut impl Host,
    ) -> Result<(), Fault> {
        if let Some(value) = input.int(b"E") {
            let node = self
                .nodes
                .get_mut(id)
                .ok_or(Fault::Invalid("sound object"))?;
            node.enabled = value as i8;
            let volume = node.volume;
            self.enqueue(id, Operation::Volume(volume))?;
        }
        for (field, constructor) in [
            (
                b"START".as_slice(),
                Operation::Start as fn(i32) -> Operation,
            ),
            (b"RESTART", Operation::Restart),
            (b"END", Operation::End),
            (b"LOOP", Operation::Loop),
            (b"PAN", Operation::Pan),
            (b"PITCH", Operation::Pitch),
        ] {
            if let Some(value) = input.int(field) {
                if field == b"LOOP" {
                    self.nodes
                        .get_mut(id)
                        .ok_or(Fault::Invalid("sound object"))?
                        .loops = value as i32;
                }
                self.enqueue(id, constructor(value as i32))?;
            }
        }
        if input.int(b"SPEED").is_some() && !matches!(self.version, 247 | 500) {
            self.enqueue(id, Operation::Speed)?;
        }
        if let Some(volume) = input.int(b"VOLUME") {
            self.enqueue(
                id,
                if input.int(b"PLAY").is_some() {
                    Operation::Target(volume as i32)
                } else {
                    Operation::Volume(volume as i32)
                },
            )?;
        }
        if let Some(play) = input.int(b"PLAY") {
            let fade = input.int(b"FADE").unwrap_or(0) as i32;
            self.enqueue(
                id,
                if play == 1 {
                    Operation::Play(fade)
                } else {
                    Operation::Stop(fade)
                },
            )?;
            if play == 1 {
                self.flush(host)?;
            }
        }
        if let Some(pause) = input.int(b"PAUSE") {
            self.enqueue(id, Operation::Pause(pause == 1))?;
            self.flush(host)?;
        }
        Ok(())
    }

    pub(super) fn remove(&mut self, id: &[u8], host: &mut impl Host) -> Result<(), Fault> {
        if !self.nodes.contains_key(id) {
            return Ok(());
        }
        // Host policy: the operations queued before SOUNDEND run first, so
        // none of them refers to a freed object.
        self.consume(host)?;
        // Children go before their group, in list order. Each one queues a
        // clear (247 `0x427a12..0x427a24`, 290 `0x43621f..0x436270`, 481
        // `0x450e5f..0x450ec9`, 500 `0x43e5d3..0x43e624`, 555
        // `0x44eab4..0x44eb43`). For one that plays, SOUNDEND waits for state
        // zero (247 `0x427a26`, 290 `0x436274`, 481 `0x450ecb`, 500
        // `0x43e626`, 555 `0x44eb45`), so the rest of that pass runs with the
        // objects behind it. The clear of a silent object stays queued, and
        // like every operation that nothing waits for (`enqueue`), the worker
        // consumes it at the pass it runs anyway. An unknown ID queues nothing
        // (247 `0x427a00`, 555 `0x44ea30`).
        for key in self.removal_order(id)? {
            if self.nodes[&key].state != 0 {
                self.output_clear(&key, host)?;
                if let Some(node) = self.nodes.get_mut(&key) {
                    node.delete_file();
                }
                self.waited_pass(host)?;
            }
            if host.sound_output_enabled() {
                host.sound_output_dispose(&key).map_err(Fault::Host)?;
            }
        }
        self.nodes
            .retain(|key, _| key != id && !descendant(key, id));
        self.order.retain(|id| self.nodes.contains_key(id));
        self.active.retain(|id| self.nodes.contains_key(id));
        Ok(())
    }

    /// An object and its descendants, each child before its group, in the
    /// native list order (555 `0x44ea70`).
    fn removal_order(&self, id: &[u8]) -> Result<Vec<Vec<u8>>, Fault> {
        let mut targets = self.output_order(|key| key == id || descendant(key, id))?;
        targets.sort_by(|a, b| {
            if a != b && descendant(a, b) {
                std::cmp::Ordering::Less
            } else if a != b && descendant(b, a) {
                std::cmp::Ordering::Greater
            } else {
                names::parents(a)
                    .chain([a.as_slice()])
                    .map(|id| self.rank(id))
                    .cmp(
                        names::parents(b)
                            .chain([b.as_slice()])
                            .map(|id| self.rank(id)),
                    )
            }
        });
        Ok(targets)
    }

    pub(super) fn exists(&self, id: &[u8]) -> bool {
        self.nodes.contains_key(id)
    }

    pub(super) fn filename(&self, id: &[u8]) -> Option<&[u8]> {
        self.nodes.get(id).map(|node| node.file.name.as_slice())
    }

    pub(super) fn query(
        &mut self,
        id: &[u8],
        field: &[u8],
        host: &mut impl Host,
    ) -> Result<i64, Fault> {
        let Some(node) = self.nodes.get_mut(id) else {
            return Ok(0);
        };
        // DATA reads the buffer's own cursor, which moves between updates.
        if matches!(field, b"DATALEFT" | b"DATARIGHT") && !host.owns_sound_cursor() {
            node.advance_cursor(self.now, self.version)?;
        }
        let value = match field {
            b"EXIST" => i64::from(node.file.file_type > 0),
            b"E" if self.version == 247 && node.file.file_type == 0 => 0,
            b"E" => i64::from(node.enabled),
            b"PLAY" => i64::from(node.playing()),
            b"PAUSE" => i64::from(node.paused),
            b"VOLUME" | b"PAN" | b"PITCH" if self.version == 247 && node.file.file_type == 0 => 0,
            b"VOLUME" => i64::from(node.volume),
            b"PAN" => i64::from(node.pan),
            b"PITCH" => i64::from(node.pitch),
            b"FILETYPE" => i64::from(node.file.file_type),
            b"CODEC" => i64::from(node.file.codec),
            b"START" => i64::from(node.start),
            b"RESTART" => i64::from(node.restart),
            b"END" => i64::from(node.end),
            b"LOOP" => i64::from(node.loops),
            b"LOOPCOUNT" => i64::from(node.loop_count),
            b"TIME" => node.time(),
            b"TOTALTIME" => node.file.total_ms,
            b"CHANNEL" => i64::from(node.file.channels),
            b"BIT" => i64::from(node.file.bits_per_sample),
            b"SAMPLING" => i64::from(node.file.sample_rate),
            b"DATALEFT" | b"DATARIGHT" if matches!(self.version, 247 | 290 | 500) => {
                node.byte_rate()
            }
            b"DATALEFT" | b"DATARIGHT" => {
                if !matches!(node.file.channels, 1 | 2)
                    || !matches!(node.file.bits_per_sample, 8 | 16)
                {
                    return Ok(-1);
                }
                // The padding after the last pass is zero bytes. A new buffer
                // is silent.
                let empty = if node.file.bits_per_sample == 8 {
                    128
                } else {
                    0
                };
                if node.uses_private_wave(self.version) && !host.sound_output_enabled() {
                    return Ok(if node.buffer { 0 } else { -1 });
                }
                let right = field == b"DATARIGHT" && node.file.channels == 2;
                let displacement = if right {
                    if node.file.bits_per_sample == 16 {
                        4
                    } else {
                        1
                    }
                } else {
                    0
                };
                let source = if host.sound_output_enabled() {
                    match node.output_sample(id, displacement as u64, self.version, host)? {
                        None => return Ok(0),
                        Some(SoundSamplePosition::SourceByte(byte)) => {
                            if node.uses_private_wave(self.version) {
                                return Ok(0);
                            }
                            byte
                        }
                        Some(SoundSamplePosition::Silence) => return Ok(empty),
                        Some(SoundSamplePosition::Unavailable) => return Ok(-1),
                    }
                } else if let Some(position) = host.sound_position(id).map_err(Fault::Host)? {
                    match position.sample {
                        SoundSamplePosition::SourceByte(byte) => {
                            let Some(source) = byte.checked_add(displacement as u64) else {
                                return Ok(-1);
                            };
                            source
                        }
                        SoundSamplePosition::Silence => return Ok(empty),
                        SoundSamplePosition::Unavailable => return Ok(-1),
                    }
                } else {
                    if !node.buffer {
                        return Ok(-1);
                    }
                    let byte = node.ring_position + displacement;
                    if byte >= node.ring_bytes(self.version) {
                        return Ok(-1);
                    }
                    match node.pcm.source_at(byte) {
                        Some(Some(source)) => source as u64,
                        Some(None) => return Ok(empty),
                        None => return Ok(0),
                    }
                };
                let frame = source / node.block_align() as u64;
                if frame >= node.file.frames {
                    return Ok(-1);
                }
                let channel = ((source % node.block_align() as u64)
                    / u64::from(node.file.bits_per_sample / 8))
                    as u16;
                let Some(sample) = host
                    .sound_sample(&node.file.name, frame, channel)
                    .map_err(Fault::Host)?
                else {
                    return Ok(-1);
                };
                let sample = if node.file.bits_per_sample == 8 {
                    sample / 256
                } else {
                    sample
                };
                i64::from(sample.wrapping_abs())
            }
            _ => return Err(Fault::Unsupported("sound query")),
        };
        Ok(value)
    }
}

/// Whether `id` is below the group `group`. Nothing is below a leaf.
fn descendant(id: &[u8], group: &[u8]) -> bool {
    names::is_group(group) && id.starts_with(group)
}

#[path = "cycle.rs"]
mod cycle;

#[cfg(test)]
#[path = "state_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "recorded_tests.rs"]
mod recorded;
