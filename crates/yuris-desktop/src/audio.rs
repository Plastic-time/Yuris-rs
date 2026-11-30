//! waveOut owns only copied software PCM. No callbacks touch application data.

use std::cell::UnsafeCell;
use std::io;
use std::mem::size_of;
use std::ptr::{addr_of, null_mut};
use std::time::{Duration, Instant};

use windows_sys::Win32::Media::Audio::*;
use windows_sys::Win32::Media::Multimedia::{
    DRV_QUERYFUNCTIONINSTANCEID, DRV_QUERYFUNCTIONINSTANCEIDSIZE, DRVM_MAPPER_PREFERRED_GET,
    WAVE_FORMAT_IEEE_FLOAT,
};
use windows_sys::Win32::Media::{MMTIME, TIME_BYTES, TIME_MS, TIME_SAMPLES};
use yuris_host::{AudioDevice, AudioDeviceStatus, OUTPUT_RATE};

/// For a thread that feeds the device, or mixes for the one that does. On a
/// busy machine a thread of ordinary priority waits for longer than the queue
/// lasts. The system's own mixer, which the engine leaves this to, runs at
/// such a priority too. The class ends with the thread.
pub fn raise_sound_thread() {
    use windows_sys::Win32::System::Threading::{
        AvSetMmThreadCharacteristicsW, GetCurrentThread, SetThreadPriority,
        THREAD_PRIORITY_TIME_CRITICAL,
    };
    let mut task = 0;
    unsafe {
        let class = windows_sys::core::w!("Pro Audio");
        if AvSetMmThreadCharacteristicsW(class, &mut task).is_null() {
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        }
    }
}

const FRAMES: usize = 441;
const SLOTS: usize = 64;
const FRAME_BYTES: usize = size_of::<[f32; 2]>();
/// A position this much behind the last one is noise, not a restart: 100 ms.
const MAX_JITTER: u64 = OUTPUT_RATE as u64 / 10;
const HEADER_SIZE: u32 = size_of::<WAVEHDR>() as u32;

type HeaderCall = unsafe extern "system" fn(HWAVEOUT, *mut WAVEHDR, u32) -> u32;
#[derive(Clone, Copy)]
struct Api {
    preferred: fn() -> io::Result<(u32, Vec<u16>)>,
    open: unsafe extern "system" fn(
        *mut HWAVEOUT,
        u32,
        *const WAVEFORMATEX,
        usize,
        usize,
        MIDI_WAVE_OPEN_TYPE,
    ) -> u32,
    prepare: HeaderCall,
    unprepare: HeaderCall,
    write: HeaderCall,
    reset: unsafe extern "system" fn(HWAVEOUT) -> u32,
    close: unsafe extern "system" fn(HWAVEOUT) -> u32,
    position: unsafe extern "system" fn(HWAVEOUT, *mut MMTIME, u32) -> u32,
}
const SYSTEM: Api = Api {
    preferred,
    open: waveOutOpen,
    prepare: waveOutPrepareHeader,
    unprepare: waveOutUnprepareHeader,
    write: waveOutWrite,
    reset: waveOutReset,
    close: waveOutClose,
    position: waveOutGetPosition,
};

// WAVEHDR is packed in the bindings. Its DWORD flags are naturally aligned
// in this allocation on both Win32 and Win64, including for volatile reads.
#[repr(align(8))]
struct Header(UnsafeCell<WAVEHDR>);
struct Packet {
    header: Box<Header>,
    // The driver reads this through the pointer in the header.
    pcm: Box<UnsafeCell<[[f32; 2]; FRAMES]>>,
}
#[cfg(test)]
impl Drop for Packet {
    fn drop(&mut self) {
        tests::FREED.with(|freed| freed.set(freed.get() + 1));
    }
}
impl Packet {
    fn pointer(&self) -> *mut WAVEHDR {
        self.header.0.get()
    }
    fn queued(&self) -> bool {
        // The driver changes these flags until it returns this prepared block.
        let flags = unsafe { std::ptr::read_volatile(addr_of!((*self.pointer()).dwFlags)) };
        // What the driver did with the block happened before it gave it back.
        std::sync::atomic::fence(std::sync::atomic::Ordering::Acquire);
        flags & WHDR_INQUEUE != 0
    }
}

fn checked(result: u32) -> io::Result<()> {
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::other(format!("waveOut error {result}")))
    }
}

fn preferred() -> io::Result<(u32, Vec<u16>)> {
    let mut id = u32::MAX;
    let mut flags = 0u32;
    unsafe {
        checked(waveOutMessage(
            WAVE_MAPPER as usize as HWAVEOUT,
            DRVM_MAPPER_PREFERRED_GET,
            (&mut id as *mut u32) as usize,
            (&mut flags as *mut u32) as usize,
        ))?;
        if id == u32::MAX {
            return Err(io::Error::other("no default audio device"));
        }
        let mut bytes = 0u32;
        checked(waveOutMessage(
            id as usize as HWAVEOUT,
            DRV_QUERYFUNCTIONINSTANCEIDSIZE,
            (&mut bytes as *mut u32) as usize,
            0,
        ))?;
        if bytes == 0 || bytes > 64 * 1024 || !bytes.is_multiple_of(2) {
            return Err(io::Error::other("invalid audio endpoint identity"));
        }
        let mut name = vec![0u16; bytes as usize / 2];
        checked(waveOutMessage(
            id as usize as HWAVEOUT,
            DRV_QUERYFUNCTIONINSTANCEID,
            name.as_mut_ptr() as usize,
            bytes as usize,
        ))?;
        Ok((id, name))
    }
}

/// An open handle and the blocks its driver may still touch.
struct Stream {
    handle: HWAVEOUT,
    packets: Vec<Packet>,
}

impl Stream {
    /// Reset returns all pending blocks. Unprepare before their storage is
    /// freed, then close. No function or window callback was installed. On
    /// failure keep both for the next attempt.
    fn close(&mut self, api: &Api) -> bool {
        unsafe {
            let _ = (api.reset)(self.handle);
            self.packets
                .retain(|packet| (api.unprepare)(self.handle, packet.pointer(), HEADER_SIZE) != 0);
            (api.close)(self.handle) == 0
        }
    }
}

/// An unplugged device whose driver refuses to close must not keep the next
/// one from opening. Each of these holds 220 KB.
const MAX_ABANDONED: usize = 4;

pub struct WaveOut {
    api: Api,
    handle: HWAVEOUT,
    packets: Vec<Packet>,
    abandoned: Vec<Stream>,
    endpoint: Option<(u32, Vec<u16>)>,
    check_at: Instant,
    position_type: Option<u32>,
    last_position: u32,
    position: u64,
    muted: bool,
}

impl WaveOut {
    pub fn new(muted: bool) -> Self {
        Self {
            api: SYSTEM,
            handle: null_mut(),
            packets: Vec::new(),
            abandoned: Vec::new(),
            endpoint: None,
            check_at: Instant::now(),
            position_type: None,
            last_position: 0,
            position: 0,
            muted,
        }
    }
}

impl AudioDevice for WaveOut {
    fn open(&mut self) -> io::Result<()> {
        self.close();
        let api = self.api;
        self.abandoned.retain_mut(|stream| !stream.close(&api));
        if !self.handle.is_null() {
            if self.abandoned.len() == MAX_ABANDONED {
                return Err(io::Error::other("audio driver did not release its buffers"));
            }
            self.abandoned.push(Stream {
                handle: std::mem::replace(&mut self.handle, null_mut()),
                packets: std::mem::take(&mut self.packets),
            });
        }
        let endpoint = (self.api.preferred)()?;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
            nChannels: 2,
            nSamplesPerSec: OUTPUT_RATE,
            nAvgBytesPerSec: OUTPUT_RATE * FRAME_BYTES as u32,
            nBlockAlign: FRAME_BYTES as u16,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        unsafe {
            checked((self.api.open)(
                &mut self.handle,
                endpoint.0,
                &format,
                0,
                0,
                CALLBACK_NULL,
            ))?;
        }
        for _ in 0..SLOTS {
            let pcm = Box::new(UnsafeCell::new([[0.0; 2]; FRAMES]));
            let packet = Packet {
                header: Box::new(Header(UnsafeCell::new(WAVEHDR {
                    lpData: pcm.get().cast(),
                    dwBufferLength: (FRAMES * FRAME_BYTES) as u32,
                    ..WAVEHDR::default()
                }))),
                pcm,
            };
            let prepared =
                unsafe { (self.api.prepare)(self.handle, packet.pointer(), HEADER_SIZE) };
            if let Err(error) = checked(prepared) {
                self.close();
                return Err(error);
            }
            self.packets.push(packet);
        }
        self.endpoint = Some(endpoint);
        self.check_at = Instant::now() + Duration::from_secs(1);
        self.position_type = None;
        self.last_position = 0;
        self.position = 0;
        Ok(())
    }

    fn status(&mut self) -> io::Result<AudioDeviceStatus> {
        if self.handle.is_null() {
            return Err(io::Error::other("audio device is closed"));
        }
        if Instant::now() >= self.check_at {
            self.check_at = Instant::now() + Duration::from_secs(1);
            if Some((self.api.preferred)()?) != self.endpoint {
                return Err(io::Error::other("default audio device changed"));
            }
        }
        // Some drivers wrap the sample count well before 2^32, because they
        // derive it from another counter. Bytes wrap where a DWORD does.
        let mut time = MMTIME {
            wType: TIME_BYTES,
            ..MMTIME::default()
        };
        let position = unsafe {
            checked((self.api.position)(
                self.handle,
                &mut time,
                size_of::<MMTIME>() as u32,
            ))?;
            match time.wType {
                TIME_SAMPLES => time.u.sample,
                TIME_BYTES => time.u.cb,
                TIME_MS => time.u.ms,
                _ => return Err(io::Error::other("unsupported audio position format")),
            }
        };
        // A driver may return a different unit from the requested bytes.
        // Extend that raw counter before conversion; bytes wrap every ~3.4 h.
        // Changing units mid-stream loses the comparable counter, so reopen.
        if self.position_type.is_some_and(|kind| kind != time.wType) {
            return Err(io::Error::other("audio position format changed"));
        }
        self.position_type = Some(time.wType);
        let frames = |units: u64| match time.wType {
            TIME_BYTES => units / FRAME_BYTES as u64,
            TIME_MS => units.saturating_mul(u64::from(OUTPUT_RATE)) / 1000,
            _ => units,
        };
        let moved = position.wrapping_sub(self.last_position) as i32;
        if moved >= 0 {
            self.last_position = position;
            self.position += moved as u64;
        } else if frames(u64::from(moved.unsigned_abs())) > MAX_JITTER {
            return Err(io::Error::other("audio position moved backwards"));
        }
        Ok(AudioDeviceStatus {
            played_frames: frames(self.position),
            writable_frames: self
                .packets
                .iter()
                .filter(|packet| !packet.queued())
                .count()
                * FRAMES,
        })
    }

    fn write(&mut self, frames: &[[f32; 2]]) -> io::Result<usize> {
        if self.handle.is_null() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid audio write",
            ));
        }
        let Some(packet) = self.packets.iter_mut().find(|packet| !packet.queued()) else {
            return Ok(0);
        };
        let pcm = packet.pcm.get_mut();
        let count = frames.len().min(pcm.len());
        if count == 0 {
            return Ok(0);
        }
        if self.muted {
            pcm[..count].fill([0.0; 2]);
        } else {
            pcm[..count].copy_from_slice(&frames[..count]);
        }
        unsafe {
            (*packet.pointer()).dwBufferLength = (count * FRAME_BYTES) as u32;
            checked((self.api.write)(self.handle, packet.pointer(), HEADER_SIZE))?;
        }
        Ok(count)
    }

    fn close(&mut self) {
        if self.handle.is_null() {
            return;
        }
        let mut stream = Stream {
            handle: std::mem::replace(&mut self.handle, null_mut()),
            packets: std::mem::take(&mut self.packets),
        };
        if !stream.close(&self.api) {
            self.handle = stream.handle;
            self.packets = stream.packets;
        }
        self.endpoint = None;
    }
}

impl Drop for WaveOut {
    fn drop(&mut self) {
        self.close();
        let api = self.api;
        self.abandoned.retain_mut(|stream| !stream.close(&api));
        // The final close may fail on a broken driver. There is no callback
        // or thread to retain; its bounded PCM/header storage must stay valid.
        std::mem::forget(std::mem::take(&mut self.packets));
        std::mem::forget(std::mem::take(&mut self.abandoned));
    }
}

#[cfg(test)]
#[path = "audio_tests.rs"]
mod tests;
