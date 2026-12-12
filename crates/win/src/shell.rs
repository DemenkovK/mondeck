//! Opening files with the user's programs.

use std::io;
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows_sys::w;

use crate::process;
use crate::util::wide;

/// Opens a text file in the program associated with its type, or in Notepad
/// when there is none.
pub fn open_in_editor(path: &Path) -> io::Result<()> {
    if process::is_elevated() {
        // An editor started from here would inherit the administrator
        // rights. Explorer hands the file to the user's own shell instead.
        return std::process::Command::new("explorer.exe")
            .arg(path)
            .spawn()
            .map(|_| ());
    }
    let file = wide(&path.to_string_lossy());
    // SAFETY: both strings are NUL-terminated and outlive the call; the
    // remaining pointer arguments are optional.
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            w!("open"),
            file.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    // ShellExecuteW reports success with a value above 32.
    if result as usize > 32 {
        return Ok(());
    }
    std::process::Command::new("notepad.exe")
        .arg(path)
        .spawn()
        .map(|_| ())
}
