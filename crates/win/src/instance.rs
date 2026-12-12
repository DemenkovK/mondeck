//! Single-instance guard.

use std::ptr::null;

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, HANDLE,
};
use windows_sys::Win32::System::Threading::CreateMutexW;

use crate::util::{last_error, wide};

/// Holds a named mutex for as long as it lives.
#[derive(Debug)]
pub struct SingleInstance(HANDLE);

impl SingleInstance {
    /// Returns `None` when another process of this logon session already
    /// holds `name`.
    pub fn acquire(name: &str) -> Option<Self> {
        let name = wide(&format!("Local\\{name}"));
        // SAFETY: `name` is NUL-terminated and outlives the call; default
        // security attributes are requested with a null pointer.
        let handle = unsafe { CreateMutexW(null(), 0, name.as_ptr()) };
        let error = last_error();
        if handle.is_null() && error == ERROR_ACCESS_DENIED {
            // The name is held by a process that runs with administrator
            // rights, whose mutex this one is not allowed to open.
            return None;
        }
        if handle.is_null() {
            // Without a mutex there is nothing to guard with; running twice
            // is better than not running at all.
            log::warn!("CreateMutexW failed (error {error})");
            return Some(Self(handle));
        }
        if error == ERROR_ALREADY_EXISTS {
            // SAFETY: the handle was just returned to us and is not used again.
            unsafe { CloseHandle(handle) };
            return None;
        }
        Some(Self(handle))
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the handle is owned by this value and closed only here.
            unsafe { CloseHandle(self.0) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_can_be_held_once() {
        let name = format!("mondeck-test-{}", std::process::id());
        let first = SingleInstance::acquire(&name).expect("name is free");
        assert!(SingleInstance::acquire(&name).is_none());
        drop(first);
        assert!(SingleInstance::acquire(&name).is_some());
    }
}
