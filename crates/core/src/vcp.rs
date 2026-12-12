//! VCP (Virtual Control Panel) feature codes from the VESA MCCS standard.

/// Luminance, which everybody else calls brightness.
pub const BRIGHTNESS: u8 = 0x10;
pub const CONTRAST: u8 = 0x12;
pub const INPUT_SOURCE: u8 = 0x60;
pub const VOLUME: u8 = 0x62;
pub const MUTE: u8 = 0x8D;
pub const POWER_MODE: u8 = 0xD6;

/// Value of [`MUTE`] when the speakers are muted.
pub const MUTE_ON: u16 = 1;
/// Value of [`MUTE`] when the speakers are audible.
pub const MUTE_OFF: u16 = 2;

/// Reply to a "get VCP feature" request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VcpValue {
    pub current: u16,
    pub maximum: u16,
}

impl VcpValue {
    pub const fn new(current: u16, maximum: u16) -> Self {
        Self { current, maximum }
    }

    /// Low byte of the current value. Non-continuous features such as the
    /// input source report their value here; the high byte is not reliable.
    pub const fn low_byte(self) -> u16 {
        self.current & 0x00FF
    }

    /// Whether the reply stands for `value`. A value that fits into one byte
    /// is compared with the low byte only: monitors put noise in the high one.
    pub const fn reads_as(self, value: u16) -> bool {
        self.current == value || (value <= 0xFF && self.low_byte() == value)
    }
}

struct InputName {
    value: u16,
    id: &'static str,
    label: &'static str,
}

const fn input(value: u16, id: &'static str, label: &'static str) -> InputName {
    InputName { value, id, label }
}

/// Input source values defined by MCCS for VCP code 0x60.
const INPUT_NAMES: &[InputName] = &[
    input(0x01, "vga1", "VGA 1"),
    input(0x02, "vga2", "VGA 2"),
    input(0x03, "dvi1", "DVI 1"),
    input(0x04, "dvi2", "DVI 2"),
    input(0x05, "composite1", "Composite 1"),
    input(0x06, "composite2", "Composite 2"),
    input(0x07, "svideo1", "S-Video 1"),
    input(0x08, "svideo2", "S-Video 2"),
    input(0x09, "tuner1", "Tuner 1"),
    input(0x0A, "tuner2", "Tuner 2"),
    input(0x0B, "tuner3", "Tuner 3"),
    input(0x0C, "component1", "Component 1"),
    input(0x0D, "component2", "Component 2"),
    input(0x0E, "component3", "Component 3"),
    input(0x0F, "dp1", "DP 1"),
    input(0x10, "dp2", "DP 2"),
    input(0x11, "hdmi1", "HDMI 1"),
    input(0x12, "hdmi2", "HDMI 2"),
];

/// Identifier for an input source value, e.g. `hdmi1`. Values outside the
/// standard table get a hexadecimal identifier such as `0x1b`.
pub fn input_id(value: u16) -> String {
    match INPUT_NAMES.iter().find(|name| name.value == value) {
        Some(name) => name.id.to_owned(),
        None => format!("0x{value:02x}"),
    }
}

/// Short label for an input source value, e.g. `HDMI 1`.
pub fn input_label(value: u16) -> String {
    match INPUT_NAMES.iter().find(|name| name.value == value) {
        Some(name) => name.label.to_owned(),
        None => format!("0x{value:02X}"),
    }
}

/// VCP code of a feature referred to by name, e.g. `brightness`.
pub fn named_code(name: &str) -> Option<u8> {
    match name.to_ascii_lowercase().as_str() {
        "brightness" => Some(BRIGHTNESS),
        "contrast" => Some(CONTRAST),
        "input" => Some(INPUT_SOURCE),
        "volume" => Some(VOLUME),
        "mute" => Some(MUTE),
        "power" => Some(POWER_MODE),
        _ => None,
    }
}

/// Parses a VCP code written as hexadecimal (`0x60`) or decimal (`96`).
pub fn parse_code(text: &str) -> Option<u8> {
    parse_number(text).and_then(|number| u8::try_from(number).ok())
}

/// Parses a VCP value written as hexadecimal (`0x11`) or decimal (`17`).
pub fn parse_value(text: &str) -> Option<u16> {
    parse_number(text).and_then(|number| u16::try_from(number).ok())
}

fn parse_number(text: &str) -> Option<u32> {
    let text = text.trim();
    let (digits, radix) = match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => (hex, 16),
        None => (text, 10),
    };
    if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    u32::from_str_radix(digits, radix).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_inputs_have_names() {
        assert_eq!(input_id(0x11), "hdmi1");
        assert_eq!(input_label(0x11), "HDMI 1");
        assert_eq!(input_id(0x0F), "dp1");
        assert_eq!(input_label(0x10), "DP 2");
    }

    #[test]
    fn unknown_inputs_fall_back_to_hex() {
        assert_eq!(input_id(0x1B), "0x1b");
        assert_eq!(input_label(0x1B), "0x1B");
    }

    #[test]
    fn low_byte_drops_the_high_byte() {
        assert_eq!(VcpValue::new(0x0F12, 0).low_byte(), 0x12);
    }

    #[test]
    fn codes_parse_as_hex_or_decimal() {
        assert_eq!(parse_code("0x60"), Some(0x60));
        assert_eq!(parse_code("0X8d"), Some(0x8D));
        assert_eq!(parse_code("96"), Some(96));
        assert_eq!(parse_code(" 16 "), Some(16));
    }

    #[test]
    fn invalid_codes_are_rejected() {
        for text in ["", "0x", "0x100", "256", "-1", "+5", "abc", "0x1g", "1 0"] {
            assert_eq!(parse_code(text), None, "{text:?}");
        }
    }

    #[test]
    fn values_use_sixteen_bits() {
        assert_eq!(parse_value("0xFF01"), Some(0xFF01));
        assert_eq!(parse_value("65535"), Some(65535));
        assert_eq!(parse_value("65536"), None);
    }

    #[test]
    fn feature_names_map_to_codes() {
        assert_eq!(named_code("Brightness"), Some(BRIGHTNESS));
        assert_eq!(named_code("volume"), Some(VOLUME));
        assert_eq!(named_code("sharpness"), None);
    }
}
