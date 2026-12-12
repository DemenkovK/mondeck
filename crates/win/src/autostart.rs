//! Start with Windows.
//!
//! Two mechanisms exist, and which one applies is decided by how the program
//! was installed:
//!
//! - The per-user `Run` registry key starts it with ordinary rights.
//! - A scheduled task named `mondeck`, created by the installer for
//!   computers where input switching needs administrator rights, starts it
//!   elevated without a prompt. When that task exists it is the one that is
//!   switched on and off, and changing it needs elevation.

use std::io;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Output};

use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "mondeck";

/// Name of the scheduled task of an elevated installation.
pub const TASK_NAME: &str = "mondeck";

/// Keeps `schtasks.exe` from flashing a console window.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The command registered in the `Run` key, if any.
pub fn registered_command() -> Option<String> {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN_KEY, KEY_READ)
        .and_then(|key| key.get_value::<String, _>(VALUE_NAME))
        .ok()
}

/// State of the scheduled task: `None` when there is none, otherwise whether
/// it is enabled.
pub fn task_enabled() -> Option<bool> {
    let output = schtasks(&["/Query", "/TN", TASK_NAME, "/XML"]).ok()?;
    output
        .status
        .success()
        .then(|| enabled_in_task_xml(&String::from_utf8_lossy(&output.stdout)))
}

pub fn is_enabled() -> bool {
    task_enabled().unwrap_or(false) || registered_command().is_some()
}

/// Makes the program start at logon: through the scheduled task when one
/// exists, otherwise by registering `executable` in the `Run` key.
pub fn enable(executable: &Path) -> io::Result<()> {
    if task_enabled().is_some() {
        return change_task("/ENABLE");
    }
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN_KEY)?;
    key.set_value(VALUE_NAME, &command_line(executable))
}

pub fn disable() -> io::Result<()> {
    if task_enabled() == Some(true) {
        change_task("/DISABLE")?;
    }
    let key = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(RUN_KEY, KEY_SET_VALUE)?;
    match key.delete_value(VALUE_NAME) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn schtasks(arguments: &[&str]) -> io::Result<Output> {
    Command::new("schtasks.exe")
        .args(arguments)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
}

fn change_task(switch: &str) -> io::Result<()> {
    let output = schtasks(&["/Change", "/TN", TASK_NAME, switch])?;
    if output.status.success() {
        Ok(())
    } else {
        // Typically "access denied": the task runs elevated, so only an
        // elevated process may change it.
        let reason = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        Err(io::Error::new(io::ErrorKind::PermissionDenied, reason))
    }
}

/// Reads the task-wide switch from a task definition. A task is enabled
/// unless its settings say otherwise; triggers have a switch of their own,
/// which is not this one.
fn enabled_in_task_xml(xml: &str) -> bool {
    let settings = xml
        .split_once("<Settings>")
        .and_then(|(_, rest)| rest.split_once("</Settings>"))
        .map_or("", |(settings, _)| settings);
    !settings
        .replace(char::is_whitespace, "")
        .contains("<Enabled>false</Enabled>")
}

/// The path in quotes, so that spaces in it do not split the command.
fn command_line(executable: &Path) -> String {
    format!("\"{}\"", executable.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_quotes_the_path() {
        let path = Path::new(r"C:\Program Files\mondeck\mondeck.exe");
        assert_eq!(
            command_line(path),
            r#""C:\Program Files\mondeck\mondeck.exe""#
        );
    }

    #[test]
    fn task_switch_is_read_from_the_settings() {
        let task = |settings: &str| {
            format!(
                "<Task><Triggers><LogonTrigger><Enabled>false</Enabled></LogonTrigger></Triggers>\
                 <Settings>{settings}</Settings><Actions/></Task>"
            )
        };
        assert!(enabled_in_task_xml(&task("<Enabled>true</Enabled>")));
        assert!(enabled_in_task_xml(&task("<Hidden>false</Hidden>")));
        assert!(!enabled_in_task_xml(&task("<Enabled>false</Enabled>")));
        assert!(!enabled_in_task_xml(&task(
            "\r\n    <Enabled> false </Enabled>\r\n"
        )));
        assert!(enabled_in_task_xml("not a task at all"));
    }

    #[test]
    fn missing_task_is_reported_as_absent() {
        // No machine has a task of this name.
        let output = schtasks(&["/Query", "/TN", "mondeck-test-no-such-task", "/XML"])
            .expect("schtasks runs");
        assert!(!output.status.success());
    }
}
