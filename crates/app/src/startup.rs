//! What the program was started to do, as told by its arguments.
//!
//! Most of the arguments are for the installer and for the program itself,
//! which starts copies of itself for work that needs other rights.

/// Exit code of [`Mode::Elevation`] when the consent prompt was answered
/// with another account than the one that asked.
pub const EXIT_OTHER_ACCOUNT: u8 = 4;

/// Exit code for arguments that make no sense.
pub const EXIT_USAGE: u8 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    /// Run in the notification area.
    Run(RunOptions),
    /// `--quit`: ask the running copy to exit and wait until it has.
    Quit,
    /// `--autostart on|off`: make the program start with Windows for this
    /// user, or stop that. For the installer, which runs it as the user: on
    /// after a first installation, off before the program is removed.
    Autostart(bool),
    /// `--remove-task`: remove the scheduled task that starts the program
    /// with administrator rights. For the installer, which has those rights.
    RemoveTask,
    /// `--elevation on|off [--user <sid>]`: register or remove that task. The
    /// program starts itself this way, with administrator rights, when the
    /// user switches "Run as administrator" in the menu.
    Elevation {
        enable: bool,
        /// The user who asked. The task is of no use to anybody else.
        user: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RunOptions {
    /// `--show`: open the flyout, of the running copy if there is one.
    pub show: bool,
    /// `--task`: started by the scheduled task, so do not hand over to it.
    pub from_task: bool,
}

/// Reads the arguments that follow the program name.
pub fn parse(arguments: &[String]) -> Result<Mode, String> {
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match arguments.as_slice() {
        ["--quit"] => Ok(Mode::Quit),
        ["--autostart", switch] => Ok(Mode::Autostart(on_or_off(switch)?)),
        ["--remove-task"] => Ok(Mode::RemoveTask),
        ["--elevation", switch] => Ok(Mode::Elevation {
            enable: on_or_off(switch)?,
            user: None,
        }),
        ["--elevation", switch, "--user", user] => Ok(Mode::Elevation {
            enable: on_or_off(switch)?,
            user: Some((*user).to_owned()),
        }),
        flags => {
            let mut options = RunOptions::default();
            for flag in flags {
                match *flag {
                    "--show" => options.show = true,
                    "--task" => options.from_task = true,
                    other => return Err(format!("unexpected argument {other:?}")),
                }
            }
            Ok(Mode::Run(options))
        }
    }
}

fn on_or_off(text: &str) -> Result<bool, String> {
    match text {
        "on" => Ok(true),
        "off" => Ok(false),
        other => Err(format!("expected on or off, not {other:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(arguments: &[&str]) -> Result<Mode, String> {
        let arguments: Vec<String> = arguments.iter().map(|&text| text.to_owned()).collect();
        parse(&arguments)
    }

    #[test]
    fn no_arguments_run_the_program() {
        assert_eq!(mode(&[]), Ok(Mode::Run(RunOptions::default())));
    }

    #[test]
    fn run_flags_combine_in_any_order() {
        assert_eq!(
            mode(&["--show"]),
            Ok(Mode::Run(RunOptions {
                show: true,
                from_task: false,
            }))
        );
        assert_eq!(
            mode(&["--task", "--show"]),
            Ok(Mode::Run(RunOptions {
                show: true,
                from_task: true,
            }))
        );
        assert_eq!(mode(&["--show", "--task"]), mode(&["--task", "--show"]));
    }

    #[test]
    fn single_purpose_modes_stand_alone() {
        assert_eq!(mode(&["--quit"]), Ok(Mode::Quit));
        assert_eq!(mode(&["--autostart", "on"]), Ok(Mode::Autostart(true)));
        assert_eq!(mode(&["--autostart", "off"]), Ok(Mode::Autostart(false)));
        assert!(mode(&["--autostart"]).is_err());
        assert!(mode(&["--autostart", "on", "--show"]).is_err());
        assert_eq!(mode(&["--remove-task"]), Ok(Mode::RemoveTask));
        assert!(mode(&["--quit", "--show"]).is_err());
        assert!(mode(&["--show", "--quit"]).is_err());
    }

    #[test]
    fn elevation_takes_a_switch_and_optionally_the_user() {
        assert_eq!(
            mode(&["--elevation", "on"]),
            Ok(Mode::Elevation {
                enable: true,
                user: None,
            })
        );
        assert_eq!(
            mode(&["--elevation", "off", "--user", "S-1-5-21-1-2-3-1001"]),
            Ok(Mode::Elevation {
                enable: false,
                user: Some("S-1-5-21-1-2-3-1001".to_owned()),
            })
        );
        assert!(mode(&["--elevation"]).is_err());
        assert!(mode(&["--elevation", "maybe"]).is_err());
        assert!(mode(&["--elevation", "on", "--user"]).is_err());
    }

    #[test]
    fn unknown_arguments_are_refused() {
        let error = mode(&["--shwo"]).expect_err("typo");
        assert!(error.contains("--shwo"), "{error}");
        assert!(mode(&["config.toml"]).is_err());
    }
}
