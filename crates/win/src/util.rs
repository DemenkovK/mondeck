//! Small helpers shared by the Win32 wrappers.

use windows_sys::Win32::Foundation::GetLastError;

/// UTF-16 copy of `text` with a terminating NUL.
pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Text of a NUL-terminated UTF-16 buffer.
pub(crate) fn from_wide(buffer: &[u16]) -> String {
    let end = buffer
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}

pub(crate) fn last_error() -> u32 {
    // SAFETY: GetLastError has no preconditions.
    unsafe { GetLastError() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_strings_are_nul_terminated() {
        assert_eq!(wide("ab"), [0x61, 0x62, 0]);
        assert_eq!(wide(""), [0]);
    }

    #[test]
    fn wide_buffers_stop_at_the_first_nul() {
        assert_eq!(from_wide(&[0x61, 0x62, 0, 0x63]), "ab");
        assert_eq!(from_wide(&[0x61, 0x62]), "ab");
        assert_eq!(from_wide(&[]), "");
        assert_eq!(from_wide(&wide("Экран")), "Экран");
    }
}
