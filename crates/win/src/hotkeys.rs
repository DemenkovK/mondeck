//! System-wide hotkeys.

use std::io;
use std::ptr::{null, null_mut};

use mondeck_core::hotkey::Hotkey;
use windows_sys::Win32::Foundation::{ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey, UnregisterHotKey,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetWindowLongPtrW, HWND_MESSAGE,
    RegisterClassW, SetWindowLongPtrW, WM_HOTKEY, WNDCLASSW,
};
use windows_sys::w;

use crate::util::last_error;

type Handler = Box<dyn Fn(u32)>;

/// Registers hotkeys and reports presses to a handler.
///
/// The hotkeys belong to a hidden message-only window, so the manager must be
/// created on a thread that runs a message loop. The handler is called on
/// that thread, from inside the loop.
pub struct HotkeyManager {
    window: HWND,
    handler: *mut Handler,
    registered: Vec<i32>,
}

impl HotkeyManager {
    /// `handler` receives the id that the pressed hotkey was registered with.
    pub fn new(handler: impl Fn(u32) + 'static) -> io::Result<Self> {
        let class_name = w!("mondeck.hotkeys");
        // SAFETY: a null name asks for the handle of the current executable.
        let instance = unsafe { GetModuleHandleW(null()) };
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: class_name,
            ..WNDCLASSW::default()
        };
        // SAFETY: `class` is fully initialised and its strings are static.
        if unsafe { RegisterClassW(&class) } == 0 && last_error() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(io::Error::last_os_error());
        }

        // SAFETY: the class was registered above; a message-only window has
        // no parent, menu or creation parameter to keep alive.
        let window = unsafe {
            CreateWindowExW(
                0,
                class_name,
                null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                instance,
                null(),
            )
        };
        if window.is_null() {
            return Err(io::Error::last_os_error());
        }

        let handler: *mut Handler = Box::into_raw(Box::new(Box::new(handler)));
        // SAFETY: the window is valid. The pointer stays valid until `drop`
        // clears it from the window before freeing it.
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, handler as isize) };
        Ok(Self {
            window,
            handler,
            registered: Vec::new(),
        })
    }

    /// Registers a hotkey under `id`. With `repeat`, holding the keys down
    /// reports the hotkey again and again, like a held key in a text field.
    pub fn register(&mut self, id: u32, hotkey: Hotkey, repeat: bool) -> io::Result<()> {
        let id = i32::try_from(id)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "hotkey id is too large"))?;
        let mut modifiers = if repeat { 0 } else { MOD_NOREPEAT };
        for (enabled, flag) in [
            (hotkey.ctrl, MOD_CONTROL),
            (hotkey.alt, MOD_ALT),
            (hotkey.shift, MOD_SHIFT),
            (hotkey.win, MOD_WIN),
        ] {
            if enabled {
                modifiers |= flag;
            }
        }
        // SAFETY: the window is valid for as long as `self` exists.
        if unsafe { RegisterHotKey(self.window, id, modifiers, u32::from(hotkey.vk)) } == 0 {
            return Err(io::Error::last_os_error());
        }
        self.registered.push(id);
        Ok(())
    }

    pub fn unregister_all(&mut self) {
        for id in self.registered.drain(..) {
            // SAFETY: the window is valid and `id` was registered on it.
            unsafe { UnregisterHotKey(self.window, id) };
        }
    }
}

impl Drop for HotkeyManager {
    fn drop(&mut self) {
        self.unregister_all();
        // SAFETY: the window is valid. Clearing the user data first means
        // `window_proc` can no longer reach the handler, which is then freed
        // exactly once: the pointer came from Box::into_raw in `new`.
        unsafe {
            SetWindowLongPtrW(self.window, GWLP_USERDATA, 0);
            DestroyWindow(self.window);
            drop(Box::from_raw(self.handler));
        }
    }
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_HOTKEY {
        // SAFETY: the user data is either zero or the handler pointer stored
        // by `HotkeyManager::new`, which stays valid until `drop` clears it.
        let handler =
            unsafe { (GetWindowLongPtrW(window, GWLP_USERDATA) as *const Handler).as_ref() };
        if let (Some(handler), Ok(id)) = (handler, u32::try_from(wparam)) {
            handler(id);
        }
        return 0;
    }
    // SAFETY: the arguments are passed on unchanged.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_can_be_registered_once() {
        let hotkey: Hotkey = "Ctrl+Alt+Shift+Win+F24".parse().expect("valid hotkey");
        let mut manager = HotkeyManager::new(|_| {}).expect("message-only window");
        manager.register(1, hotkey, false).expect("free hotkey");
        assert!(
            manager.register(2, hotkey, false).is_err(),
            "the combination is taken"
        );

        manager.unregister_all();
        manager
            .register(3, hotkey, true)
            .expect("free again after unregistering");
    }

    #[test]
    fn dropping_the_manager_releases_its_hotkeys() {
        let hotkey: Hotkey = "Ctrl+Alt+Shift+Win+F23".parse().expect("valid hotkey");
        let mut first = HotkeyManager::new(|_| {}).expect("message-only window");
        first.register(1, hotkey, false).expect("free hotkey");
        drop(first);

        let mut second = HotkeyManager::new(|_| {}).expect("message-only window");
        second
            .register(1, hotkey, false)
            .expect("released by the first manager");
    }
}
