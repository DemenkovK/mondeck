//! Where mondeck keeps its files, and loading the configuration file.

use std::io;
use std::path::{Path, PathBuf};

use mondeck_core::config::{Config, ConfigError, DEFAULT_CONFIG};

use crate::process;

const APP_DIR: &str = "mondeck";

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("{path}: {source}")]
    Config { path: PathBuf, source: ConfigError },
}

/// `%APPDATA%\mondeck\config.toml`
pub fn config_path() -> PathBuf {
    base("APPDATA").join(APP_DIR).join("config.toml")
}

/// `%LOCALAPPDATA%\mondeck\mondeck.log`
pub fn log_path() -> PathBuf {
    base("LOCALAPPDATA").join(APP_DIR).join("mondeck.log")
}

fn base(variable: &str) -> PathBuf {
    std::env::var_os(variable).map_or_else(std::env::temp_dir, PathBuf::from)
}

/// Reads the configuration file. A missing file yields the default
/// configuration and is created from the commented template, for the user
/// to edit.
///
/// A process with administrator rights only reads. The folder of the file
/// belongs to the user, whose other programs could make a write from here
/// land somewhere else.
pub fn load_config(path: &Path) -> Result<Config, LoadError> {
    load(path, !process::is_elevated())
}

fn load(path: &Path, create: bool) -> Result<Config, LoadError> {
    let io_error = |source| LoadError::Io {
        path: path.to_owned(),
        source,
    };
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if create {
                if let Some(directory) = path.parent() {
                    std::fs::create_dir_all(directory).map_err(io_error)?;
                }
                std::fs::write(path, DEFAULT_CONFIG).map_err(io_error)?;
            }
            DEFAULT_CONFIG.to_owned()
        }
        Err(error) => return Err(io_error(error)),
    };
    // Notepad may save the file with a byte order mark, which TOML rejects.
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(&text);
    Config::parse(text).map_err(|source| LoadError::Config {
        path: path.to_owned(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let directory =
            std::env::temp_dir().join(format!("mondeck-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        directory
    }

    #[test]
    fn missing_file_is_created_from_the_template() {
        let directory = scratch("create");
        let path = directory.join("nested").join("config.toml");
        let config = load(&path, true).expect("template is valid");
        assert_eq!(config, Config::default());
        assert_eq!(
            std::fs::read_to_string(&path).expect("file was written"),
            DEFAULT_CONFIG
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn missing_file_is_left_missing_when_only_reading() {
        let directory = scratch("read-only");
        let path = directory.join("nested").join("config.toml");
        let config = load(&path, false).expect("defaults");
        assert_eq!(config, Config::default());
        assert!(!directory.exists(), "nothing was created");
    }

    #[test]
    fn existing_file_is_read_and_left_alone() {
        let directory = scratch("read");
        std::fs::create_dir_all(&directory).expect("scratch directory");
        let path = directory.join("config.toml");
        let text = "\u{FEFF}[general]\nwheel_step = 7\n";
        std::fs::write(&path, text).expect("file written");
        assert_eq!(
            load(&path, false).expect("valid file").general.wheel_step,
            7
        );
        assert_eq!(
            std::fs::read_to_string(&path).expect("file still there"),
            text
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn invalid_file_reports_its_path() {
        let directory = scratch("invalid");
        std::fs::create_dir_all(&directory).expect("scratch directory");
        let path = directory.join("config.toml");
        std::fs::write(&path, "[general]\nwheel_stpe = 1\n").expect("file written");
        let error = load_config(&path)
            .expect_err("typo is rejected")
            .to_string();
        assert!(error.contains("config.toml"), "{error}");
        assert!(error.contains("wheel_stpe"), "{error}");
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn files_live_under_the_application_directory() {
        assert!(config_path().ends_with(r"mondeck\config.toml"));
        assert!(log_path().ends_with(r"mondeck\mondeck.log"));
    }
}
