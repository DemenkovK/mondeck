//! A log file, because a program without a console has nowhere else to
//! complain.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

use mondeck_win::clock;

/// The file is started over once it grows past this size.
const MAX_SIZE: u64 = 256 * 1024;

struct FileLogger {
    file: Mutex<File>,
}

impl log::Log for FileLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= log::max_level()
    }

    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        if let Ok(mut file) = self.file.lock() {
            // A log line that cannot be written has nowhere to be reported.
            let _ = writeln!(
                file,
                "{} {:5} {}",
                clock::timestamp(),
                record.level(),
                record.args()
            );
        }
    }

    fn flush(&self) {
        if let Ok(mut file) = self.file.lock() {
            let _ = file.flush();
        }
    }
}

/// Starts logging to `path`. Set the environment variable `MONDECK_DEBUG` for
/// more detail. Without a writable file the program runs without a log.
pub fn init(path: &Path) {
    let Ok(file) = open(path) else {
        return;
    };
    let logger = Box::leak(Box::new(FileLogger {
        file: Mutex::new(file),
    }));
    if log::set_logger(logger).is_ok() {
        let level = if std::env::var_os("MONDECK_DEBUG").is_some() {
            log::LevelFilter::Debug
        } else {
            log::LevelFilter::Info
        };
        log::set_max_level(level);
    }
}

fn open(path: &Path) -> std::io::Result<File> {
    if let Some(directory) = path.parent() {
        std::fs::create_dir_all(directory)?;
    }
    let oversized = std::fs::metadata(path).is_ok_and(|metadata| metadata.len() > MAX_SIZE);
    OpenOptions::new()
        .create(true)
        .append(!oversized)
        .write(true)
        .truncate(oversized)
        .open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let directory =
            std::env::temp_dir().join(format!("mondeck-log-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        directory.join("nested").join("mondeck.log")
    }

    #[test]
    fn log_file_is_appended_to() {
        let path = scratch("append");
        writeln!(open(&path).expect("file opens"), "first").expect("write");
        writeln!(open(&path).expect("file opens"), "second").expect("write");
        assert_eq!(
            std::fs::read_to_string(&path).expect("file exists"),
            "first\nsecond\n"
        );
    }

    #[test]
    fn oversized_log_file_is_started_over() {
        let path = scratch("truncate");
        std::fs::create_dir_all(path.parent().expect("has a parent")).expect("directory");
        std::fs::write(&path, vec![b'x'; MAX_SIZE as usize + 1]).expect("write");
        writeln!(open(&path).expect("file opens"), "fresh").expect("write");
        assert_eq!(
            std::fs::read_to_string(&path).expect("file exists"),
            "fresh\n"
        );
    }
}
