//! Read-only IStream adapter. Layout and methods follow the Windows SDK
//! objidl.h ISequentialStream/IStream definitions. No file URL is exposed.
use std::ffi::c_void;
use std::io::{self, SeekFrom};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU32, Ordering},
};
use windows_sys::Win32::System::Com::STATSTG;
use windows_sys::core::GUID;

use super::{Com, guids::guid};
use crate::movie::reader::Input;

/// Independent logical cursors let a temporary metadata reader fail without
/// changing the live Source Reader's format, cursor or error state.
#[derive(Clone)]
pub(super) struct Source {
    input: Arc<Mutex<Input>>,
    /// Whether the input failed. The system reports the same errors for that
    /// as for a damaged file.
    failed: Arc<AtomicBool>,
    length: u64,
}
impl Source {
    pub fn set_failed(&self, failed: bool) {
        self.failed.store(failed, Ordering::Release);
    }
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }
    pub fn new(mut input: Input) -> io::Result<Self> {
        let length = input.seek(SeekFrom::End(0))?;
        input.rewind()?;
        Ok(Self {
            input: Arc::new(Mutex::new(input)),
            failed: Arc::default(),
            length,
        })
    }
    pub fn cursor(&self) -> Input {
        Box::new(Cursor {
            source: self.clone(),
            position: 0,
        })
    }
}
struct Cursor {
    source: Source,
    position: u64,
}
impl std::io::Read for Cursor {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let mut input = self
            .source
            .input
            .lock()
            .map_err(|_| io::Error::other("movie input lock poisoned"))?;
        let count = input
            .seek(SeekFrom::Start(self.position))
            .and_then(|_| input.read(out))
            .inspect_err(|error| {
                if error.kind() != io::ErrorKind::Interrupted {
                    self.source.set_failed(true);
                }
            })?;
        self.position = self
            .position
            .checked_add(count as u64)
            .ok_or_else(|| io::Error::other("movie cursor overflow"))?;
        Ok(count)
    }
}
impl std::io::Seek for Cursor {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let next = match to {
            SeekFrom::Start(position) => i128::from(position),
            SeekFrom::End(delta) => i128::from(self.source.length) + i128::from(delta),
            SeekFrom::Current(delta) => i128::from(self.position) + i128::from(delta),
        };
        self.position = u64::try_from(next).map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidInput, "invalid movie cursor position")
        })?;
        Ok(self.position)
    }
}

const E_POINTER: i32 = 0x80004003_u32 as i32;
const E_NOTIMPL: i32 = 0x80004001_u32 as i32;
const E_FAIL: i32 = 0x80004005_u32 as i32;
const E_NOINTERFACE: i32 = 0x80004002_u32 as i32;
const ACCESS_DENIED: i32 = 0x80030005_u32 as i32;
const INVALID_FUNCTION: i32 = 0x80030001_u32 as i32;

#[repr(C)]
struct Vtable {
    query: unsafe extern "system" fn(*mut Stream, *const GUID, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut Stream) -> u32,
    release: unsafe extern "system" fn(*mut Stream) -> u32,
    read: unsafe extern "system" fn(*mut Stream, *mut c_void, u32, *mut u32) -> i32,
    write: unsafe extern "system" fn(*mut Stream, *const c_void, u32, *mut u32) -> i32,
    seek: unsafe extern "system" fn(*mut Stream, i64, u32, *mut u64) -> i32,
    set_size: unsafe extern "system" fn(*mut Stream, u64) -> i32,
    copy_to: unsafe extern "system" fn(*mut Stream, *mut c_void, u64, *mut u64, *mut u64) -> i32,
    commit: unsafe extern "system" fn(*mut Stream, u32) -> i32,
    revert: unsafe extern "system" fn(*mut Stream) -> i32,
    lock_region: unsafe extern "system" fn(*mut Stream, u64, u64, u32) -> i32,
    unlock_region: unsafe extern "system" fn(*mut Stream, u64, u64, u32) -> i32,
    stat: unsafe extern "system" fn(*mut Stream, *mut STATSTG, u32) -> i32,
    clone_stream: unsafe extern "system" fn(*mut Stream, *mut *mut c_void) -> i32,
}

static VTABLE: Vtable = Vtable {
    query,
    add_ref,
    release,
    read,
    write,
    seek,
    set_size,
    copy_to,
    commit,
    revert,
    lock_region: region,
    unlock_region: region,
    stat,
    clone_stream,
};

#[repr(C)]
struct Stream {
    vtable: &'static Vtable,
    references: AtomicU32,
    source: Mutex<Input>,
    length: u64,
}

pub(super) fn create(mut source: Input) -> io::Result<Com> {
    let length = source.seek(SeekFrom::End(0))?;
    source.rewind()?;
    let object = Box::new(Stream {
        vtable: &VTABLE,
        references: AtomicU32::new(1),
        source: Mutex::new(source),
        length,
    });
    // The first field is the IStream vtable. The initial reference belongs
    // to Com; Release frees the allocation after MF releases its references.
    // SAFETY: Box supplies a non-null repr(C) IStream object with a static SDK-layout vtable and one initial owned reference.
    Ok(unsafe { Com::owned(Box::into_raw(object).cast()) })
}

unsafe extern "system" fn query(this: *mut Stream, iid: *const GUID, out: *mut *mut c_void) -> i32 {
    if iid.is_null() || out.is_null() {
        return E_POINTER;
    }
    // SAFETY: The COM caller supplies a writable interface out pointer; its null case was rejected above.
    unsafe {
        *out = std::ptr::null_mut();
    }
    let supported = [
        guid(0x0000000000000000c000000000000046), // IUnknown
        guid(0x0c733a302a1c11ceade500aa0044773d), // ISequentialStream
        guid(0x0000000c00000000c000000000000046), // IStream
        guid(0x94ea2b94e9cc49e0c0ffee64ca8f5b90),
    ]; // IAgileObject
    if supported
        .iter()
        // SAFETY: The COM caller supplies a readable IID; its null case was rejected above.
        .any(|value| unsafe { super::same_guid(value, &*iid) })
    {
        // SAFETY: The caller owns a live reference to this object; the valid output receives the same interface with an added reference.
        unsafe {
            *out = this.cast();
            add_ref(this);
        }
        0
    } else {
        E_NOINTERFACE
    }
}

unsafe extern "system" fn add_ref(this: *mut Stream) -> u32 {
    // SAFETY: The COM caller holds a live reference to this repr(C) Stream; its reference counter is atomic for MF workers.
    unsafe { (*this).references.fetch_add(1, Ordering::Relaxed) + 1 }
}

unsafe extern "system" fn release(this: *mut Stream) -> u32 {
    // SAFETY: The COM caller releases one live reference; the atomic decrement identifies the sole final owner.
    let remaining = unsafe { (*this).references.fetch_sub(1, Ordering::Release) - 1 };
    if remaining == 0 {
        std::sync::atomic::fence(Ordering::Acquire);
        // User-defined readers may have a panicking Drop; never unwind through COM.
        // SAFETY: This is the final reference and the acquire fence observes previous owners; this allocation came from Box::into_raw.
        let _ = catch_unwind(AssertUnwindSafe(|| unsafe {
            drop(Box::from_raw(this));
        }));
    }
    remaining
}

unsafe extern "system" fn read(
    this: *mut Stream,
    output: *mut c_void,
    count: u32,
    written: *mut u32,
) -> i32 {
    if !written.is_null() {
        // SAFETY: A non-null optional pcbRead points to caller-owned writable u32 storage for this call.
        unsafe {
            *written = 0;
        }
    }
    if count == 0 {
        return 0;
    }
    if output.is_null() || count as usize > isize::MAX as usize {
        return E_POINTER;
    }
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: The COM caller holds a reference throughout Read; Mutex serializes access to the Send input across MF workers.
        let Ok(mut source) = (unsafe { &*this }).source.lock() else {
            return E_FAIL;
        };
        // IStream::Read's caller owns a writable region of count bytes.
        // SAFETY: IStream::Read grants exclusive writable count bytes; null, zero length and isize bounds were checked above. The caller need not initialize them, so they are zeroed before a slice refers to them.
        let output = unsafe {
            output.cast::<u8>().write_bytes(0, count as usize);
            std::slice::from_raw_parts_mut(output.cast::<u8>(), count as usize)
        };
        let mut total = 0;
        while total < output.len() {
            match source.read(&mut output[total..]) {
                Ok(0) => break,
                Ok(count) => {
                    total += count;
                    if !written.is_null() {
                        // SAFETY: The optional writable count output remains valid throughout this COM call; total never exceeds the u32 request.
                        unsafe {
                            *written = total as u32;
                        }
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return E_FAIL,
            }
        }
        i32::from(total != output.len()) // S_FALSE only at end of stream.
    }))
    .unwrap_or(E_FAIL)
}

unsafe extern "system" fn seek(
    this: *mut Stream,
    offset: i64,
    origin: u32,
    position: *mut u64,
) -> i32 {
    let target = match origin {
        0 if offset >= 0 => SeekFrom::Start(offset as u64),
        1 => SeekFrom::Current(offset),
        2 => SeekFrom::End(offset),
        _ => return INVALID_FUNCTION,
    };
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: The COM caller holds a live reference throughout Seek; Mutex serializes all underlying cursor operations.
        let Ok(mut source) = (unsafe { &*this }).source.lock() else {
            return E_FAIL;
        };
        match source.seek(target) {
            Ok(value) => {
                if !position.is_null() {
                    // SAFETY: The optional COM position output points to writable u64 storage valid throughout this call.
                    unsafe {
                        *position = value;
                    }
                }
                0
            }
            Err(_) => INVALID_FUNCTION,
        }
    }))
    .unwrap_or(E_FAIL)
}

unsafe extern "system" fn stat(this: *mut Stream, result: *mut STATSTG, _flags: u32) -> i32 {
    if result.is_null() {
        return E_POINTER;
    }
    // SAFETY: The caller holds a live Stream reference and supplies writable STATSTG storage; the null output was rejected.
    unsafe {
        *result = STATSTG {
            r#type: 2,
            cbSize: (*this).length,
            ..STATSTG::default()
        };
    }
    0
}
unsafe extern "system" fn write(_: *mut Stream, _: *const c_void, _: u32, count: *mut u32) -> i32 {
    if !count.is_null() {
        // SAFETY: A non-null optional COM output points to writable u32 storage even though this read-only method fails.
        unsafe {
            *count = 0;
        }
    }
    ACCESS_DENIED
}
unsafe extern "system" fn set_size(_: *mut Stream, _: u64) -> i32 {
    ACCESS_DENIED
}
unsafe extern "system" fn copy_to(
    _: *mut Stream,
    _: *mut c_void,
    _: u64,
    read: *mut u64,
    written: *mut u64,
) -> i32 {
    if !read.is_null() {
        // SAFETY: A non-null optional COM output points to writable u64 storage valid throughout this call.
        unsafe {
            *read = 0;
        }
    }
    if !written.is_null() {
        // SAFETY: A non-null optional COM output points to writable u64 storage valid throughout this call.
        unsafe {
            *written = 0;
        }
    }
    E_NOTIMPL
}
unsafe extern "system" fn commit(_: *mut Stream, _: u32) -> i32 {
    0
}
unsafe extern "system" fn revert(_: *mut Stream) -> i32 {
    E_NOTIMPL
}
unsafe extern "system" fn region(_: *mut Stream, _: u64, _: u64, _: u32) -> i32 {
    INVALID_FUNCTION
}
unsafe extern "system" fn clone_stream(_: *mut Stream, out: *mut *mut c_void) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: The COM caller supplies writable interface-pointer storage; its null case was rejected above.
    unsafe {
        *out = std::ptr::null_mut();
    }
    E_NOTIMPL
}
