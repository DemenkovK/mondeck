//! Which controls a monitor gets, decided from its capabilities and from the
//! profile in the configuration file.

use crate::caps::Capabilities;
use crate::config::Profile;
use crate::monitor::MonitorInfo;
use crate::vcp;

/// One selectable value of a VCP feature: an input, or an option of a custom
/// control.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// Name used in actions, e.g. `hdmi1`.
    pub id: String,
    /// Name shown to the user, e.g. `HDMI 1`.
    pub label: String,
    pub code: u8,
    pub value: u16,
}

/// A profile-defined group of choices, e.g. the USB upstream port of a KVM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Control {
    pub id: String,
    pub label: String,
    pub options: Vec<Choice>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MonitorLayout {
    pub name: String,
    pub brightness: bool,
    pub volume: bool,
    pub mute: bool,
    pub inputs: Vec<Choice>,
    pub controls: Vec<Control>,
}

/// Builds the layout of one monitor. Without a profile the inputs come from
/// the values the monitor lists for VCP 0x60; a profile that defines inputs
/// replaces that list, because monitors often list inputs they do not have
/// or need a vendor-specific code to switch.
pub fn resolve(
    info: &MonitorInfo,
    capabilities: &Capabilities,
    profile: Option<&Profile>,
) -> MonitorLayout {
    let name = profile
        .and_then(|profile| profile.name.clone())
        .unwrap_or_else(|| info.display_name().to_owned());

    let inputs = match profile {
        Some(profile) if !profile.inputs.is_empty() => profile
            .inputs
            .iter()
            .map(|input| Choice {
                id: input.id.clone(),
                label: input.name.clone().unwrap_or_else(|| input.id.clone()),
                code: input.code,
                value: input.value,
            })
            .collect(),
        _ => capabilities
            .values(vcp::INPUT_SOURCE)
            .iter()
            .map(|&value| Choice {
                id: vcp::input_id(value),
                label: vcp::input_label(value),
                code: vcp::INPUT_SOURCE,
                value,
            })
            .collect(),
    };

    let controls = profile
        .map(|profile| {
            profile
                .controls
                .iter()
                .map(|control| Control {
                    id: control.id.clone(),
                    label: control.name.clone().unwrap_or_else(|| control.id.clone()),
                    options: control
                        .options
                        .iter()
                        .map(|option| Choice {
                            id: option.id.clone(),
                            label: option.name.clone().unwrap_or_else(|| option.id.clone()),
                            code: control.code,
                            value: option.value,
                        })
                        .collect(),
                })
                .collect()
        })
        .unwrap_or_default();

    MonitorLayout {
        name,
        brightness: capabilities.supports(vcp::BRIGHTNESS),
        volume: capabilities.supports(vcp::VOLUME),
        mute: capabilities.supports(vcp::MUTE),
        inputs,
        controls,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::fixtures::LG_CAPABILITIES;

    fn lg() -> (MonitorInfo, Capabilities) {
        let info = MonitorInfo {
            key: "lg".to_owned(),
            hardware_id: Some("GSM77D4".to_owned()),
            name: Some("LG ULTRAWIDE".to_owned()),
            description: "Generic PnP Monitor".to_owned(),
            ..MonitorInfo::default()
        };
        (info, Capabilities::parse(LG_CAPABILITIES))
    }

    #[test]
    fn layout_without_profile_follows_capabilities() {
        let (info, capabilities) = lg();
        let layout = resolve(&info, &capabilities, None);
        assert_eq!(layout.name, "LG ULTRAWIDE");
        assert!(layout.brightness && layout.volume && layout.mute);
        let inputs: Vec<(&str, &str, u8, u16)> = layout
            .inputs
            .iter()
            .map(|i| (i.id.as_str(), i.label.as_str(), i.code, i.value))
            .collect();
        assert_eq!(
            inputs,
            [
                ("hdmi1", "HDMI 1", 0x60, 0x11),
                ("hdmi2", "HDMI 2", 0x60, 0x12),
                ("dp1", "DP 1", 0x60, 0x0F),
                ("dp2", "DP 2", 0x60, 0x10),
            ]
        );
        assert!(layout.controls.is_empty());
    }

    #[test]
    fn missing_features_are_left_out() {
        let (info, _) = lg();
        let layout = resolve(&info, &Capabilities::parse("vcp(10)"), None);
        assert!(layout.brightness);
        assert!(!layout.volume);
        assert!(!layout.mute);
        assert!(layout.inputs.is_empty());
    }

    #[test]
    fn profile_replaces_name_and_inputs_and_adds_controls() {
        let config = Config::parse(
            r#"
            [[monitor]]
            match = ["GSM77D4"]
            name = "LG 38WR85QC"

            [[monitor.input]]
            id = "laptop"
            name = "USB-C"
            value = 0x10

            [[monitor.input]]
            id = "pc"
            code = 0xF4
            value = 0x90

            [[monitor.control]]
            id = "usb"
            name = "USB"
            code = 0xE7
            options = [{ id = "c", name = "USB-C", value = 1 }, { id = "b", value = 2 }]
            "#,
        )
        .expect("valid configuration");
        let (info, capabilities) = lg();
        let layout = resolve(&info, &capabilities, config.profile_for(&info));

        assert_eq!(layout.name, "LG 38WR85QC");
        assert_eq!(
            layout.inputs,
            [
                Choice {
                    id: "laptop".to_owned(),
                    label: "USB-C".to_owned(),
                    code: 0x60,
                    value: 0x10
                },
                Choice {
                    id: "pc".to_owned(),
                    label: "pc".to_owned(),
                    code: 0xF4,
                    value: 0x90
                },
            ]
        );
        assert_eq!(
            layout.controls,
            [Control {
                id: "usb".to_owned(),
                label: "USB".to_owned(),
                options: vec![
                    Choice {
                        id: "c".to_owned(),
                        label: "USB-C".to_owned(),
                        code: 0xE7,
                        value: 1
                    },
                    Choice {
                        id: "b".to_owned(),
                        label: "b".to_owned(),
                        code: 0xE7,
                        value: 2
                    },
                ],
            }]
        );
        // Sliders still come from the capabilities.
        assert!(layout.brightness && layout.volume && layout.mute);
    }

    #[test]
    fn profile_without_inputs_keeps_the_detected_ones() {
        let config = Config::parse("[[monitor]]\nmatch = [\"*\"]\nname = \"Desk\"\n")
            .expect("valid configuration");
        let (info, capabilities) = lg();
        let layout = resolve(&info, &capabilities, config.profile_for(&info));
        assert_eq!(layout.name, "Desk");
        assert_eq!(layout.inputs.len(), 4);
    }
}
