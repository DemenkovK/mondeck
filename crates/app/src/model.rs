//! Translation of monitor states into what the Slint interface displays.

use mondeck_core::state::{Level, MonitorState};
use slint::{Model, ModelRc, SharedString, VecModel};

use crate::i18n::{Texts, fill};
use crate::ui::{ControlData, MonitorData};

/// Longest tooltip the notification area shows.
const HINT_LIMIT: usize = 120;

/// Index for Slint, where -1 stands for "none".
fn index(selected: Option<usize>) -> i32 {
    selected
        .and_then(|index| i32::try_from(index).ok())
        .unwrap_or(-1)
}

fn level(level: Option<Level>) -> (i32, i32) {
    level.map_or((0, i32::from(Level::DEFAULT_MAX)), |level| {
        (i32::from(level.value), i32::from(level.max))
    })
}

fn labels<'a>(labels: impl Iterator<Item = &'a str>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        labels.map(SharedString::from).collect::<Vec<_>>(),
    ))
}

/// Builds the row for a monitor from scratch, including its lists of inputs
/// and controls.
pub fn monitor_data(state: &MonitorState) -> MonitorData {
    let controls: Vec<ControlData> = state
        .layout
        .controls
        .iter()
        .enumerate()
        .map(|(position, control)| ControlData {
            label: control.label.as_str().into(),
            options: labels(control.options.iter().map(|option| option.label.as_str())),
            current: index(state.controls.get(position).copied().flatten()),
        })
        .collect();

    let mut data = MonitorData {
        name: state.layout.name.as_str().into(),
        has_brightness: state.layout.brightness,
        has_volume: state.layout.volume,
        has_mute: state.layout.mute,
        inputs: labels(state.layout.inputs.iter().map(|input| input.label.as_str())),
        controls: ModelRc::new(VecModel::from(controls)),
        ..MonitorData::default()
    };
    update_values(&mut data, state);
    data
}

/// Updates the values of an existing row and leaves its lists alone, so that
/// the interface keeps the buttons it has already built. For a state with the
/// same layout as the one the row was built from.
pub fn update_values(data: &mut MonitorData, state: &MonitorState) {
    data.online = state.online;
    (data.brightness, data.brightness_max) = level(state.brightness);
    (data.volume, data.volume_max) = level(state.volume);
    data.muted = state.muted.unwrap_or(false);
    data.current_input = index(state.input);

    for position in 0..data.controls.row_count() {
        let current = index(state.controls.get(position).copied().flatten());
        if let Some(mut control) = data.controls.row_data(position)
            && control.current != current
        {
            control.current = current;
            data.controls.set_row_data(position, control);
        }
    }
}

/// Tooltip of the notification icon: the levels of every monitor.
pub fn hint(states: &[MonitorState], texts: &Texts) -> String {
    let mut text = String::from("mondeck");
    for state in states {
        let mut values = Vec::new();
        if let Some(brightness) = state.brightness {
            values.push(fill(texts.hint_brightness, brightness.value));
        }
        if let Some(volume) = state.volume {
            let muted = if state.muted == Some(true) {
                texts.hint_muted
            } else {
                ""
            };
            values.push(fill(texts.hint_volume, volume.value) + muted);
        }
        text.push_str(&format!("\n{}", state.layout.name));
        if !values.is_empty() {
            text.push_str(&format!(": {}", values.join(", ")));
        }
    }
    if text.chars().count() > HINT_LIMIT {
        text = text.chars().take(HINT_LIMIT - 1).chain(['…']).collect();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Language;
    use mondeck_core::layout::{Choice, Control, MonitorLayout};

    fn choice(label: &str) -> Choice {
        Choice {
            id: label.to_lowercase(),
            label: label.to_owned(),
            code: 0x60,
            value: 0,
            source: None,
            resolution: None,
        }
    }

    fn state() -> MonitorState {
        MonitorState {
            key: "key".to_owned(),
            layout: MonitorLayout {
                name: "LG".to_owned(),
                brightness: true,
                volume: true,
                mute: true,
                inputs: vec![choice("USB-C"), choice("HDMI 1")],
                controls: vec![Control {
                    id: "usb".to_owned(),
                    label: "USB".to_owned(),
                    options: vec![choice("Laptop"), choice("PC")],
                    toggle: None,
                }],
                own_input: None,
            },
            online: true,
            brightness: Some(Level {
                value: 35,
                max: 100,
            }),
            volume: Some(Level { value: 25, max: 50 }),
            muted: Some(false),
            input: Some(1),
            controls: vec![Some(0)],
        }
    }

    fn strings(model: &ModelRc<SharedString>) -> Vec<String> {
        model.iter().map(|label| label.to_string()).collect()
    }

    #[test]
    fn row_shows_the_state() {
        let data = monitor_data(&state());
        assert_eq!(data.name, "LG");
        assert!(data.online && data.has_brightness && data.has_volume && data.has_mute);
        assert_eq!((data.brightness, data.brightness_max), (35, 100));
        assert_eq!((data.volume, data.volume_max), (25, 50));
        assert!(!data.muted);
        assert_eq!(strings(&data.inputs), ["USB-C", "HDMI 1"]);
        assert_eq!(data.current_input, 1);

        let control = data.controls.row_data(0).expect("one control");
        assert_eq!(control.label, "USB");
        assert_eq!(strings(&control.options), ["Laptop", "PC"]);
        assert_eq!(control.current, 0);
    }

    #[test]
    fn unknown_values_get_neutral_defaults() {
        let mut state = state();
        state.brightness = None;
        state.muted = None;
        state.input = None;
        state.controls.clear();
        let data = monitor_data(&state);
        assert_eq!((data.brightness, data.brightness_max), (0, 100));
        assert!(!data.muted);
        assert_eq!(data.current_input, -1);
        assert_eq!(data.controls.row_data(0).expect("one control").current, -1);
    }

    #[test]
    fn update_changes_values_and_keeps_the_lists() {
        let mut state = state();
        let mut data = monitor_data(&state);
        let inputs_before = data.inputs.clone();
        let controls_before = data.controls.clone();

        state.brightness = Some(Level {
            value: 80,
            max: 100,
        });
        state.muted = Some(true);
        state.input = Some(0);
        state.controls = vec![Some(1)];
        state.online = false;
        update_values(&mut data, &state);

        assert_eq!(data.brightness, 80);
        assert!(data.muted && !data.online);
        assert_eq!(data.current_input, 0);
        assert_eq!(data.controls.row_data(0).expect("one control").current, 1);
        // The same list objects: Slint will not rebuild the buttons.
        assert!(data.inputs == inputs_before);
        assert!(data.controls == controls_before);
    }

    #[test]
    fn hint_lists_the_levels() {
        let mut second = state();
        second.layout.name = "Dell".to_owned();
        second.volume = None;
        second.brightness = Some(Level {
            value: 70,
            max: 100,
        });
        let mut first = state();
        first.muted = Some(true);
        let states = [first, second];
        assert_eq!(
            hint(&states, Language::English.texts()),
            "mondeck\nLG: brightness 35, volume 25 (muted)\nDell: brightness 70"
        );
        assert_eq!(
            hint(&states, Language::Russian.texts()),
            "mondeck\nLG: яркость 35, громкость 25 (без звука)\nDell: яркость 70"
        );
        assert_eq!(hint(&[], Language::English.texts()), "mondeck");
    }

    #[test]
    fn hint_is_cut_to_what_the_shell_shows() {
        let states: Vec<MonitorState> = (0..10).map(|_| state()).collect();
        let text = hint(&states, Language::English.texts());
        assert_eq!(text.chars().count(), HINT_LIMIT);
        assert!(text.ends_with('…'));
    }
}
