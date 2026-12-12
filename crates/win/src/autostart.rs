//! Start with Windows, through the per-user `Run` registry key.

use std::io;
use std::path::Path;

use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "mondeck";

/// The command registered to run at logon, if any.
pub fn registered_command() -> Option<String> {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN_KEY, KEY_READ)
        .and_then(|key| key.get_value::<String, _>(VALUE_NAME))
        .ok()
}

pub fn is_enabled() -> bool {
    registered_command().is_some()
}

/// Registers `executable` to run at logon.
pub fn enable(executable: &Path) -> io::Result<()> {
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN_KEY)?;
    key.set_value(VALUE_NAME, &command_line(executable))
}

pub fn disable() -> io::Result<()> {
    let key = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(RUN_KEY, KEY_SET_VALUE)?;
    match key.delete_value(VALUE_NAME) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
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
}
