//! Opening files with the user's programs.

use std::io;
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows_sys::w;

use crate::process;
use crate::system::{system_program, windows_program};
use crate::util::wide;

/// Opens a text file in the program associated with its type, or in Notepad
/// when there is none.
pub fn open_in_editor(path: &Path) -> io::Result<()> {
    if process::is_elevated() {
        // An editor started from here would inherit the administrator
        // rights. Explorer hands the file to the user's own shell instead.
        return through_explorer(path);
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
    std::process::Command::new(system_program("notepad.exe"))
        .arg(path)
        .spawn()
        .map(|_| ())
}

/// Starts a program with the rights of the desktop, also when this process
/// runs with administrator rights.
pub fn start_unelevated(executable: &Path) -> io::Result<()> {
    through_explorer(executable)
}

/// Has the running shell open a file or start a program. What it starts gets
/// the shell's rights and not those of this process.
fn through_explorer(path: &Path) -> io::Result<()> {
    std::process::Command::new(windows_program("explorer.exe"))
        .arg(path)
        .spawn()
        .map(|_| ())
}
