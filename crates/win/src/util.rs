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

/// Text of a NUL-terminated UTF-16 string that Windows handed out.
///
/// # Safety
///
/// `text` must point to UTF-16 units that end with a NUL, all of them
/// readable for the duration of the call.
pub(crate) unsafe fn from_wide_pointer(text: *const u16) -> String {
    let mut length = 0;
    // SAFETY: the caller guarantees a terminating NUL, so every unit up to
    // and including it may be read.
    while unsafe { *text.add(length) } != 0 {
        length += 1;
    }
    // SAFETY: the units counted above are readable and initialised.
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, length) })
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

    #[test]
    fn wide_pointers_are_read_up_to_the_nul() {
        let text = wide("Экран 1");
        // SAFETY: `wide` ends the buffer with a NUL.
        assert_eq!(unsafe { from_wide_pointer(text.as_ptr()) }, "Экран 1");
        let empty = wide("");
        // SAFETY: as above.
        assert_eq!(unsafe { from_wide_pointer(empty.as_ptr()) }, "");
    }
}
