//! The texts of the interface, in the languages it speaks.
//!
//! Messages that come from further down, such as the reason a write failed
//! or what is wrong with the configuration file, stay in English: they are
//! for looking things up, not for reading.

use std::fmt::Display;

use mondeck_core::config;
use mondeck_win::locale;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    English,
    Russian,
}

impl Language {
    /// The language to use for a setting from the configuration file, given
    /// the primary display language of Windows.
    pub fn choose(setting: config::Language, display_language: u16) -> Self {
        match setting {
            config::Language::En => Self::English,
            config::Language::Ru => Self::Russian,
            config::Language::Auto if display_language == locale::RUSSIAN => Self::Russian,
            config::Language::Auto => Self::English,
        }
    }

    pub fn texts(self) -> &'static Texts {
        match self {
            Self::English => &ENGLISH,
            Self::Russian => &RUSSIAN,
        }
    }
}

/// Every text the interface shows. Texts named `*_with` or documented as
/// taking a value have one `{}` for it; see [`fill`].
#[derive(Debug)]
pub struct Texts {
    /// Shown in the flyout until the monitors are known.
    pub searching: &'static str,
    pub no_monitors: &'static str,
    /// Next to the name of a monitor that did not answer.
    pub not_responding: &'static str,

    pub menu_autostart: &'static str,
    pub menu_elevated: &'static str,
    pub menu_open_config: &'static str,
    pub menu_reload_config: &'static str,
    pub menu_quit: &'static str,

    /// Tooltip of the icon; takes the level.
    pub hint_brightness: &'static str,
    /// Tooltip of the icon; takes the level.
    pub hint_volume: &'static str,
    /// Appended to the volume in the tooltip.
    pub hint_muted: &'static str,

    /// Takes the reason.
    pub config_not_loaded: &'static str,
    pub config_applied: &'static str,
    /// Takes the list of hotkeys.
    pub config_applied_hotkeys_taken: &'static str,
    /// Takes the reason.
    pub config_not_applied: &'static str,

    pub needs_elevation: &'static str,
    /// The same for a copy that was not installed, which cannot be given the
    /// rights.
    pub needs_elevation_not_installed: &'static str,
    /// Takes the reason.
    pub adapter_cannot_send: &'static str,
    /// Takes the reason.
    pub monitor_refused: &'static str,

    /// Takes the reason.
    pub elevation_not_changed: &'static str,
    pub elevation_other_account: &'static str,
}

/// The fields by kind, for the tests that hold every language to the same
/// rules.
#[cfg(test)]
impl Texts {
    /// The texts that take a value.
    fn with_value(&self) -> [&'static str; 8] {
        [
            self.hint_brightness,
            self.hint_volume,
            self.config_not_loaded,
            self.config_applied_hotkeys_taken,
            self.config_not_applied,
            self.adapter_cannot_send,
            self.monitor_refused,
            self.elevation_not_changed,
        ]
    }

    /// The texts that are shown as they are.
    fn plain(&self) -> [&'static str; 13] {
        [
            self.searching,
            self.no_monitors,
            self.not_responding,
            self.menu_autostart,
            self.menu_elevated,
            self.menu_open_config,
            self.menu_reload_config,
            self.menu_quit,
            self.hint_muted,
            self.config_applied,
            self.needs_elevation,
            self.needs_elevation_not_installed,
            self.elevation_other_account,
        ]
    }
}

/// Puts `value` where `text` has its `{}`.
pub fn fill(text: &str, value: impl Display) -> String {
    text.replacen("{}", &value.to_string(), 1)
}

static ENGLISH: Texts = Texts {
    searching: "Looking for monitors…",
    no_monitors: "No monitors with DDC/CI found",
    not_responding: "not responding",

    menu_autostart: "Start with Windows",
    menu_elevated: "Run as administrator",
    menu_open_config: "Open configuration",
    menu_reload_config: "Reload configuration",
    menu_quit: "Quit",

    hint_brightness: "brightness {}",
    hint_volume: "volume {}",
    hint_muted: " (muted)",

    config_not_loaded: "The configuration was not loaded: {}",
    config_applied: "Configuration applied",
    config_applied_hotkeys_taken: "Configuration applied, but another program holds these hotkeys: {}",
    config_not_applied: "The configuration was not applied: {}",

    needs_elevation: "The graphics driver lets only programs with administrator rights send this \
        command. Turn on “Run as administrator” in the menu of the mondeck icon.",
    needs_elevation_not_installed: "The graphics driver lets only programs with administrator \
        rights send this command. Install mondeck with its installer, then turn on “Run as \
        administrator” in the menu of its icon.",
    adapter_cannot_send: "This command cannot be sent through this graphics adapter: {}",
    monitor_refused: "The monitor did not take the command: {}",

    elevation_not_changed: "“Run as administrator” was not changed: {}",
    elevation_other_account: "The consent came from another account. mondeck can run as \
        administrator only for an account that is an administrator itself.",
};

static RUSSIAN: Texts = Texts {
    searching: "Поиск мониторов…",
    no_monitors: "Мониторы с DDC/CI не найдены",
    not_responding: "нет связи",

    menu_autostart: "Запускать вместе с Windows",
    menu_elevated: "Запускать с правами администратора",
    menu_open_config: "Открыть конфигурацию",
    menu_reload_config: "Перечитать конфигурацию",
    menu_quit: "Выход",

    hint_brightness: "яркость {}",
    hint_volume: "громкость {}",
    hint_muted: " (без звука)",

    config_not_loaded: "Конфигурация не загружена: {}",
    config_applied: "Конфигурация применена",
    config_applied_hotkeys_taken: "Конфигурация применена, но эти сочетания заняты другой программой: {}",
    config_not_applied: "Конфигурация не применена: {}",

    needs_elevation: "Драйвер видеокарты разрешает эту команду только программам с правами \
        администратора. Включите «Запускать с правами администратора» в меню значка mondeck.",
    needs_elevation_not_installed: "Драйвер видеокарты разрешает эту команду только программам \
        с правами администратора. Установите mondeck установщиком и включите «Запускать с \
        правами администратора» в меню значка.",
    adapter_cannot_send: "Через эту видеокарту команду отправить нельзя: {}",
    monitor_refused: "Монитор не принял команду: {}",

    elevation_not_changed: "«Запускать с правами администратора» не изменено: {}",
    elevation_other_account: "Согласие дала другая учётная запись. mondeck может работать с \
        правами администратора только для учётной записи, которая сама является администратором.",
};

#[cfg(test)]
mod tests {
    use super::*;

    const LANGUAGES: [Language; 2] = [Language::English, Language::Russian];

    #[test]
    fn setting_wins_over_the_display_language() {
        use config::Language as Setting;
        assert_eq!(
            Language::choose(Setting::En, locale::RUSSIAN),
            Language::English
        );
        assert_eq!(
            Language::choose(Setting::Ru, locale::ENGLISH),
            Language::Russian
        );
    }

    #[test]
    fn automatic_choice_follows_windows_and_falls_back_to_english() {
        use config::Language as Setting;
        assert_eq!(
            Language::choose(Setting::Auto, locale::RUSSIAN),
            Language::Russian
        );
        assert_eq!(
            Language::choose(Setting::Auto, locale::ENGLISH),
            Language::English
        );
        // German, which the program does not speak.
        assert_eq!(Language::choose(Setting::Auto, 0x07), Language::English);
        assert_eq!(Language::choose(Setting::Auto, 0), Language::English);
    }

    #[test]
    fn texts_with_a_value_have_exactly_one_place_for_it() {
        for language in LANGUAGES {
            for text in language.texts().with_value() {
                assert_eq!(text.matches("{}").count(), 1, "{language:?}: {text}");
            }
        }
    }

    #[test]
    fn plain_texts_have_no_place_for_a_value_and_none_is_empty() {
        for language in LANGUAGES {
            let texts = language.texts();
            for text in texts.plain() {
                assert!(!text.contains("{}"), "{language:?}: {text}");
            }
            for text in texts.plain().into_iter().chain(texts.with_value()) {
                assert!(!text.trim().is_empty(), "{language:?} has an empty text");
            }
        }
    }

    #[test]
    fn notices_name_the_menu_item_as_the_menu_shows_it() {
        for language in LANGUAGES {
            let texts = language.texts();
            for notice in [
                texts.needs_elevation,
                texts.needs_elevation_not_installed,
                texts.elevation_not_changed,
            ] {
                assert!(
                    notice.contains(texts.menu_elevated),
                    "{language:?}: {notice}"
                );
            }
        }
    }

    #[test]
    fn languages_differ() {
        let (english, russian) = (Language::English.texts(), Language::Russian.texts());
        for (one, other) in english.plain().into_iter().zip(russian.plain()) {
            assert_ne!(one, other);
        }
    }

    #[test]
    fn value_takes_the_place_of_the_braces() {
        assert_eq!(fill("brightness {}", 35), "brightness 35");
        assert_eq!(fill("a {} b", "x {} y"), "a x {} y b");
        assert_eq!(fill("no place", 1), "no place");
    }
}
