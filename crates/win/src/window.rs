//! Help for windows created by the UI toolkit.

use std::io;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, FindWindowW, GWLP_USERDATA,
    GetWindowLongPtrW, MSGFLT_ALLOW, PostMessageW, RegisterClassW, SetForegroundWindow,
    SetWindowLongPtrW, WM_CLOSE, WM_DISPLAYCHANGE, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};

use crate::util::{last_error, wide};

/// What the owner window hears from Windows on behalf of the application.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnerEvent {
    /// Something asked the application to exit: [`request_close`],
    /// `taskkill`, or Windows itself.
    CloseRequested,
    /// A monitor was connected, disconnected or reconfigured.
    DisplayChanged,
}

type OwnerHandler = Box<dyn Fn(OwnerEvent)>;

/// Creates an invisible top-level window of the given class and returns its
/// handle. It serves two purposes.
///
/// A window owned by it gets no taskbar button and stays out of Alt+Tab,
/// which is what a flyout wants.
///
/// It also stands for the application towards the outside. Windows tells
/// every top-level window about display changes, and asking this one to
/// close does not destroy it: both are reported to `handler` as an
/// [`OwnerEvent`].
///
/// The window and the handler live until the calling thread exits. The
/// handler runs on that thread, from its message loop.
pub fn create_owner(class_name: &str, handler: impl Fn(OwnerEvent) + 'static) -> io::Result<isize> {
    let class_name = wide(class_name);
    // SAFETY: a null name asks for the handle of the current executable.
    let instance = unsafe { GetModuleHandleW(null()) };
    let class = WNDCLASSW {
        lpfnWndProc: Some(owner_proc),
        hInstance: instance,
        lpszClassName: class_name.as_ptr(),
        ..WNDCLASSW::default()
    };
    // SAFETY: `class` is fully initialised; Windows copies the class name.
    if unsafe { RegisterClassW(&class) } == 0 && last_error() != ERROR_CLASS_ALREADY_EXISTS {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the class was registered above and its name is NUL-terminated;
    // the window has no parent, menu or creation parameter. It is never shown.
    let window = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class_name.as_ptr(),
            null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null(),
        )
    };
    if window.is_null() {
        return Err(io::Error::last_os_error());
    }

    // Leaked on purpose: the window keeps the pointer for as long as it
    // exists, which is until the thread ends.
    let handler: *mut OwnerHandler = Box::into_raw(Box::new(Box::new(handler)));
    // SAFETY: the window is valid and the pointer is never freed.
    unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, handler as isize) };
    // An elevated process does not receive messages from ordinary ones. The
    // request to close is let through, so that `request_close` works whoever
    // sends it; it can do no more than end the application.
    // SAFETY: the window is valid; the optional result structure is omitted.
    unsafe { ChangeWindowMessageFilterEx(window, WM_CLOSE, MSGFLT_ALLOW, null_mut()) };
    Ok(window as isize)
}

unsafe extern "system" fn owner_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let event = match message {
        WM_CLOSE => Some(OwnerEvent::CloseRequested),
        WM_DISPLAYCHANGE => Some(OwnerEvent::DisplayChanged),
        _ => None,
    };
    if let Some(event) = event {
        // SAFETY: the user data is either zero or the handler pointer stored
        // by `create_owner`, which is never freed.
        let handler =
            unsafe { (GetWindowLongPtrW(window, GWLP_USERDATA) as *const OwnerHandler).as_ref() };
        if let Some(handler) = handler {
            handler(event);
        }
    }
    if message == WM_CLOSE {
        // Not passed on: the default would destroy the window and, with it,
        // the windows it owns.
        return 0;
    }
    // SAFETY: the arguments are passed on unchanged.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

/// Asks the owner window of the given class, in whichever process it lives,
/// to close. Returns false when there is no such window.
pub fn request_close(class_name: &str) -> bool {
    let class_name = wide(class_name);
    // SAFETY: the class name is NUL-terminated; a null title matches any.
    let window = unsafe { FindWindowW(class_name.as_ptr(), null()) };
    if window.is_null() {
        return false;
    }
    // SAFETY: PostMessageW validates the handle itself.
    unsafe { PostMessageW(window, WM_CLOSE, 0, 0) != 0 }
}

/// Makes a window the foreground window, so that it receives keyboard input
/// and is told when the user clicks somewhere else. Windows only allows this
/// right after the user interacted with the process, as with a click on its
/// notification icon; returns false when it refused.
pub fn bring_to_foreground(window: isize) -> bool {
    // SAFETY: SetForegroundWindow validates the handle itself.
    unsafe { SetForegroundWindow(window as HWND) != 0 }
}

/// Cloaks or uncloaks a window. A cloaked window is drawn as usual but not
/// displayed, which hides it while it is still settling on its size.
/// Returns false when the window manager refused.
pub fn set_cloaked(window: isize, cloaked: bool) -> bool {
    let value = i32::from(cloaked);
    // SAFETY: the attribute is a BOOL, passed by pointer with its size;
    // DwmSetWindowAttribute validates the window handle itself.
    let result = unsafe {
        DwmSetWindowAttribute(
            window as HWND,
            DWMWA_CLOAK as u32,
            (&raw const value).cast(),
            size_of::<i32>() as u32,
        )
    };
    result >= 0
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, IsWindow, MSG, PM_REMOVE, PeekMessageW, SendMessageW,
    };

    use super::*;

    /// A class name of this test alone: tests run side by side, and a real
    /// mondeck may be running on the machine.
    fn class(name: &str) -> String {
        format!("mondeck.test.{}.{name}", std::process::id())
    }

    #[test]
    fn closing_the_owner_is_reported_and_keeps_the_window() {
        let events = Rc::new(RefCell::new(Vec::new()));
        let log = events.clone();
        let window = create_owner(&class("close"), move |event| log.borrow_mut().push(event))
            .expect("window");
        // SAFETY: the window belongs to this thread; sending calls its
        // procedure directly.
        unsafe { SendMessageW(window as HWND, WM_CLOSE, 0, 0) };
        assert_eq!(*events.borrow(), [OwnerEvent::CloseRequested]);
        // SAFETY: IsWindow accepts any value.
        assert_ne!(unsafe { IsWindow(window as HWND) }, 0);
    }

    #[test]
    fn display_changes_are_reported() {
        let events = Rc::new(RefCell::new(Vec::new()));
        let log = events.clone();
        let window = create_owner(&class("display"), move |event| log.borrow_mut().push(event))
            .expect("window");
        // SAFETY: as above. The parameters of the message are not looked at.
        unsafe { SendMessageW(window as HWND, WM_DISPLAYCHANGE, 32, 0) };
        assert_eq!(*events.borrow(), [OwnerEvent::DisplayChanged]);
    }

    #[test]
    fn close_request_reaches_the_owner_through_its_class() {
        let closed = Rc::new(Cell::new(false));
        let flag = closed.clone();
        let name = class("request");
        create_owner(&name, move |event| {
            flag.set(event == OwnerEvent::CloseRequested)
        })
        .expect("window");

        assert!(request_close(&name));
        // The request is posted; deliver what is waiting for this thread.
        let mut message = MSG::default();
        // SAFETY: `message` is a valid out structure; a null window asks for
        // the messages of all windows of this thread.
        while unsafe { PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) } != 0 {
            // SAFETY: the message was just filled in by PeekMessageW.
            unsafe { DispatchMessageW(&message) };
        }
        assert!(closed.get());
    }

    #[test]
    fn close_request_without_a_window_reports_it() {
        assert!(!request_close(&class("nobody")));
    }

    #[test]
    fn two_owners_of_one_class_can_exist() {
        let name = class("twice");
        assert_ne!(create_owner(&name, |_| {}).expect("window"), 0);
        assert_ne!(create_owner(&name, |_| {}).expect("window"), 0);
    }

    #[test]
    fn window_can_be_cloaked_and_revealed() {
        let window = create_owner(&class("cloak"), |_| {}).expect("window");
        assert!(set_cloaked(window, true));
        assert!(set_cloaked(window, false));
        assert!(!set_cloaked(0, true));
    }

    #[test]
    fn invalid_window_cannot_be_brought_to_foreground() {
        assert!(!bring_to_foreground(0));
    }
}
