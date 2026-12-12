//! Just enough EDID decoding to tell monitors apart and to name them.

const HEADER: [u8; 8] = [0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00];
const BASE_BLOCK_LEN: usize = 128;
const DESCRIPTOR_OFFSETS: [usize; 4] = [54, 72, 90, 108];
const DESCRIPTOR_LEN: usize = 18;
const TAG_SERIAL: u8 = 0xFF;
const TAG_NAME: u8 = 0xFC;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EdidError {
    #[error("EDID is {0} bytes long, expected at least 128")]
    TooShort(usize),
    #[error("EDID header is missing")]
    BadHeader,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edid {
    /// Three-letter PNP manufacturer id, e.g. `GSM`.
    pub manufacturer: String,
    pub product_code: u16,
    pub serial_number: u32,
    pub week: u8,
    pub year: u16,
    /// Monitor name from the display descriptors.
    pub name: Option<String>,
    /// Serial number string from the display descriptors.
    pub serial_text: Option<String>,
}

impl Edid {
    pub fn parse(bytes: &[u8]) -> Result<Self, EdidError> {
        let Some(block) = bytes.get(..BASE_BLOCK_LEN) else {
            return Err(EdidError::TooShort(bytes.len()));
        };
        if block[..8] != HEADER {
            return Err(EdidError::BadHeader);
        }

        let packed = u16::from_be_bytes([block[8], block[9]]);
        let manufacturer: String = [packed >> 10, packed >> 5, packed]
            .iter()
            .map(|&bits| pnp_letter(bits))
            .collect();

        let mut edid = Edid {
            manufacturer,
            product_code: u16::from_le_bytes([block[10], block[11]]),
            serial_number: u32::from_le_bytes([block[12], block[13], block[14], block[15]]),
            week: block[16],
            year: 1990 + u16::from(block[17]),
            name: None,
            serial_text: None,
        };

        for offset in DESCRIPTOR_OFFSETS {
            let descriptor = &block[offset..offset + DESCRIPTOR_LEN];
            // Display descriptors start with three zero bytes; anything else
            // is a detailed timing.
            if descriptor[..3] != [0, 0, 0] {
                continue;
            }
            match descriptor[3] {
                TAG_NAME => edid.name = descriptor_text(&descriptor[5..]),
                TAG_SERIAL => edid.serial_text = descriptor_text(&descriptor[5..]),
                _ => {}
            }
        }
        Ok(edid)
    }

    /// Identifier Windows uses for the monitor, e.g. `GSM77D4`.
    pub fn hardware_id(&self) -> String {
        format!("{}{:04X}", self.manufacturer, self.product_code)
    }
}

fn pnp_letter(bits: u16) -> char {
    match u8::try_from(bits & 0x1F) {
        Ok(index @ 1..=26) => char::from(b'A' + index - 1),
        _ => '?',
    }
}

/// Descriptor text ends at a line feed and is padded with spaces.
fn descriptor_text(bytes: &[u8]) -> Option<String> {
    let end = bytes
        .iter()
        .position(|&b| b == 0x0A || b == 0x00)
        .unwrap_or(bytes.len());
    let text: String = bytes[..end]
        .iter()
        .map(|&b| {
            if b.is_ascii_graphic() || b == b' ' {
                char::from(b)
            } else {
                '?'
            }
        })
        .collect();
    let text = text.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_owned())
    }
}

/// The parts of a monitor device interface path, such as
/// `\\?\DISPLAY#GSM77D4#4&7f2c23c&0&UID4165#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DevicePath {
    /// `GSM77D4` in the example.
    pub hardware_id: String,
    /// `4&7f2c23c&0&UID4165` in the example.
    pub instance: String,
}

impl DevicePath {
    pub fn parse(path: &str) -> Option<Self> {
        let mut parts = path.split('#');
        let prefix = parts.next()?;
        if !prefix.to_ascii_uppercase().ends_with("DISPLAY") {
            return None;
        }
        let hardware_id = parts.next()?;
        let instance = parts.next()?;
        if hardware_id.is_empty() || instance.is_empty() {
            return None;
        }
        Some(Self {
            hardware_id: hardware_id.to_ascii_uppercase(),
            instance: instance.to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{LG_EDID, unhex};

    #[test]
    fn parses_a_real_block() {
        let edid = Edid::parse(&unhex(LG_EDID)).expect("valid EDID");
        assert_eq!(edid.manufacturer, "GSM");
        assert_eq!(edid.product_code, 0x77D4);
        assert_eq!(edid.hardware_id(), "GSM77D4");
        assert_eq!(edid.serial_number, 0x0001_2345);
        assert_eq!((edid.week, edid.year), (1, 2024));
        assert_eq!(edid.name.as_deref(), Some("LG ULTRAWIDE"));
        assert_eq!(edid.serial_text.as_deref(), Some("000TEST00000"));
    }

    #[test]
    fn extension_blocks_are_ignored() {
        let mut bytes = unhex(LG_EDID);
        bytes.extend([0u8; 256]);
        assert_eq!(
            Edid::parse(&bytes).expect("valid EDID").hardware_id(),
            "GSM77D4"
        );
    }

    #[test]
    fn short_input_is_rejected() {
        assert_eq!(Edid::parse(&[]), Err(EdidError::TooShort(0)));
        assert_eq!(Edid::parse(&[0; 127]), Err(EdidError::TooShort(127)));
    }

    #[test]
    fn wrong_header_is_rejected() {
        let mut bytes = unhex(LG_EDID);
        bytes[0] = 0x01;
        assert_eq!(Edid::parse(&bytes), Err(EdidError::BadHeader));
    }

    #[test]
    fn missing_descriptors_leave_names_empty() {
        let mut bytes = unhex(LG_EDID);
        for offset in DESCRIPTOR_OFFSETS {
            bytes[offset] = 0x01;
        }
        let edid = Edid::parse(&bytes).expect("valid EDID");
        assert_eq!(edid.name, None);
        assert_eq!(edid.serial_text, None);
    }

    #[test]
    fn invalid_manufacturer_letters_become_question_marks() {
        let mut bytes = unhex(LG_EDID);
        bytes[8] = 0x00;
        bytes[9] = 0x00;
        assert_eq!(Edid::parse(&bytes).expect("valid EDID").manufacturer, "???");
    }

    #[test]
    fn device_path_is_split() {
        let path =
            r"\\?\DISPLAY#GSM77D4#4&7f2c23c&0&UID4165#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}";
        assert_eq!(
            DevicePath::parse(path),
            Some(DevicePath {
                hardware_id: "GSM77D4".to_owned(),
                instance: "4&7f2c23c&0&UID4165".to_owned(),
            })
        );
        assert_eq!(
            DevicePath::parse(r"\\?\display#gsm77d4#1&2").map(|p| p.hardware_id),
            Some("GSM77D4".to_owned())
        );
    }

    #[test]
    fn other_device_paths_are_rejected() {
        for path in [
            "",
            r"\\?\USB#VID_0BDA#1",
            r"\\?\DISPLAY",
            r"\\?\DISPLAY#GSM77D4",
            r"\\?\DISPLAY##x",
        ] {
            assert_eq!(DevicePath::parse(path), None, "{path:?}");
        }
    }
}
