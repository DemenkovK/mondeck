// No console window: this program lives in the notification area.
#![windows_subsystem = "windows"]

fn main() -> std::process::ExitCode {
    mondeck::app::run()
}
