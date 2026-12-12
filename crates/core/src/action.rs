//! User intents ("raise brightness by 10", "switch to HDMI 1") and their
//! translation into DDC writes.
//!
//! Hotkeys, the command line and the flyout all produce [`Action`]s, and
//! [`apply`] is the only place that turns an action into VCP writes. It also
//! updates the in-memory state right away, so the interface never waits for
//! the monitor.

use std::str::FromStr;

use crate::resolution::Resolution;
use crate::state::{Level, MonitorState};
use crate::vcp;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid action {text:?}: {reason}")]
pub struct ActionParseError {
    text: String,
    reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LevelKind {
    Brightness,
    Volume,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Amount {
    Absolute(u16),
    Relative(i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switch {
    On,
    Off,
    Toggle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// `brightness:40`, `brightness:+10`, `volume:-5`
    Level { kind: LevelKind, amount: Amount },
    /// `mute`, `mute:on`, `mute:off`
    Mute(Switch),
    /// `input:hdmi1`
    Input(String),
    /// `control:usb:pc`
    Control { control: String, option: String },
    /// `flyout`
    ToggleFlyout,
}

/// Which monitors an action applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// Every monitor that has the feature in question.
    All,
    /// The monitor at this position in the state list.
    Index(usize),
}

/// A single VCP write for the engine to carry out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteRequest {
    /// [`crate::monitor::MonitorInfo::key`] of the monitor to write to.
    pub key: String,
    pub code: u8,
    pub value: u16,
    /// DDC source address to send from, when the monitor wants another one
    /// than the standard; see [`crate::ddc::Ddc::set_vcp_from`].
    pub source: Option<u8>,
    /// Leave the monitor alone when the code already reads this value. For
    /// features that flip on any write, where a second write would undo the
    /// first.
    pub unless: Option<u16>,
    /// Give this computer's picture this size afterwards, if Windows offers
    /// it; see [`crate::ddc::Ddc::set_resolution`].
    pub resolution: Option<Resolution>,
}

impl FromStr for Action {
    type Err = ActionParseError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let error = |reason: &str| ActionParseError {
            text: text.to_owned(),
            reason: reason.to_owned(),
        };

        let mut parts = text.split(':').map(str::trim);
        let name = parts.next().unwrap_or_default().to_ascii_lowercase();
        let arguments: Vec<&str> = parts.collect();
        if arguments.iter().any(|argument| argument.is_empty()) {
            return Err(error("an argument is empty"));
        }

        match (name.as_str(), arguments.as_slice()) {
            ("brightness", [amount]) => parse_amount(amount)
                .map(|amount| Action::Level {
                    kind: LevelKind::Brightness,
                    amount,
                })
                .ok_or_else(|| error("expected a number such as 40, +10 or -10")),
            ("volume", [amount]) => parse_amount(amount)
                .map(|amount| Action::Level {
                    kind: LevelKind::Volume,
                    amount,
                })
                .ok_or_else(|| error("expected a number such as 40, +10 or -10")),
            ("mute", []) => Ok(Action::Mute(Switch::Toggle)),
            ("mute", [switch]) => match switch.to_ascii_lowercase().as_str() {
                "on" => Ok(Action::Mute(Switch::On)),
                "off" => Ok(Action::Mute(Switch::Off)),
                "toggle" => Ok(Action::Mute(Switch::Toggle)),
                _ => Err(error("expected on, off or toggle")),
            },
            ("input", [id]) => Ok(Action::Input((*id).to_owned())),
            ("control", [control, option]) => Ok(Action::Control {
                control: (*control).to_owned(),
                option: (*option).to_owned(),
            }),
            ("flyout", []) => Ok(Action::ToggleFlyout),
            ("brightness" | "volume" | "mute" | "input" | "control" | "flyout", _) => {
                Err(error("wrong number of arguments"))
            }
            _ => Err(error(
                "expected brightness, volume, mute, input, control or flyout",
            )),
        }
    }
}

/// `40` and `40%` are absolute; `+10` and `-10` are relative.
fn parse_amount(text: &str) -> Option<Amount> {
    let text = text.strip_suffix('%').unwrap_or(text).trim();
    let (sign, digits) = match text.as_bytes().first()? {
        b'+' => (Some(1), &text[1..]),
        b'-' => (Some(-1), &text[1..]),
        _ => (None, text),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let number: u16 = digits.parse().ok()?;
    Some(match sign {
        Some(sign) => Amount::Relative(sign * i32::from(number)),
        None => Amount::Absolute(number),
    })
}

/// Applies an action to the targeted monitors: updates their state and
/// returns the writes that make the hardware match. Monitors without the
/// feature, or without the named input or option, are left alone.
pub fn apply(monitors: &mut [MonitorState], target: Target, action: &Action) -> Vec<WriteRequest> {
    let mut writes = Vec::new();
    for (index, monitor) in monitors.iter_mut().enumerate() {
        let targeted = match target {
            Target::All => true,
            Target::Index(wanted) => wanted == index,
        };
        if targeted {
            apply_to(monitor, action, &mut writes);
        }
    }
    writes
}

fn apply_to(monitor: &mut MonitorState, action: &Action, writes: &mut Vec<WriteRequest>) {
    let mut write = |code: u8, value: u16, source: Option<u8>| {
        writes.push(WriteRequest {
            key: monitor.key.clone(),
            code,
            value,
            source,
            unless: None,
            resolution: None,
        });
    };

    match action {
        Action::Level { kind, amount } => {
            let (supported, code, slot) = match kind {
                LevelKind::Brightness => (
                    monitor.layout.brightness,
                    vcp::BRIGHTNESS,
                    &mut monitor.brightness,
                ),
                LevelKind::Volume => (monitor.layout.volume, vcp::VOLUME, &mut monitor.volume),
            };
            if !supported {
                return;
            }
            let max = slot.map_or(Level::DEFAULT_MAX, |level| level.max);
            let current = slot.map(|level| level.value);
            let value = match *amount {
                Amount::Absolute(value) => value.min(max),
                Amount::Relative(delta) => {
                    // A relative change needs a known starting point.
                    let Some(current) = current else {
                        return;
                    };
                    let moved = (i32::from(current) + delta).clamp(0, i32::from(max));
                    u16::try_from(moved).unwrap_or(max)
                }
            };
            if current == Some(value) {
                return;
            }
            *slot = Some(Level { value, max });
            write(code, value, None);

            // Turning the volume up while muted is a request to hear something.
            let louder = current.is_none_or(|current| value > current);
            if *kind == LevelKind::Volume
                && louder
                && monitor.layout.mute
                && monitor.muted == Some(true)
            {
                monitor.muted = Some(false);
                write(vcp::MUTE, vcp::MUTE_OFF, None);
            }
        }
        Action::Mute(switch) => {
            if !monitor.layout.mute {
                return;
            }
            let muted = match switch {
                Switch::On => true,
                Switch::Off => false,
                Switch::Toggle => !monitor.muted.unwrap_or(false),
            };
            if monitor.muted == Some(muted) {
                return;
            }
            monitor.muted = Some(muted);
            write(
                vcp::MUTE,
                if muted { vcp::MUTE_ON } else { vcp::MUTE_OFF },
                None,
            );
        }
        Action::Input(id) => {
            let Some(index) = monitor
                .layout
                .inputs
                .iter()
                .position(|input| input.id.eq_ignore_ascii_case(id))
            else {
                return;
            };
            // Written even when the state says this input is already active:
            // monitors are known to misreport their current input.
            let input = &monitor.layout.inputs[index];
            write(input.code, input.value, input.source);
            monitor.input = Some(index);
        }
        Action::Control { control, option } => {
            let Some(control_index) = monitor
                .layout
                .controls
                .iter()
                .position(|c| c.id.eq_ignore_ascii_case(control))
            else {
                return;
            };
            let definition = &monitor.layout.controls[control_index];
            let Some(option_index) = definition
                .options
                .iter()
                .position(|o| o.id.eq_ignore_ascii_case(option))
            else {
                return;
            };
            let choice = &definition.options[option_index];
            let (value, unless) = match definition.toggle {
                // Sent even when the state already shows this option: the
                // state may be out of date, and whoever carries out the
                // write looks at the monitor before flipping it.
                Some(flip) => (flip, Some(choice.value)),
                None => (choice.value, None),
            };
            writes.push(WriteRequest {
                key: monitor.key.clone(),
                code: choice.code,
                value,
                source: choice.source,
                unless,
                resolution: choice.resolution,
            });
            if monitor.controls.len() <= control_index {
                monitor.controls.resize(control_index + 1, None);
            }
            monitor.controls[control_index] = Some(option_index);
        }
        Action::ToggleFlyout => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Choice, Control, MonitorLayout};

    fn parse(text: &str) -> Action {
        text.parse().unwrap_or_else(|error| panic!("{error}"))
    }

    fn choice(id: &str, code: u8, value: u16) -> Choice {
        Choice {
            id: id.to_owned(),
            label: id.to_uppercase(),
            code,
            value,
            source: None,
            resolution: None,
        }
    }

    fn monitor(key: &str) -> MonitorState {
        MonitorState {
            key: key.to_owned(),
            layout: MonitorLayout {
                name: key.to_owned(),
                brightness: true,
                volume: true,
                mute: true,
                inputs: vec![choice("usbc", 0x60, 0x10), choice("hdmi1", 0x60, 0x11)],
                controls: vec![Control {
                    id: "usb".to_owned(),
                    label: "USB".to_owned(),
                    options: vec![choice("laptop", 0xE7, 1), choice("pc", 0xE7, 2)],
                    toggle: None,
                }],
                own_input: None,
            },
            online: true,
            brightness: Some(Level {
                value: 50,
                max: 100,
            }),
            volume: Some(Level {
                value: 20,
                max: 100,
            }),
            muted: Some(false),
            input: Some(0),
            controls: vec![Some(0)],
        }
    }

    fn write(key: &str, code: u8, value: u16) -> WriteRequest {
        WriteRequest {
            key: key.to_owned(),
            code,
            value,
            source: None,
            unless: None,
            resolution: None,
        }
    }

    /// What `apply` returns when there is nothing to do.
    const NONE: [WriteRequest; 0] = [];

    #[test]
    fn actions_are_parsed() {
        let level = |kind, amount| Action::Level { kind, amount };
        assert_eq!(
            parse("brightness:40"),
            level(LevelKind::Brightness, Amount::Absolute(40))
        );
        assert_eq!(
            parse("brightness:40%"),
            level(LevelKind::Brightness, Amount::Absolute(40))
        );
        assert_eq!(
            parse("Brightness:+10"),
            level(LevelKind::Brightness, Amount::Relative(10))
        );
        assert_eq!(
            parse("volume:-5"),
            level(LevelKind::Volume, Amount::Relative(-5))
        );
        assert_eq!(
            parse(" volume : 0 "),
            level(LevelKind::Volume, Amount::Absolute(0))
        );
        assert_eq!(parse("mute"), Action::Mute(Switch::Toggle));
        assert_eq!(parse("mute:ON"), Action::Mute(Switch::On));
        assert_eq!(parse("mute:off"), Action::Mute(Switch::Off));
        assert_eq!(parse("input:hdmi1"), Action::Input("hdmi1".to_owned()));
        assert_eq!(
            parse("control:usb:pc"),
            Action::Control {
                control: "usb".to_owned(),
                option: "pc".to_owned()
            }
        );
        assert_eq!(parse("flyout"), Action::ToggleFlyout);
    }

    #[test]
    fn invalid_actions_are_rejected() {
        for text in [
            "",
            "brightness",
            "brightness:",
            "brightness:ten",
            "brightness:+",
            "brightness:1:2",
            "brightness:+-1",
            "brightness:70000",
            "volume:1.5",
            "mute:maybe",
            "input",
            "input:",
            "control:usb",
            "control:usb:",
            "flyout:now",
            "contrast:10",
        ] {
            assert!(text.parse::<Action>().is_err(), "{text:?}");
        }
    }

    #[test]
    fn absolute_level_is_written_and_remembered() {
        let mut monitors = [monitor("a")];
        let writes = apply(&mut monitors, Target::All, &parse("brightness:30"));
        assert_eq!(writes, [write("a", 0x10, 30)]);
        assert_eq!(
            monitors[0].brightness,
            Some(Level {
                value: 30,
                max: 100
            })
        );
    }

    #[test]
    fn levels_are_clamped_to_the_range() {
        let mut monitors = [monitor("a")];
        assert_eq!(
            apply(&mut monitors, Target::All, &parse("brightness:+80")),
            [write("a", 0x10, 100)]
        );
        assert_eq!(
            apply(&mut monitors, Target::All, &parse("brightness:-500")),
            [write("a", 0x10, 0)]
        );
        assert_eq!(
            apply(&mut monitors, Target::All, &parse("brightness:250")),
            [write("a", 0x10, 100)]
        );
    }

    #[test]
    fn unchanged_level_is_not_written() {
        let mut monitors = [monitor("a")];
        assert_eq!(
            apply(&mut monitors, Target::All, &parse("brightness:50")),
            NONE
        );
        monitors[0].brightness = Some(Level {
            value: 100,
            max: 100,
        });
        assert_eq!(
            apply(&mut monitors, Target::All, &parse("brightness:+10")),
            NONE
        );
    }

    #[test]
    fn unknown_level_accepts_absolute_but_not_relative_changes() {
        let mut monitors = [monitor("a")];
        monitors[0].brightness = None;
        assert_eq!(
            apply(&mut monitors, Target::All, &parse("brightness:+10")),
            NONE
        );
        assert_eq!(
            apply(&mut monitors, Target::All, &parse("brightness:40")),
            [write("a", 0x10, 40)]
        );
        assert_eq!(
            monitors[0].brightness,
            Some(Level {
                value: 40,
                max: 100
            })
        );
    }

    #[test]
    fn monitor_specific_maximum_is_respected() {
        let mut monitors = [monitor("a")];
        monitors[0].volume = Some(Level { value: 10, max: 30 });
        assert_eq!(
            apply(&mut monitors, Target::All, &parse("volume:+50")),
            [write("a", 0x62, 30)]
        );
    }

    #[test]
    fn unsupported_feature_is_skipped() {
        let mut monitors = [monitor("a")];
        monitors[0].layout.volume = false;
        monitors[0].layout.mute = false;
        assert_eq!(apply(&mut monitors, Target::All, &parse("volume:+5")), NONE);
        assert_eq!(apply(&mut monitors, Target::All, &parse("mute")), NONE);
    }

    #[test]
    fn raising_the_volume_unmutes() {
        let mut monitors = [monitor("a")];
        monitors[0].muted = Some(true);
        let writes = apply(&mut monitors, Target::All, &parse("volume:+5"));
        assert_eq!(writes, [write("a", 0x62, 25), write("a", 0x8D, 2)]);
        assert_eq!(monitors[0].muted, Some(false));
    }

    #[test]
    fn lowering_the_volume_stays_muted() {
        let mut monitors = [monitor("a")];
        monitors[0].muted = Some(true);
        assert_eq!(
            apply(&mut monitors, Target::All, &parse("volume:-5")),
            [write("a", 0x62, 15)]
        );
        assert_eq!(monitors[0].muted, Some(true));
    }

    #[test]
    fn mute_switches_and_toggles() {
        let mut monitors = [monitor("a")];
        assert_eq!(
            apply(&mut monitors, Target::All, &parse("mute")),
            [write("a", 0x8D, 1)]
        );
        assert_eq!(apply(&mut monitors, Target::All, &parse("mute:on")), NONE);
        assert_eq!(
            apply(&mut monitors, Target::All, &parse("mute")),
            [write("a", 0x8D, 2)]
        );
        assert_eq!(apply(&mut monitors, Target::All, &parse("mute:off")), NONE);
        monitors[0].muted = None;
        assert_eq!(
            apply(&mut monitors, Target::All, &parse("mute:off")),
            [write("a", 0x8D, 2)]
        );
    }

    #[test]
    fn input_is_selected_by_id() {
        let mut monitors = [monitor("a")];
        assert_eq!(
            apply(&mut monitors, Target::All, &parse("input:HDMI1")),
            [write("a", 0x60, 0x11)]
        );
        assert_eq!(monitors[0].input, Some(1));
    }

    #[test]
    fn input_with_its_own_source_address_keeps_it() {
        let mut monitors = [monitor("a")];
        monitors[0].layout.inputs[1].code = 0xF4;
        monitors[0].layout.inputs[1].value = 0x90;
        monitors[0].layout.inputs[1].source = Some(0x50);
        assert_eq!(
            apply(&mut monitors, Target::All, &parse("input:hdmi1")),
            [WriteRequest {
                key: "a".to_owned(),
                code: 0xF4,
                value: 0x90,
                source: Some(0x50),
                unless: None,
                resolution: None,
            }]
        );
    }

    #[test]
    fn option_with_a_resolution_asks_for_it_along_with_the_write() {
        let mut monitors = [monitor("a")];
        monitors[0].layout.controls[0].options[1].resolution = Some(Resolution::new(2560, 1600));
        assert_eq!(
            apply(&mut monitors, Target::All, &parse("control:usb:pc")),
            [WriteRequest {
                resolution: Some(Resolution::new(2560, 1600)),
                ..write("a", 0xE7, 2)
            }]
        );
        // The other option names none.
        assert_eq!(
            apply(&mut monitors, Target::All, &parse("control:usb:laptop")),
            [write("a", 0xE7, 1)]
        );
    }

    #[test]
    fn option_of_a_flipping_control_asks_for_a_conditional_flip() {
        let mut monitors = [monitor("a")];
        monitors[0].layout.controls[0].toggle = Some(3);
        let flip_unless = |unless: u16| WriteRequest {
            unless: Some(unless),
            ..write("a", 0xE7, 3)
        };

        assert_eq!(
            apply(&mut monitors, Target::All, &parse("control:usb:pc")),
            [flip_unless(2)]
        );
        assert_eq!(monitors[0].controls, [Some(1)]);
        // Asked again although the state says it is there already: only the
        // monitor knows for sure.
        assert_eq!(
            apply(&mut monitors, Target::All, &parse("control:usb:pc")),
            [flip_unless(2)]
        );
        assert_eq!(
            apply(&mut monitors, Target::All, &parse("control:usb:laptop")),
            [flip_unless(1)]
        );
        assert_eq!(monitors[0].controls, [Some(0)]);
    }

    #[test]
    fn current_input_is_written_again() {
        let mut monitors = [monitor("a")];
        assert_eq!(
            apply(&mut monitors, Target::All, &parse("input:usbc")),
            [write("a", 0x60, 0x10)]
        );
    }

    #[test]
    fn unknown_input_is_ignored() {
        let mut monitors = [monitor("a")];
        assert_eq!(apply(&mut monitors, Target::All, &parse("input:vga")), NONE);
        assert_eq!(monitors[0].input, Some(0));
    }

    #[test]
    fn control_option_is_selected() {
        let mut monitors = [monitor("a")];
        monitors[0].controls.clear();
        assert_eq!(
            apply(&mut monitors, Target::All, &parse("control:usb:pc")),
            [write("a", 0xE7, 2)]
        );
        assert_eq!(monitors[0].controls, [Some(1)]);
        assert_eq!(
            apply(&mut monitors, Target::All, &parse("control:usb:tablet")),
            NONE
        );
        assert_eq!(
            apply(&mut monitors, Target::All, &parse("control:hdr:on")),
            NONE
        );
    }

    #[test]
    fn target_limits_the_action_to_one_monitor() {
        let mut monitors = [monitor("a"), monitor("b")];
        assert_eq!(
            apply(&mut monitors, Target::Index(1), &parse("brightness:10")),
            [write("b", 0x10, 10)]
        );
        assert_eq!(
            monitors[0].brightness,
            Some(Level {
                value: 50,
                max: 100
            })
        );
        assert_eq!(
            apply(&mut monitors, Target::Index(7), &parse("brightness:20")),
            NONE
        );
        assert_eq!(
            apply(&mut monitors, Target::All, &parse("brightness:60")),
            [write("a", 0x10, 60), write("b", 0x10, 60)]
        );
    }

    #[test]
    fn flyout_action_writes_nothing() {
        let mut monitors = [monitor("a")];
        assert_eq!(
            apply(&mut monitors, Target::All, &Action::ToggleFlyout),
            NONE
        );
    }
}
