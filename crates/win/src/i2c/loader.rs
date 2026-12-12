//! Loading vendor libraries at run time. They exist only on machines with
//! that vendor's graphics driver, so they cannot be linked to.

use std::ffi::CStr;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::HMODULE;
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};

use crate::util::wide;

/// A library from the system directory. It stays loaded for the life of the
/// process: the functions taken from it are kept in statics.
#[derive(Debug)]
pub(super) struct Library(HMODULE);

impl Library {
    /// Loads `name` from System32 and from nowhere else, so that a file of
    /// the same name next to the executable or in the working directory is
    /// never picked up. That matters: this program may run elevated.
    pub fn open(name: &str) -> Option<Self> {
        let name = wide(name);
        // SAFETY: `name` is NUL-terminated and outlives the call; the file
        // handle argument is reserved and must be null.
        let module =
            unsafe { LoadLibraryExW(name.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        if module.is_null() {
            None
        } else {
            Some(Self(module))
        }
    }

    /// Looks up an exported function.
    ///
    /// # Safety
    ///
    /// `F` must be the function pointer type that matches the signature and
    /// calling convention of the export.
    pub unsafe fn function<F: Copy>(&self, name: &CStr) -> Option<F> {
        const {
            assert!(size_of::<F>() == size_of::<unsafe extern "system" fn() -> isize>());
        }
        // SAFETY: the module handle is valid and `name` is NUL-terminated.
        let address = unsafe { GetProcAddress(self.0, name.as_ptr().cast()) }?;
        // SAFETY: both are function pointers of the same size, checked above,
        // and the caller vouches for the signature.
        Some(unsafe { std::mem::transmute_copy(&address) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type GetTickCount = unsafe extern "system" fn() -> u32;

    #[test]
    fn system_library_and_its_functions_are_found() {
        let library = Library::open("kernel32.dll").expect("kernel32 exists");
        // SAFETY: GetTickCount takes nothing and returns a DWORD.
        let function: GetTickCount =
            unsafe { library.function(c"GetTickCount") }.expect("exported");
        // SAFETY: the signature matches.
        let _ = unsafe { function() };
        // SAFETY: only looked up, never called.
        let missing: Option<GetTickCount> = unsafe { library.function(c"NoSuchFunction") };
        assert!(missing.is_none());
    }

    #[test]
    fn missing_library_is_reported() {
        assert!(Library::open("mondeck-no-such-library.dll").is_none());
    }
}
