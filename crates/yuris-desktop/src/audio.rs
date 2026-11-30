//! waveOut owns only copied software PCM. No callbacks touch application data.

use std::cell::UnsafeCell;
use std::io;
use std::mem::size_of;
use std::ptr::{addr_of, null_mut};
use std::time::{Duration, Instant};

use windows_sys::Win32::Media::Audio::*;
use windows_sys::Win32::Media::Multimedia::{
    DRV_QUERYFUNCTIONINSTANCEID, DRV_QUERYFUNCTIONINSTANCEIDSIZE, DRVM_MAPPER_PREFERRED_GET,
};
use windows_sys::Win32::Media::{MMTIME, TIME_BYTES, TIME_MS, TIME_SAMPLES};
use yuris_host::{AudioDevice, AudioDeviceStatus, OUTPUT_RATE};

fn thread_priority(version: u32) -> Option<i32> {
    (version == 481).then_some(-1)
}

/// The inspected 481 worker requests BELOW_NORMAL. Other inspected startup
/// chains make no priority request. Processor affinity remains an OS choice.
pub fn configure_sound_thread(version: u32) {
    if let Some(priority) = thread_priority(version) {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority};
        unsafe {
            SetThreadPriority(GetCurrentThread(), priority);
        }
    }
}

const FRAMES: usize = 441;
const SLOTS: usize = 64;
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
    pcm: Box<[u8; FRAMES * 4]>,
}
impl Packet {
    fn pointer(&self) -> *mut WAVEHDR {
        self.header.0.get()
    }
    fn queued(&self) -> bool {
        // The driver changes these flags until it returns this prepared block.
        unsafe { std::ptr::read_volatile(addr_of!((*self.pointer()).dwFlags)) & WHDR_INQUEUE != 0 }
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

pub struct WaveOut {
    api: Api,
    handle: HWAVEOUT,
    packets: Vec<Packet>,
    endpoint: Option<(u32, Vec<u16>)>,
    check_at: Instant,
    position_type: Option<u32>,
    last_position: u32,
    position_epoch: u64,
    muted: bool,
}

impl WaveOut {
    pub fn new(muted: bool) -> Self {
        Self {
            api: SYSTEM,
            handle: null_mut(),
            packets: Vec::new(),
            endpoint: None,
            check_at: Instant::now(),
            position_type: None,
            last_position: 0,
            position_epoch: 0,
            muted,
        }
    }
}

impl AudioDevice for WaveOut {
    fn open(&mut self) -> io::Result<()> {
        self.close();
        if !self.handle.is_null() {
            return Err(io::Error::other("audio driver did not release its buffers"));
        }
        let endpoint = (self.api.preferred)()?;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 2,
            nSamplesPerSec: OUTPUT_RATE,
            nAvgBytesPerSec: OUTPUT_RATE * 4,
            nBlockAlign: 4,
            wBitsPerSample: 16,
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
            let mut pcm = Box::new([0; FRAMES * 4]);
            let packet = Packet {
                header: Box::new(Header(UnsafeCell::new(WAVEHDR {
                    lpData: pcm.as_mut_ptr(),
                    dwBufferLength: (FRAMES * 4) as u32,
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
        self.position_epoch = 0;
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
        let mut time = MMTIME {
            wType: TIME_SAMPLES,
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
        // A driver may return a different unit from the requested samples.
        // Extend that raw counter before conversion; bytes wrap every ~6.8 h.
        // Changing units mid-stream loses the comparable counter, so reopen.
        if self.position_type.is_some_and(|kind| kind != time.wType) {
            return Err(io::Error::other("audio position format changed"));
        }
        self.position_type = Some(time.wType);
        if position < self.last_position && self.last_position - position > 0x8000_0000 {
            self.position_epoch += 1u64 << 32;
        }
        self.last_position = position;
        let position = self.position_epoch + u64::from(position);
        let played_frames = match time.wType {
            TIME_BYTES => position / 4,
            TIME_MS => {
                position
                    .checked_mul(u64::from(OUTPUT_RATE))
                    .ok_or_else(|| io::Error::other("audio position overflow"))?
                    / 1000
            }
            _ => position,
        };
        Ok(AudioDeviceStatus {
            played_frames,
            writable_frames: self
                .packets
                .iter()
                .filter(|packet| !packet.queued())
                .count()
                * FRAMES,
        })
    }

    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.handle.is_null() || !bytes.len().is_multiple_of(4) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid audio write",
            ));
        }
        let Some(packet) = self.packets.iter_mut().find(|packet| !packet.queued()) else {
            return Ok(0);
        };
        let count = bytes.len().min(packet.pcm.len());
        if count == 0 {
            return Ok(0);
        }
        if self.muted {
            packet.pcm[..count].fill(0);
        } else {
            packet.pcm[..count].copy_from_slice(&bytes[..count]);
        }
        unsafe {
            (*packet.pointer()).dwBufferLength = count as u32;
            checked((self.api.write)(self.handle, packet.pointer(), HEADER_SIZE))?;
        }
        Ok(count / 4)
    }

    fn close(&mut self) {
        if self.handle.is_null() {
            return;
        }
        unsafe {
            // Reset returns all pending blocks. Unprepare before their storage
            // is freed, then close. No function or window callback was installed.
            let _ = (self.api.reset)(self.handle);
            self.packets.retain(|packet| {
                (self.api.unprepare)(self.handle, packet.pointer(), HEADER_SIZE) != 0
            });
            let closed = (self.api.close)(self.handle);
            if closed == 0 {
                self.handle = null_mut();
                self.packets.clear();
            }
        }
        // On failure keep both handle and driver-owned blocks for the next
        // close attempt. Open cannot allocate another set while this one lives.
        self.endpoint = None;
    }
}

impl Drop for WaveOut {
    fn drop(&mut self) {
        self.close();
        if !self.handle.is_null() {
            // The final close may fail on a broken driver. There is no callback
            // or thread to retain; its bounded PCM/header storage must stay valid.
            for packet in self.packets.drain(..) {
                Box::leak(Box::new(packet));
            }
        }
    }
}

#[cfg(test)]
#[path = "audio_tests.rs"]
mod tests;
