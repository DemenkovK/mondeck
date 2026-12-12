//! Facts about, and precautions for, the current process.

use std::io;
use std::ptr::null_mut;
use std::time::Duration;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LocalFree, WAIT_OBJECT_0};
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{
    GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER, TokenElevation, TokenUser,
};
use windows_sys::Win32::System::LibraryLoader::{
    LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};

use crate::util::from_wide_pointer;

/// True when the process runs with administrator rights.
pub fn is_elevated() -> bool {
    let mut token: HANDLE = null_mut();
    // SAFETY: the pseudo handle of the current process is always valid and
    // `token` is a valid out pointer.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return false;
    }
    let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut returned = 0u32;
    // SAFETY: the buffer is a TOKEN_ELEVATION of the size given, which is
    // what this information class fills in.
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            (&raw mut elevation).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
    };
    // SAFETY: the token was opened above and is not used again.
    unsafe { CloseHandle(token) };
    ok != 0 && elevation.TokenIsElevated != 0
}

/// The security identifier of the user this process runs as, in its text
/// form: `S-1-5-21-…`.
pub fn user_sid() -> io::Result<String> {
    let mut token: HANDLE = null_mut();
    // SAFETY: the pseudo handle of the current process is always valid and
    // `token` is a valid out pointer.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // A TOKEN_USER is followed by the identifier it points to, which takes
    // at most 68 bytes. The buffer is made of u64 for the alignment.
    let mut buffer = [0u64; 16];
    let mut returned = 0u32;
    // SAFETY: the buffer is writable for the size given.
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            size_of_val(&buffer) as u32,
            &mut returned,
        )
    };
    let failure = io::Error::last_os_error();
    // SAFETY: the token was opened above and is not used again.
    unsafe { CloseHandle(token) };
    if ok == 0 {
        return Err(failure);
    }
    // SAFETY: on success the buffer starts with a TOKEN_USER, for which it
    // is large and aligned enough.
    let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
    let mut text = null_mut();
    // SAFETY: the identifier was just filled in and lives in `buffer`;
    // `text` receives a string that is freed below.
    if unsafe { ConvertSidToStringSidW(user.User.Sid, &mut text) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: on success `text` is a NUL-terminated string allocated with
    // LocalAlloc, read here and freed exactly once.
    let sid = unsafe {
        let sid = from_wide_pointer(text);
        LocalFree(text.cast());
        sid
    };
    Ok(sid)
}

/// Waits for another process to exit. Returns `None` when the process may
/// not be waited on, which is the case for one that runs with administrator
/// rights while this one does not; otherwise whether it exited in time.
pub fn wait_for_exit(process_id: u32, timeout: Duration) -> Option<bool> {
    // SAFETY: OpenProcess validates the identifier itself.
    let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, process_id) };
    if process.is_null() {
        return None;
    }
    let milliseconds = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX - 1);
    // SAFETY: the handle was just opened, is waited on while open and closed
    // exactly once.
    let exited = unsafe {
        let result = WaitForSingleObject(process, milliseconds);
        CloseHandle(process);
        result == WAIT_OBJECT_0
    };
    Some(exited)
}

/// Makes libraries that are loaded by name from now on come from the system
/// directory only. This program ships no libraries of its own, and it may run
/// elevated, when a library planted next to it or in the working directory
/// would be run with administrator rights.
pub fn load_libraries_from_system_only() {
    // SAFETY: the flag is one of the documented values. A failure leaves the
    // default search order in place, which is no worse than not calling.
    unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elevation_can_be_queried() {
        // Build machines run tests both ways; only the query must work.
        let _ = is_elevated();
    }

    #[test]
    fn user_is_identified() {
        let sid = user_sid().expect("the process has a user");
        assert!(sid.starts_with("S-1-"), "{sid}");
        assert!(sid.is_ascii());
    }

    #[test]
    fn exit_of_another_process_can_be_awaited() {
        let mut child = std::process::Command::new(crate::system::system_program("cmd.exe"))
            .args(["/c", "exit"])
            .spawn()
            .expect("cmd starts");
        let exited = wait_for_exit(child.id(), Duration::from_secs(30));
        child.wait().expect("cmd exits");
        assert_eq!(exited, Some(true));
    }

    #[test]
    fn a_process_that_is_alive_is_not_reported_as_gone() {
        // This very process, which is certainly still running.
        assert_eq!(
            wait_for_exit(std::process::id(), Duration::from_millis(10)),
            Some(false)
        );
    }
}
