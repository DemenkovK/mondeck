//! The resolution of a display output.

use std::io;
use std::ptr::{null, null_mut};

use mondeck_core::resolution::{Resolution, refresh_rate};
use windows_sys::Win32::Graphics::Gdi::{
    CDS_UPDATEREGISTRY, ChangeDisplaySettingsExW, DEVMODEW, DISP_CHANGE_SUCCESSFUL,
    DM_DISPLAYFREQUENCY, DM_INTERLACED, DM_PELSHEIGHT, DM_PELSWIDTH, ENUM_CURRENT_SETTINGS,
    EnumDisplaySettingsW,
};

use crate::util::wide;

fn empty_mode() -> DEVMODEW {
    DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..DEVMODEW::default()
    }
}

/// The resolution and refresh rate an output runs at, e.g. `\\.\DISPLAY1`.
pub fn current(output: &str) -> Option<(Resolution, u32)> {
    let name = wide(output);
    let mut mode = empty_mode();
    // SAFETY: the name is NUL-terminated and `mode` is a valid out structure
    // with its size set.
    let found = unsafe { EnumDisplaySettingsW(name.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) };
    (found != 0).then(|| {
        (
            Resolution::new(mode.dmPelsWidth, mode.dmPelsHeight),
            mode.dmDisplayFrequency,
        )
    })
}

/// The refresh rates at which Windows offers a resolution on an output; none
/// when it does not offer the resolution at all.
pub fn offered_rates(output: &str, resolution: Resolution) -> Vec<u32> {
    let name = wide(output);
    let mut rates = Vec::new();
    let mut mode = empty_mode();
    let mut index = 0;
    // SAFETY: as in `current`; the modes are numbered from zero and the
    // function fails past the last one.
    while unsafe { EnumDisplaySettingsW(name.as_ptr(), index, &mut mode) } != 0 {
        // SAFETY: for a display, this member of the union is the one in use.
        let interlaced = unsafe { mode.Anonymous2.dmDisplayFlags } & DM_INTERLACED != 0;
        if mode.dmPelsWidth == resolution.width
            && mode.dmPelsHeight == resolution.height
            && !interlaced
            && !rates.contains(&mode.dmDisplayFrequency)
        {
            rates.push(mode.dmDisplayFrequency);
        }
        index += 1;
    }
    rates
}

/// Changes the resolution of an output and keeps it for the next logon. The
/// refresh rate stays, or goes down to one the new resolution has.
///
/// Returns false, and changes nothing, when Windows does not offer the
/// resolution on that output.
pub fn set_resolution(output: &str, resolution: Resolution) -> io::Result<bool> {
    let Some((now, rate_now)) = current(output) else {
        return Err(io::Error::other(format!(
            "{output} has no current display mode"
        )));
    };
    if now == resolution {
        return Ok(true);
    }
    let Some(rate) = refresh_rate(rate_now, &offered_rates(output, resolution)) else {
        return Ok(false);
    };

    let name = wide(output);
    let mut mode = empty_mode();
    mode.dmPelsWidth = resolution.width;
    mode.dmPelsHeight = resolution.height;
    mode.dmDisplayFrequency = rate;
    mode.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY;
    // SAFETY: the name is NUL-terminated, `mode` is initialised with its
    // size and the fields named in `dmFields`; no window and no extra
    // parameter are involved.
    let result = unsafe {
        ChangeDisplaySettingsExW(name.as_ptr(), &mode, null_mut(), CDS_UPDATEREGISTRY, null())
    };
    if result == DISP_CHANGE_SUCCESSFUL {
        Ok(true)
    } else {
        Err(io::Error::other(format!(
            "Windows refused {resolution} at {rate} Hz (code {result})"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Name of an output that is part of the desktop, if the machine the
    /// tests run on has a display at all.
    fn some_output() -> Option<String> {
        (1..=8)
            .map(|number| format!(r"\\.\DISPLAY{number}"))
            .find(|output| current(output).is_some())
    }

    #[test]
    fn current_mode_is_among_the_offered_ones() {
        let Some(output) = some_output() else {
            return;
        };
        let (resolution, rate) = current(&output).expect("checked above");
        assert!(resolution.width > 0 && resolution.height > 0);
        assert!(offered_rates(&output, resolution).contains(&rate));
    }

    #[test]
    fn resolution_that_is_already_set_counts_as_set() {
        let Some(output) = some_output() else {
            return;
        };
        let (resolution, rate) = current(&output).expect("checked above");
        assert!(set_resolution(&output, resolution).expect("nothing to change"));
        assert_eq!(current(&output), Some((resolution, rate)));
    }

    #[test]
    fn resolution_that_is_not_offered_changes_nothing() {
        let Some(output) = some_output() else {
            return;
        };
        let before = current(&output);
        let odd = Resolution::new(1234, 567);
        assert!(offered_rates(&output, odd).is_empty());
        assert!(!set_resolution(&output, odd).expect("not an error"));
        assert_eq!(current(&output), before);
    }

    #[test]
    fn output_that_does_not_exist_has_no_mode() {
        assert_eq!(current(r"\\.\DISPLAY99"), None);
        assert!(offered_rates(r"\\.\DISPLAY99", Resolution::new(1920, 1080)).is_empty());
        assert!(set_resolution(r"\\.\DISPLAY99", Resolution::new(1920, 1080)).is_err());
    }
}
