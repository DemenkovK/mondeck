//! The Windows colour mode.

use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};

const PERSONALIZE_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

/// True when the taskbar and its flyouts use the dark mode. Windows keeps
/// this apart from the mode of application windows.
pub fn system_uses_dark_mode() -> bool {
    let Ok(key) =
        RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(PERSONALIZE_KEY, KEY_READ)
    else {
        return false;
    };
    let light: Result<u32, _> = key
        .get_value("SystemUsesLightTheme")
        .or_else(|_| key.get_value("AppsUseLightTheme"));
    light.is_ok_and(|light| light == 0)
}
