//! The language Windows speaks to the user.

use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;

/// Primary language identifiers, as in `LANG_*` of the Windows SDK.
pub const ENGLISH: u16 = 0x09;
pub const RUSSIAN: u16 = 0x19;

/// Primary language of the display language of Windows: the one its menus
/// and dialogs are in. This is not the regional format, which only decides
/// how dates and numbers look.
pub fn display_language() -> u16 {
    // SAFETY: the function has no preconditions.
    primary(unsafe { GetUserDefaultUILanguage() })
}

/// The primary language of a language identifier is its low ten bits; the
/// rest tells the regional variant.
const fn primary(language: u16) -> u16 {
    language & 0x03FF
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regional_variants_share_a_primary_language() {
        assert_eq!(primary(0x0409), ENGLISH); // en-US
        assert_eq!(primary(0x0809), ENGLISH); // en-GB
        assert_eq!(primary(0x0419), RUSSIAN); // ru-RU
        assert_eq!(primary(0x0819), RUSSIAN); // ru-MD
    }

    #[test]
    fn windows_has_a_display_language() {
        assert_ne!(display_language(), 0);
    }
}
