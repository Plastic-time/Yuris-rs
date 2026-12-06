use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

/// The same local civil time source used by the 555 calendar getter.
pub struct WindowsCalendar;

impl yuris_core::vm::CalendarSource for WindowsCalendar {
    #[allow(unsafe_code)]
    fn local_fields(&self) -> [u16; 8] {
        let mut time = SYSTEMTIME {
            wYear: 0,
            wMonth: 0,
            wDayOfWeek: 0,
            wDay: 0,
            wHour: 0,
            wMinute: 0,
            wSecond: 0,
            wMilliseconds: 0,
        };
        // SAFETY: GetLocalTime writes the complete live SYSTEMTIME allocation.
        unsafe {
            GetLocalTime(&mut time);
        }
        [
            time.wYear,
            time.wMonth,
            time.wDay,
            time.wDayOfWeek,
            time.wHour,
            time.wMinute,
            time.wSecond,
            time.wMilliseconds,
        ]
    }
}
