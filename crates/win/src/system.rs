//! Programs that belong to Windows, by their full path.
//!
//! This process may run with administrator rights. A program started by its
//! name alone is looked up along a search path, and an ordinary user can
//! change parts of that path; a full path leaves nothing to look up. The
//! directories are asked from Windows itself and not read from environment
//! variables, which the user controls as well.

use std::path::PathBuf;

use windows_sys::Win32::System::SystemInformation::{GetSystemDirectoryW, GetWindowsDirectoryW};

use crate::util::from_wide;

/// Path of a program in the system directory, such as `schtasks.exe`.
pub fn system_program(name: &str) -> PathBuf {
    directory(GetSystemDirectoryW).join(name)
}

/// Path of a program in the Windows directory, such as `explorer.exe`.
pub fn windows_program(name: &str) -> PathBuf {
    directory(GetWindowsDirectoryW).join(name)
}

fn directory(query: unsafe extern "system" fn(*mut u16, u32) -> u32) -> PathBuf {
    let mut buffer = [0u16; 512];
    // SAFETY: the buffer is writable for the length passed along with it.
    let length = unsafe { query(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    if length == 0 || length >= buffer.len() {
        // Does not happen on a working system. An empty directory leaves the
        // bare program name, which is still found the ordinary way.
        return PathBuf::new();
    }
    PathBuf::from(from_wide(&buffer[..length]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_of_windows_are_found_where_windows_says() {
        let tasks = system_program("schtasks.exe");
        assert!(tasks.is_absolute(), "{}", tasks.display());
        assert!(tasks.is_file(), "{}", tasks.display());

        let explorer = windows_program("explorer.exe");
        assert!(explorer.is_absolute(), "{}", explorer.display());
        assert!(explorer.is_file(), "{}", explorer.display());

        assert!(tasks.starts_with(explorer.parent().expect("a directory")));
    }
}
