//! Desktop geometry in physical pixels.

use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetSystemMetrics, SM_CXSMICON};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub const fn width(&self) -> i32 {
        self.right - self.left
    }

    pub const fn height(&self) -> i32 {
        self.bottom - self.top
    }
}

/// A monitor as far as window placement is concerned.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Screen {
    /// The monitor's area without the taskbar.
    pub work_area: Rect,
    /// Physical pixels per logical pixel: 1.5 at 150 % scaling.
    pub scale: f32,
}

/// The monitor that contains the point, or the nearest one.
pub fn screen_at(x: i32, y: i32) -> Option<Screen> {
    // SAFETY: MonitorFromPoint takes its argument by value.
    let monitor = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) };
    if monitor.is_null() {
        return None;
    }

    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..MONITORINFO::default()
    };
    // SAFETY: `info` is a valid out structure with its size set.
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return None;
    }

    let (mut dpi_x, mut dpi_y) = (96u32, 96u32);
    // SAFETY: both pointers are valid out pointers. On failure they keep the
    // default of 96, which means no scaling.
    unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };

    Some(Screen {
        work_area: Rect {
            left: info.rcWork.left,
            top: info.rcWork.top,
            right: info.rcWork.right,
            bottom: info.rcWork.bottom,
        },
        scale: dpi_x as f32 / 96.0,
    })
}

pub fn cursor_position() -> Option<(i32, i32)> {
    let mut point = POINT { x: 0, y: 0 };
    // SAFETY: `point` is a valid out pointer.
    if unsafe { GetCursorPos(&mut point) } == 0 {
        return None;
    }
    Some((point.x, point.y))
}

/// Edge length of a notification area icon, in pixels.
pub fn small_icon_size() -> u32 {
    // SAFETY: GetSystemMetrics has no preconditions.
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) };
    u32::try_from(size)
        .ok()
        .filter(|&size| size > 0)
        .unwrap_or(16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn some_screen_is_found_for_any_point() {
        for (x, y) in [(0, 0), (-100_000, -100_000), (100_000, 100_000)] {
            let screen = screen_at(x, y).expect("nearest monitor");
            assert!(screen.work_area.width() > 0);
            assert!(screen.work_area.height() > 0);
            assert!(screen.scale >= 1.0);
        }
    }

    #[test]
    fn small_icons_have_a_sane_size() {
        assert!((16..=128).contains(&small_icon_size()));
    }
}
