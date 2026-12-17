//! The configuration file (`config.toml`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use serde::Deserialize;

use crate::action::Action;
use crate::hotkey::Hotkey;
use crate::monitor::MonitorInfo;
use crate::resolution::Resolution;
use crate::vcp;

/// Commented template written when no configuration file exists yet.
pub const DEFAULT_CONFIG: &str = include_str!("default_config.toml");

/// Profiles that ship with the program, for monitors known to need one.
pub fn builtin_profiles() -> &'static [Profile] {
    static PROFILES: OnceLock<Vec<Profile>> = OnceLock::new();
    PROFILES.get_or_init(|| {
        Config::parse(include_str!("builtin_profiles.toml"))
            .expect("the built-in profiles are valid; a test checks them")
            .monitors
    })
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("{0}")]
    Syntax(#[from] toml::de::Error),
    #[error("{0}")]
    Invalid(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub general: General,
    /// Key combination to action, e.g. `"Ctrl+Alt+2" = "input:hdmi1"`.
    pub hotkeys: BTreeMap<String, String>,
    #[serde(rename = "monitor")]
    pub monitors: Vec<Profile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct General {
    /// Change per mouse wheel notch over a slider.
    pub wheel_step: u16,
    pub language: Language,
}

impl Default for General {
    fn default() -> Self {
        Self {
            wheel_step: 2,
            language: Language::Auto,
        }
    }
}

/// Language of the interface.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    /// The display language of Windows where the program has it, otherwise
    /// English.
    #[default]
    Auto,
    En,
    Ru,
}

/// Settings for the monitors whose hardware id is listed in `match`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    /// EDID hardware ids such as `GSM77D4`; `*` matches every monitor.
    #[serde(rename = "match")]
    pub matches: Vec<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default, rename = "input")]
    pub inputs: Vec<InputDef>,
    #[serde(default, rename = "control")]
    pub controls: Vec<ControlDef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputDef {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    /// VCP code that selects the input. Some monitors ignore the standard
    /// 0x60 and want a vendor code instead.
    #[serde(default = "default_input_code")]
    pub code: u8,
    pub value: u16,
    /// DDC source address to send the command from, for monitors that only
    /// take it from another one than the standard 0x51.
    #[serde(default)]
    pub source: Option<u8>,
    /// Hardware id the monitor reports when this computer is connected to
    /// this input, e.g. `GSM77D4`.
    #[serde(default)]
    pub seen_as: Option<String>,
}

fn default_input_code() -> u8 {
    vcp::INPUT_SOURCE
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControlDef {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    pub code: u8,
    /// DDC source address for all options; see [`InputDef::source`].
    #[serde(default)]
    pub source: Option<u8>,
    /// For a feature that the monitor only flips, whatever is written to it:
    /// the value to write for a flip. The `value` of each option is then
    /// what the code reads back while that option is active, and choosing
    /// an option writes only when the monitor reports the other one.
    #[serde(default)]
    pub toggle: Option<u16>,
    pub options: Vec<OptionDef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OptionDef {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    pub value: u16,
    /// The size this computer's picture should have while the option is
    /// active, such as `"2560x1600"`: for options that change how much of
    /// the screen the computer gets. Applied when Windows offers that size.
    #[serde(default)]
    pub resolution: Option<Resolution>,
}

impl Config {
    /// Parses and validates a configuration file.
    pub fn parse(text: &str) -> Result<Self, ConfigError> {
        let config: Config = toml::from_str(text)?;
        config.validate()?;
        Ok(config)
    }

    /// The first profile that matches the monitor: one from this
    /// configuration, or else a built-in one.
    pub fn profile_for(&self, info: &MonitorInfo) -> Option<&Profile> {
        self.monitors
            .iter()
            .chain(builtin_profiles())
            .find(|profile| {
                profile.matches.iter().any(|pattern| {
                    pattern == "*"
                        || info
                            .hardware_id
                            .as_deref()
                            .is_some_and(|id| id.eq_ignore_ascii_case(pattern))
                })
            })
    }

    /// Hotkeys with their actions, ordered by key combination.
    pub fn bindings(&self) -> Result<Vec<(Hotkey, Action)>, ConfigError> {
        let mut bindings: BTreeMap<Hotkey, Action> = BTreeMap::new();
        for (keys, action) in &self.hotkeys {
            let hotkey: Hotkey = keys.parse().map_err(invalid)?;
            let action: Action = action.parse().map_err(invalid)?;
            if bindings.insert(hotkey, action).is_some() {
                return Err(ConfigError::Invalid(format!(
                    "hotkey {hotkey} is assigned twice"
                )));
            }
        }
        Ok(bindings.into_iter().collect())
    }

    fn validate(&self) -> Result<(), ConfigError> {
        self.bindings()?;
        for (index, profile) in self.monitors.iter().enumerate() {
            let place = format!("monitor #{}", index + 1);
            if profile
                .matches
                .iter()
                .all(|pattern| pattern.trim().is_empty())
            {
                return Err(ConfigError::Invalid(format!(
                    "{place}: `match` lists no hardware id"
                )));
            }
            check_ids(
                &place,
                "input",
                profile.inputs.iter().map(|input| input.id.as_str()),
            )?;
            check_ids(
                &place,
                "control",
                profile.controls.iter().map(|control| control.id.as_str()),
            )?;
            for control in &profile.controls {
                let place = format!("{place}, control {:?}", control.id);
                if control.options.is_empty() {
                    return Err(ConfigError::Invalid(format!("{place}: no options")));
                }
                if control.toggle.is_some() {
                    if control.source.is_some() {
                        return Err(ConfigError::Invalid(format!(
                            "{place}: `toggle` cannot be combined with `source`, because the state is read back through the standard address"
                        )));
                    }
                    let two_states = matches!(
                        control.options.as_slice(),
                        [first, second] if first.value != second.value
                    );
                    if !two_states {
                        return Err(ConfigError::Invalid(format!(
                            "{place}: `toggle` needs exactly two options with different values"
                        )));
                    }
                }
                check_ids(
                    &place,
                    "option",
                    control.options.iter().map(|option| option.id.as_str()),
                )?;
            }
        }
        Ok(())
    }
}

fn invalid(error: impl std::fmt::Display) -> ConfigError {
    ConfigError::Invalid(error.to_string())
}

/// Ids end up inside `kind:id` action strings and are matched without regard
/// to case, so they must be unique that way and free of separators.
fn check_ids<'a>(
    place: &str,
    kind: &str,
    ids: impl Iterator<Item = &'a str>,
) -> Result<(), ConfigError> {
    let mut seen = BTreeSet::new();
    for id in ids {
        if id.is_empty() || id.contains(|c: char| c == ':' || c.is_whitespace()) {
            return Err(ConfigError::Invalid(format!(
                "{place}: {kind} id {id:?} must be non-empty, without spaces or colons"
            )));
        }
        if !seen.insert(id.to_ascii_lowercase()) {
            return Err(ConfigError::Invalid(format!(
                "{place}: {kind} id {id:?} is used twice"
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::{Amount, LevelKind};

    fn error(text: &str) -> String {
        Config::parse(text)
            .expect_err("configuration should be rejected")
            .to_string()
    }

    fn info(hardware_id: &str) -> MonitorInfo {
        MonitorInfo {
            hardware_id: Some(hardware_id.to_owned()),
            ..MonitorInfo::default()
        }
    }

    #[test]
    fn empty_file_gives_defaults() {
        let config = Config::parse("").expect("valid configuration");
        assert_eq!(config, Config::default());
        assert_eq!(config.general.wheel_step, 2);
        assert_eq!(config.general.language, Language::Auto);
        assert!(config.hotkeys.is_empty());
        assert!(config.monitors.is_empty());
    }

    #[test]
    fn template_is_a_valid_configuration() {
        let config = Config::parse(DEFAULT_CONFIG).expect("template must parse");
        assert_eq!(
            config,
            Config::default(),
            "the template must only contain comments"
        );
    }

    #[test]
    fn template_examples_are_valid_once_uncommented() {
        // Every example line in the template starts with "# " followed by
        // TOML; prose comments start with "## ".
        let uncommented: String = DEFAULT_CONFIG
            .lines()
            .filter(|line| !line.starts_with("##"))
            .map(|line| line.strip_prefix("# ").unwrap_or(line))
            .collect::<Vec<_>>()
            .join("\n");
        let config = Config::parse(&uncommented).expect("uncommented template must parse");
        assert!(!config.hotkeys.is_empty());
        assert!(!config.monitors.is_empty());
        assert!(!config.monitors[0].inputs.is_empty());
        assert!(!config.monitors[0].controls.is_empty());
    }

    #[test]
    fn full_configuration_is_read() {
        let config = Config::parse(
            r#"
            [general]
            wheel_step = 5

            [hotkeys]
            "Ctrl+Alt+Up" = "brightness:+10"
            "Ctrl+Alt+2" = "input:pc"

            [[monitor]]
            match = ["GSM77D2", "GSM77D4"]
            name = "LG"

            [[monitor.input]]
            id = "pc"
            name = "HDMI 1"
            value = 0x11

            [[monitor.control]]
            id = "usb"
            code = 0xE7
            options = [{ id = "c", value = 1 }, { id = "b", name = "USB-B", value = 0xFF02 }]
            "#,
        )
        .expect("valid configuration");

        assert_eq!(config.general.wheel_step, 5);
        let profile = &config.monitors[0];
        assert_eq!(profile.matches, ["GSM77D2", "GSM77D4"]);
        assert_eq!(profile.inputs[0].code, 0x60);
        assert_eq!(profile.inputs[0].value, 0x11);
        assert_eq!(profile.controls[0].code, 0xE7);
        assert_eq!(profile.controls[0].options[1].value, 0xFF02);

        let bindings = config.bindings().expect("valid hotkeys");
        assert_eq!(bindings.len(), 2);
        assert!(bindings.iter().any(|(hotkey, action)| {
            hotkey.to_string() == "Ctrl+Alt+Up"
                && *action
                    == Action::Level {
                        kind: LevelKind::Brightness,
                        amount: Amount::Relative(10),
                    }
        }));
    }

    #[test]
    fn profile_matches_by_hardware_id() {
        let config = Config::parse(
            "[[monitor]]\nmatch = [\"gsm77d4\"]\nname = \"LG\"\n\n[[monitor]]\nmatch = [\"*\"]\nname = \"Other\"\n",
        )
        .expect("valid configuration");
        assert_eq!(
            config
                .profile_for(&info("GSM77D4"))
                .and_then(|p| p.name.as_deref()),
            Some("LG")
        );
        assert_eq!(
            config
                .profile_for(&info("DEL4321"))
                .and_then(|p| p.name.as_deref()),
            Some("Other")
        );
        assert_eq!(
            config
                .profile_for(&MonitorInfo::default())
                .and_then(|p| p.name.as_deref()),
            Some("Other")
        );
    }

    #[test]
    fn monitor_without_profile_gets_none() {
        let config =
            Config::parse("[[monitor]]\nmatch = [\"GSM77D4\"]\n").expect("valid configuration");
        assert!(config.profile_for(&info("DEL4321")).is_none());
        assert!(config.profile_for(&MonitorInfo::default()).is_none());
    }

    #[test]
    fn syntax_errors_are_reported() {
        assert!(matches!(
            Config::parse("[general"),
            Err(ConfigError::Syntax(_))
        ));
    }

    #[test]
    fn unknown_keys_are_rejected() {
        assert!(error("[general]\nwheel_stpe = 3\n").contains("wheel_stpe"));
        assert!(error("[[monitor]]\nmatch = [\"*\"]\nnmae = \"x\"\n").contains("nmae"));
    }

    #[test]
    fn out_of_range_numbers_are_rejected() {
        let text = "[[monitor]]\nmatch = [\"*\"]\n[[monitor.input]]\nid = \"a\"\ncode = 0x160\nvalue = 1\n";
        assert!(matches!(Config::parse(text), Err(ConfigError::Syntax(_))));
    }

    #[test]
    fn bad_hotkeys_and_actions_are_rejected() {
        assert!(error("[hotkeys]\n\"Ctrl+Nope\" = \"mute\"\n").contains("Ctrl+Nope"));
        assert!(error("[hotkeys]\n\"Ctrl+M\" = \"mute:maybe\"\n").contains("mute:maybe"));
    }

    #[test]
    fn the_same_hotkey_written_twice_is_rejected() {
        let text = "[hotkeys]\n\"Ctrl+Alt+M\" = \"mute\"\n\"alt+ctrl+m\" = \"mute:on\"\n";
        assert!(error(text).contains("assigned twice"));
    }

    #[test]
    fn profile_needs_a_match() {
        assert!(error("[[monitor]]\nmatch = []\n").contains("match"));
        assert!(error("[[monitor]]\nmatch = [\" \"]\n").contains("match"));
    }

    #[test]
    fn ids_must_be_unique_and_plain() {
        let input = |id: &str| {
            format!(
                "[[monitor]]\nmatch = [\"*\"]\n[[monitor.input]]\nid = \"a\"\nvalue = 1\n[[monitor.input]]\nid = \"{id}\"\nvalue = 2\n"
            )
        };
        assert!(error(&input("A")).contains("used twice"));
        assert!(error(&input("b c")).contains("without spaces"));
        assert!(error(&input("b:c")).contains("without spaces"));
        assert!(error(&input("")).contains("non-empty"));
        assert!(Config::parse(&input("b")).is_ok());
    }

    #[test]
    fn control_needs_options_with_unique_ids() {
        let control = |options: &str| {
            format!(
                "[[monitor]]\nmatch = [\"*\"]\n[[monitor.control]]\nid = \"usb\"\ncode = 0xE7\noptions = [{options}]\n"
            )
        };
        assert!(error(&control("")).contains("no options"));
        assert!(
            error(&control(
                "{ id = \"a\", value = 1 }, { id = \"a\", value = 2 }"
            ))
            .contains("used twice")
        );
        assert!(Config::parse(&control("{ id = \"a\", value = 1 }")).is_ok());
    }

    #[test]
    fn language_is_one_of_the_known_ones() {
        let language = |text: &str| Config::parse(text).map(|config| config.general.language);
        assert_eq!(
            language("[general]\nlanguage = \"ru\"\n").expect("valid"),
            Language::Ru
        );
        assert_eq!(
            language("[general]\nlanguage = \"en\"\n").expect("valid"),
            Language::En
        );
        assert_eq!(
            language("[general]\nlanguage = \"auto\"\n").expect("valid"),
            Language::Auto
        );
        assert!(error("[general]\nlanguage = \"de\"\n").contains("de"));
    }

    #[test]
    fn toggle_control_needs_two_states_it_can_read_back() {
        let control = |extra: &str, options: &str| {
            format!(
                "[[monitor]]\nmatch = [\"*\"]\n[[monitor.control]]\nid = \"usb\"\ncode = 0x55\ntoggle = 3\n{extra}options = [{options}]\n"
            )
        };
        let two = "{ id = \"c\", value = 1 }, { id = \"b\", value = 0 }";
        let config = Config::parse(&control("", two)).expect("valid configuration");
        assert_eq!(config.monitors[0].controls[0].toggle, Some(3));

        assert!(error(&control("", "{ id = \"c\", value = 1 }")).contains("exactly two"));
        assert!(
            error(&control(
                "",
                "{ id = \"c\", value = 1 }, { id = \"b\", value = 1 }"
            ))
            .contains("different values")
        );
        assert!(error(&control("source = 0x50\n", two)).contains("`source`"));
    }

    #[test]
    fn option_can_name_the_resolution_that_goes_with_it() {
        let control = |resolution: &str| {
            format!(
                "[[monitor]]\nmatch = [\"*\"]\n[[monitor.control]]\nid = \"pbp\"\ncode = 0xD7\noptions = [{{ id = \"wide\", value = 3{resolution} }}]\n"
            )
        };
        let option = |text: &str| {
            Config::parse(text).expect("valid configuration").monitors[0].controls[0].options[0]
                .clone()
        };
        assert_eq!(option(&control("")).resolution, None);
        assert_eq!(
            option(&control(", resolution = \"2560x1600\"")).resolution,
            Some(Resolution::new(2560, 1600))
        );
        assert!(error(&control(", resolution = \"wide\"")).contains("2560x1600"));
    }

    #[test]
    fn source_address_and_own_hardware_id_are_read() {
        let config = Config::parse(
            r#"
            [[monitor]]
            match = ["*"]

            [[monitor.input]]
            id = "usbc"
            code = 0xF4
            source = 0x50
            value = 0xD1
            seen_as = "GSM77D4"

            [[monitor.input]]
            id = "plain"
            value = 0x11

            [[monitor.control]]
            id = "usb"
            code = 0xE7
            source = 0x50
            options = [{ id = "a", value = 1 }]
            "#,
        )
        .expect("valid configuration");
        let profile = &config.monitors[0];
        assert_eq!(profile.inputs[0].source, Some(0x50));
        assert_eq!(profile.inputs[0].seen_as.as_deref(), Some("GSM77D4"));
        assert_eq!(profile.inputs[1].source, None);
        assert_eq!(profile.inputs[1].seen_as, None);
        assert_eq!(profile.controls[0].source, Some(0x50));
        assert_eq!(profile.controls[0].toggle, None);
    }

    #[test]
    fn builtin_profiles_are_valid_and_cover_the_lg() {
        let profiles = builtin_profiles();
        assert!(!profiles.is_empty());
        let config = Config::default();
        for id in ["GSM77D2", "GSM77D3", "GSM77D4"] {
            let profile = config.profile_for(&info(id)).expect("built-in profile");
            assert_eq!(profile.name.as_deref(), Some("LG 38WR85QC"));
            assert_eq!(profile.inputs.len(), 4);
            assert!(
                profile
                    .inputs
                    .iter()
                    .all(|input| input.code == 0xF4 && input.source == Some(0x50))
            );
            // The USB upstream switch flips and is read back from VCP 0x55.
            let usb = &profile.controls[0];
            assert_eq!(
                (usb.id.as_str(), usb.code, usb.toggle),
                ("usb", 0x55, Some(3))
            );
            let options: Vec<(&str, u16)> = usb
                .options
                .iter()
                .map(|option| (option.id.as_str(), option.value))
                .collect();
            assert_eq!(options, [("usbb", 0), ("usbc", 1)]);

            // Picture by picture is an ordinary control: each option has the
            // value to write, which is also what the code then reads.
            let pbp = &profile.controls[1];
            assert_eq!((pbp.id.as_str(), pbp.code, pbp.toggle), ("pbp", 0xD7, None));
            let options: Vec<(&str, u16)> = pbp
                .options
                .iter()
                .map(|option| (option.id.as_str(), option.value))
                .collect();
            assert_eq!(options, [("off", 1), ("half", 5), ("wide", 3)]);
            // Each part of the screen has a size of its own.
            let sizes: Vec<String> = pbp
                .options
                .iter()
                .map(|option| {
                    option
                        .resolution
                        .map(|size| size.to_string())
                        .unwrap_or_default()
                })
                .collect();
            assert_eq!(sizes, ["3840x1600", "1920x1600", "3840x1600"]);
        }
    }

    #[test]
    fn own_profile_wins_over_a_builtin_one() {
        let config = Config::parse("[[monitor]]\nmatch = [\"GSM77D4\"]\nname = \"Mine\"\n")
            .expect("valid configuration");
        assert_eq!(
            config
                .profile_for(&info("GSM77D4"))
                .and_then(|p| p.name.as_deref()),
            Some("Mine")
        );
        // The other inputs of the same monitor still get the built-in one.
        assert_eq!(
            config
                .profile_for(&info("GSM77D2"))
                .and_then(|p| p.name.as_deref()),
            Some("LG 38WR85QC")
        );
    }
}
