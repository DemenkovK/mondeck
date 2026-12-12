//! Text shown by the commands. Kept apart from the hardware access so that
//! it can be tested.

use std::fmt::Write;
use std::time::Duration;

use mondeck_core::caps::Capabilities;
use mondeck_core::config::Config;
use mondeck_core::monitor::MonitorInfo;
use mondeck_core::state::{Level, MonitorState};
use mondeck_core::vcp::VcpValue;

/// Zero-based index of the monitor to use, from the one-based number given
/// on the command line.
pub fn pick_monitor(count: usize, requested: Option<usize>) -> Result<usize, String> {
    match (count, requested) {
        (0, _) => Err("no monitor answers over DDC/CI".to_owned()),
        (_, Some(number)) if (1..=count).contains(&number) => Ok(number - 1),
        (_, Some(number)) => Err(format!(
            "there is no monitor {number}; see `mondeckctl list`"
        )),
        (1, None) => Ok(0),
        (_, None) => Err(format!("{count} monitors found; choose one with --monitor")),
    }
}

fn hardware_id(info: &MonitorInfo) -> &str {
    info.hardware_id.as_deref().unwrap_or("unknown id")
}

fn level(name: &str, level: Option<Level>) -> Option<String> {
    level.map(|level| format!("{name} {}/{}", level.value, level.max))
}

pub fn monitor_summary(number: usize, info: &MonitorInfo, state: &MonitorState) -> String {
    let mut text = String::new();
    let _ = write!(
        text,
        "{number}  {}  [{}]",
        state.layout.name,
        hardware_id(info)
    );
    if info.primary {
        text.push_str("  primary");
    }
    if !state.online {
        text.push_str("  NOT ANSWERING");
    }
    text.push('\n');

    let mut values: Vec<String> = Vec::new();
    values.extend(level("brightness", state.brightness));
    values.extend(level("volume", state.volume));
    values.extend(
        state
            .muted
            .map(|muted| format!("mute {}", if muted { "on" } else { "off" })),
    );
    if !values.is_empty() {
        let _ = writeln!(text, "   {}", values.join("   "));
    }

    if !state.layout.inputs.is_empty() {
        let inputs: Vec<String> = state
            .layout
            .inputs
            .iter()
            .enumerate()
            .map(|(index, input)| {
                let current = if state.input == Some(index) { " *" } else { "" };
                format!("{} ({}){current}", input.id, input.label)
            })
            .collect();
        let _ = writeln!(text, "   inputs: {}", inputs.join(", "));
    }

    for (index, control) in state.layout.controls.iter().enumerate() {
        let selected = state.controls.get(index).copied().flatten();
        let options: Vec<String> = control
            .options
            .iter()
            .enumerate()
            .map(|(option_index, option)| {
                let current = if selected == Some(option_index) {
                    " *"
                } else {
                    ""
                };
                format!("{} ({}){current}", option.id, option.label)
            })
            .collect();
        let _ = writeln!(
            text,
            "   {} [{}]: {}",
            control.label,
            control.id,
            options.join(", ")
        );
    }

    let _ = writeln!(text, "   key: {}", info.key);
    text
}

pub fn unsupported_summary(info: &MonitorInfo) -> String {
    format!(
        "-  {}  [{}]  no DDC/CI",
        info.display_name(),
        hardware_id(info)
    )
}

pub fn capabilities_summary(capabilities: &Capabilities) -> String {
    let mut text = String::new();
    for (name, value) in [
        ("model", &capabilities.model),
        ("type", &capabilities.display_type),
        ("mccs", &capabilities.mccs_version),
    ] {
        if let Some(value) = value {
            let _ = writeln!(text, "{name}: {value}");
        }
    }
    for (code, values) in &capabilities.vcp {
        let _ = write!(text, "0x{code:02X}");
        if !values.is_empty() {
            let values: Vec<String> = values
                .iter()
                .map(|value| format!("0x{value:02X}"))
                .collect();
            let _ = write!(text, "  {}", values.join(" "));
        }
        text.push('\n');
    }
    text
}

pub fn value_line(code: u8, reply: VcpValue) -> String {
    format!(
        "0x{code:02X}  current {} (0x{:04X})  max {}",
        reply.current, reply.current, reply.maximum
    )
}

fn short(reply: Option<VcpValue>) -> String {
    match reply {
        Some(reply) => format!("{} (0x{:04X})", reply.current, reply.current),
        None => "no answer".to_owned(),
    }
}

pub fn change_line(
    elapsed: Duration,
    code: u8,
    before: Option<VcpValue>,
    after: Option<VcpValue>,
) -> String {
    format!(
        "[{:7.1}s]  0x{code:02X}: {} -> {}",
        elapsed.as_secs_f32(),
        short(before),
        short(after)
    )
}

pub fn config_summary(config: &Config) -> String {
    format!(
        "configuration is valid: {} hotkeys, {} monitor profiles",
        config.hotkeys.len(),
        config.monitors.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use mondeck_core::layout::{Choice, Control, MonitorLayout};

    #[test]
    fn monitor_is_picked_by_number_or_by_being_the_only_one() {
        assert_eq!(pick_monitor(1, None), Ok(0));
        assert_eq!(pick_monitor(3, Some(1)), Ok(0));
        assert_eq!(pick_monitor(3, Some(3)), Ok(2));
        assert!(pick_monitor(0, None).is_err());
        assert!(pick_monitor(0, Some(1)).is_err());
        assert!(pick_monitor(2, None).unwrap_err().contains("--monitor"));
        assert!(pick_monitor(2, Some(0)).is_err());
        assert!(pick_monitor(2, Some(3)).is_err());
    }

    fn choice(id: &str, label: &str) -> Choice {
        Choice {
            id: id.to_owned(),
            label: label.to_owned(),
            code: 0x60,
            value: 0,
            source: None,
            resolution: None,
        }
    }

    #[test]
    fn summary_shows_state_inputs_and_controls() {
        let info = MonitorInfo {
            key: "key-1".to_owned(),
            hardware_id: Some("GSM77D4".to_owned()),
            primary: true,
            ..MonitorInfo::default()
        };
        let state = MonitorState {
            key: info.key.clone(),
            layout: MonitorLayout {
                name: "LG".to_owned(),
                brightness: true,
                volume: true,
                mute: true,
                inputs: vec![choice("hdmi1", "HDMI 1"), choice("dp2", "USB-C")],
                controls: vec![Control {
                    id: "usb".to_owned(),
                    label: "USB".to_owned(),
                    options: vec![choice("c", "USB-C"), choice("b", "USB-B")],
                    toggle: None,
                }],
                own_input: None,
            },
            online: true,
            brightness: Some(Level {
                value: 35,
                max: 100,
            }),
            volume: None,
            muted: Some(false),
            input: Some(1),
            controls: vec![Some(0)],
        };
        assert_eq!(
            monitor_summary(1, &info, &state),
            "1  LG  [GSM77D4]  primary\n\
             \x20  brightness 35/100   mute off\n\
             \x20  inputs: hdmi1 (HDMI 1), dp2 (USB-C) *\n\
             \x20  USB [usb]: c (USB-C) *, b (USB-B)\n\
             \x20  key: key-1\n"
        );
    }

    #[test]
    fn summary_marks_a_silent_monitor() {
        let state = MonitorState {
            key: String::new(),
            layout: MonitorLayout {
                name: "LG".to_owned(),
                ..MonitorLayout::default()
            },
            online: false,
            brightness: None,
            volume: None,
            muted: None,
            input: None,
            controls: Vec::new(),
        };
        let text = monitor_summary(2, &MonitorInfo::default(), &state);
        assert!(
            text.starts_with("2  LG  [unknown id]  NOT ANSWERING\n"),
            "{text}"
        );
    }

    #[test]
    fn capabilities_list_codes_with_their_values() {
        let capabilities = Capabilities::parse("(model(X1)mccs_ver(2.1)vcp(10 60(11 0F)))");
        assert_eq!(
            capabilities_summary(&capabilities),
            "model: X1\nmccs: 2.1\n0x10\n0x60  0x11 0x0F\n"
        );
    }

    #[test]
    fn values_and_changes_show_decimal_and_hex() {
        assert_eq!(
            value_line(0x60, VcpValue::new(15, 18)),
            "0x60  current 15 (0x000F)  max 18"
        );
        assert_eq!(
            change_line(
                Duration::from_millis(12_340),
                0xE7,
                Some(VcpValue::new(1, 255)),
                Some(VcpValue::new(0xFF02, 255)),
            ),
            "[   12.3s]  0xE7: 1 (0x0001) -> 65282 (0xFF02)"
        );
        assert!(
            change_line(Duration::ZERO, 0x10, None, Some(VcpValue::new(5, 100)))
                .contains("no answer -> 5")
        );
    }
}
