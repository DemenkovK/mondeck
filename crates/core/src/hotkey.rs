//! Global hotkey descriptions such as `Ctrl+Alt+F1`.

use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid hotkey {text:?}: {reason}")]
pub struct HotkeyParseError {
    text: String,
    reason: String,
}

/// A key combination. The key is a Windows virtual-key code, which is also
/// what the names in configuration files are defined by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Hotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub vk: u16,
}

/// Named keys that are not letters, digits or function keys. The first name
/// for a code is the one used when a hotkey is printed.
const NAMED_KEYS: &[(&str, u16)] = &[
    ("Backspace", 0x08),
    ("Tab", 0x09),
    ("Enter", 0x0D),
    ("Return", 0x0D),
    ("Pause", 0x13),
    ("Esc", 0x1B),
    ("Escape", 0x1B),
    ("Space", 0x20),
    ("PageUp", 0x21),
    ("PgUp", 0x21),
    ("PageDown", 0x22),
    ("PgDn", 0x22),
    ("End", 0x23),
    ("Home", 0x24),
    ("Left", 0x25),
    ("Up", 0x26),
    ("Right", 0x27),
    ("Down", 0x28),
    ("PrintScreen", 0x2C),
    ("Insert", 0x2D),
    ("Ins", 0x2D),
    ("Delete", 0x2E),
    ("Del", 0x2E),
    ("Num0", 0x60),
    ("Num1", 0x61),
    ("Num2", 0x62),
    ("Num3", 0x63),
    ("Num4", 0x64),
    ("Num5", 0x65),
    ("Num6", 0x66),
    ("Num7", 0x67),
    ("Num8", 0x68),
    ("Num9", 0x69),
    ("NumMultiply", 0x6A),
    ("NumPlus", 0x6B),
    ("NumMinus", 0x6D),
    ("NumDecimal", 0x6E),
    ("NumDivide", 0x6F),
    ("ScrollLock", 0x91),
    ("VolumeMute", 0xAD),
    ("VolumeDown", 0xAE),
    ("VolumeUp", 0xAF),
    ("Semicolon", 0xBA),
    ("Plus", 0xBB),
    ("Equals", 0xBB),
    ("Comma", 0xBC),
    ("Minus", 0xBD),
    ("Period", 0xBE),
    ("Slash", 0xBF),
    ("Backquote", 0xC0),
    ("LeftBracket", 0xDB),
    ("Backslash", 0xDC),
    ("RightBracket", 0xDD),
    ("Quote", 0xDE),
];

const VK_F1: u16 = 0x70;
const F_KEYS: u16 = 24;

fn key_code(name: &str) -> Option<u16> {
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        // Letters and digits use their upper-case ASCII code.
        if c.is_ascii_alphanumeric() {
            return u16::try_from(u32::from(c.to_ascii_uppercase())).ok();
        }
    }
    if let Some(number) = name
        .strip_prefix(['f', 'F'])
        .and_then(|n| n.parse::<u16>().ok())
        && (1..=F_KEYS).contains(&number)
    {
        return Some(VK_F1 + number - 1);
    }
    NAMED_KEYS
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|&(_, vk)| vk)
}

fn key_name(vk: u16) -> String {
    if let Ok(byte) = u8::try_from(vk)
        && (byte.is_ascii_uppercase() || byte.is_ascii_digit())
    {
        return char::from(byte).to_string();
    }
    if (VK_F1..VK_F1 + F_KEYS).contains(&vk) {
        return format!("F{}", vk - VK_F1 + 1);
    }
    match NAMED_KEYS.iter().find(|&&(_, code)| code == vk) {
        Some(&(name, _)) => name.to_owned(),
        None => format!("0x{vk:02X}"),
    }
}

impl FromStr for Hotkey {
    type Err = HotkeyParseError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let error = |reason: String| HotkeyParseError {
            text: text.to_owned(),
            reason,
        };

        let mut hotkey = Hotkey {
            ctrl: false,
            alt: false,
            shift: false,
            win: false,
            vk: 0,
        };
        let mut key = None;
        for token in text.split('+') {
            let token = token.trim();
            if token.is_empty() {
                return Err(error(
                    "a key name is missing; write the plus key as Plus".to_owned(),
                ));
            }
            match token.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => hotkey.ctrl = true,
                "alt" => hotkey.alt = true,
                "shift" => hotkey.shift = true,
                "win" | "super" | "meta" => hotkey.win = true,
                _ => {
                    let vk =
                        key_code(token).ok_or_else(|| error(format!("unknown key {token:?}")))?;
                    if key.replace(vk).is_some() {
                        return Err(error("more than one key besides the modifiers".to_owned()));
                    }
                }
            }
        }
        hotkey.vk = key.ok_or_else(|| error("no key besides the modifiers".to_owned()))?;
        Ok(hotkey)
    }
}

impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (enabled, name) in [
            (self.ctrl, "Ctrl"),
            (self.alt, "Alt"),
            (self.shift, "Shift"),
            (self.win, "Win"),
        ] {
            if enabled {
                write!(f, "{name}+")?;
            }
        }
        f.write_str(&key_name(self.vk))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Hotkey {
        text.parse().unwrap_or_else(|error| panic!("{error}"))
    }

    #[test]
    fn modifiers_and_key_are_parsed() {
        assert_eq!(
            parse("Ctrl+Alt+F1"),
            Hotkey {
                ctrl: true,
                alt: true,
                shift: false,
                win: false,
                vk: 0x70
            }
        );
        assert_eq!(
            parse("win+shift+b"),
            Hotkey {
                ctrl: false,
                alt: false,
                shift: true,
                win: true,
                vk: 0x42
            }
        );
    }

    #[test]
    fn order_case_and_spaces_do_not_matter() {
        assert_eq!(parse(" f12 + CONTROL + Alt "), parse("Ctrl+Alt+F12"));
        assert_eq!(parse("Super+1"), parse("Win+1"));
    }

    #[test]
    fn letters_digits_and_function_keys_map_to_virtual_keys() {
        assert_eq!(parse("A").vk, 0x41);
        assert_eq!(parse("z").vk, 0x5A);
        assert_eq!(parse("0").vk, 0x30);
        assert_eq!(parse("9").vk, 0x39);
        assert_eq!(parse("F24").vk, 0x87);
    }

    #[test]
    fn named_keys_are_recognised() {
        assert_eq!(parse("Ctrl+Up").vk, 0x26);
        assert_eq!(parse("Ctrl+pgdn").vk, 0x22);
        assert_eq!(parse("Ctrl+Plus").vk, 0xBB);
        assert_eq!(parse("Ctrl+NumMinus").vk, 0x6D);
        assert_eq!(parse("VolumeUp").vk, 0xAF);
    }

    #[test]
    fn invalid_hotkeys_are_rejected() {
        for text in [
            "",
            "Ctrl",
            "Ctrl+",
            "Ctrl++",
            "Ctrl+A+B",
            "Ctrl+F25",
            "Ctrl+F0",
            "Ctrl+Nope",
            "Ctrl+Й",
        ] {
            assert!(text.parse::<Hotkey>().is_err(), "{text:?}");
        }
    }

    #[test]
    fn display_is_normalised_and_round_trips() {
        for (text, shown) in [
            ("alt+ctrl+f1", "Ctrl+Alt+F1"),
            ("shift+win+a", "Shift+Win+A"),
            ("Ctrl+Escape", "Ctrl+Esc"),
            ("ctrl+num5", "Ctrl+Num5"),
            ("7", "7"),
        ] {
            let hotkey = parse(text);
            assert_eq!(hotkey.to_string(), shown);
            assert_eq!(parse(shown), hotkey);
        }
    }
}
