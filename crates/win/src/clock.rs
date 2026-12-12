//! Wall-clock time.

use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

/// The local date and time, e.g. `2026-12-12 17:08:36.947`.
pub fn timestamp() -> String {
    let mut time = SYSTEMTIME::default();
    // SAFETY: `time` is a valid out pointer.
    unsafe { GetLocalTime(&mut time) };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        time.wYear,
        time.wMonth,
        time.wDay,
        time.wHour,
        time.wMinute,
        time.wSecond,
        time.wMilliseconds
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_has_a_fixed_shape() {
        let text = timestamp();
        assert_eq!(text.len(), 23, "{text}");
        let separators: String = text.chars().filter(|c| !c.is_ascii_digit()).collect();
        assert_eq!(separators, "-- ::.");
    }
}
