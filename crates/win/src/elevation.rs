//! Running with administrator rights without a prompt at every start.
//!
//! Some graphics drivers let only administrators send the command certain
//! monitors need for switching inputs. Asking for consent at every logon
//! would be no way to start a tray program, so consent is given once: a
//! scheduled task that belongs to the user is registered to start the
//! program with the highest privileges, and an ordinary start hands over to
//! that task.
//!
//! The task has no trigger of its own. Whether the program starts at logon
//! stays a matter of [`crate::autostart`]; the task only decides with which
//! rights it then runs.
//!
//! A task that starts a program with administrator rights is only as safe as
//! that program's file. [`is_available`] therefore limits the arrangement to
//! installations under `Program Files`, where ordinary users cannot write.

use std::io;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows_sys::Win32::UI::Shell::{
    FOLDERID_ProgramFiles, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS,
    SHELLEXECUTEINFOW, SHGetKnownFolderPath, ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows_sys::w;

use crate::process;
use crate::system::system_program;
use crate::util::{from_wide_pointer, wide};

/// Name of the scheduled task.
pub const TASK_NAME: &str = "mondeck";

/// Argument the task starts the program with. It tells a start by the task
/// from an ordinary one, which hands over to the task.
pub const TASK_ARGUMENT: &str = "--task";

/// `ERROR_CANCELLED`: what [`run_elevated`] fails with when the user declines
/// the consent prompt.
pub const DECLINED: i32 = 1223;

/// Keeps `schtasks.exe` from flashing a console window.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// What a registered task says about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct TaskFacts {
    enabled: bool,
    /// Security identifier of the user the task runs as.
    user: String,
    /// The program the task starts.
    command: String,
}

/// Whether the program at this path may be given the task: only when it is
/// installed where ordinary users cannot replace it.
pub fn is_available(executable: &Path) -> bool {
    program_files().is_some_and(|directory| is_inside(executable, &directory))
}

/// Whether a start of this program by the current user is handed over to the
/// task: the task exists, is switched on, runs as this user and starts this
/// very file.
///
/// The path is compared as `schtasks` prints it, in the console's character
/// set. A path with characters outside of ASCII may therefore not be
/// recognised, and the program then simply runs without the task.
pub fn is_registered(executable: &Path) -> bool {
    // Asking about the task means starting a program; where the task may
    // not exist, the answer is known without.
    if !is_available(executable) {
        return false;
    }
    let Some(facts) = query() else {
        return false;
    };
    let Ok(user) = process::user_sid() else {
        return false;
    };
    facts.enabled
        && facts.user.eq_ignore_ascii_case(&user)
        && facts
            .command
            .eq_ignore_ascii_case(&executable.to_string_lossy())
}

/// Registers the task for the current user, replacing an earlier one. Needs
/// administrator rights.
pub fn register(executable: &Path) -> io::Result<()> {
    if !is_available(executable) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the program is not installed under Program Files",
        ));
    }
    let user = process::user_sid()?;
    // The definition goes through a file, which `schtasks` reads with
    // administrator rights. It is written next to the program, where only
    // administrators can write, so that nobody can swap it on the way.
    let definition = executable.with_file_name("elevation-task.xml");
    std::fs::write(&definition, utf16_file(&task_xml(executable, &user)))?;
    let result = schtasks(&[
        "/Create".as_ref(),
        "/TN".as_ref(),
        TASK_NAME.as_ref(),
        "/XML".as_ref(),
        definition.as_os_str(),
        "/F".as_ref(),
    ])
    .and_then(succeeded);
    let _ = std::fs::remove_file(&definition);
    result
}

/// Removes the task, whoever it belongs to. Needs administrator rights.
/// Succeeds when there is none.
pub fn unregister() -> io::Result<()> {
    if query().is_none() {
        return Ok(());
    }
    schtasks(&[
        "/Delete".as_ref(),
        "/TN".as_ref(),
        TASK_NAME.as_ref(),
        "/F".as_ref(),
    ])
    .and_then(succeeded)
}

/// Starts the task, and with it the program with administrator rights. Works
/// without those rights for the user the task belongs to.
pub fn start() -> io::Result<()> {
    schtasks(&["/Run".as_ref(), "/TN".as_ref(), TASK_NAME.as_ref()]).and_then(succeeded)
}

/// Runs a program with administrator rights and waits for it. Windows asks
/// the user for consent first; when the user declines, the error carries
/// [`DECLINED`]. Returns the exit code of the program.
pub fn run_elevated(executable: &Path, arguments: &str) -> io::Result<u32> {
    let file = wide(&executable.to_string_lossy());
    let parameters = wide(arguments);
    let mut execution = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        // Keep the process handle, report failures as error codes instead of
        // message boxes, and finish the start before returning.
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: file.as_ptr(),
        lpParameters: parameters.as_ptr(),
        lpDirectory: null(),
        nShow: SW_HIDE,
        ..SHELLEXECUTEINFOW::default()
    };
    // SAFETY: the structure is initialised, its size is set, and the strings
    // it points to are NUL-terminated and outlive the call.
    if unsafe { ShellExecuteExW(&mut execution) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let child = execution.hProcess;
    if child.is_null() {
        return Err(io::Error::other("the program was started without a handle"));
    }
    let mut code = 0u32;
    // SAFETY: the handle was just returned to us, is waited on and queried
    // while open, and closed exactly once.
    let known = unsafe {
        WaitForSingleObject(child, INFINITE);
        let known = GetExitCodeProcess(child, &mut code) != 0;
        CloseHandle(child);
        known
    };
    if known {
        Ok(code)
    } else {
        Err(io::Error::last_os_error())
    }
}

/// The `Program Files` directory of this computer, as Windows knows it.
fn program_files() -> Option<PathBuf> {
    let mut path = null_mut();
    // SAFETY: the folder identifier is a constant, a null token asks for the
    // current user, and `path` receives a string that is freed below.
    let result = unsafe { SHGetKnownFolderPath(&FOLDERID_ProgramFiles, 0, null_mut(), &mut path) };
    // SAFETY: on success `path` is a NUL-terminated string; in either case
    // the documentation asks for it to be freed, and null is accepted.
    let directory = (result >= 0 && !path.is_null()).then(|| unsafe { from_wide_pointer(path) });
    // SAFETY: see above; the pointer is not used after this.
    unsafe { CoTaskMemFree(path.cast()) };
    directory.map(PathBuf::from)
}

/// Whether `path` lies inside `directory`, without regard to case.
fn is_inside(path: &Path, directory: &Path) -> bool {
    let path = path.to_string_lossy().to_lowercase();
    let mut directory = directory.to_string_lossy().to_lowercase();
    if directory.is_empty() {
        return false;
    }
    if !directory.ends_with('\\') {
        directory.push('\\');
    }
    path.starts_with(&directory) && !path.contains("..")
}

/// The facts of the registered task, or `None` when there is none.
fn query() -> Option<TaskFacts> {
    let output = schtasks(&[
        "/Query".as_ref(),
        "/TN".as_ref(),
        TASK_NAME.as_ref(),
        "/XML".as_ref(),
    ])
    .ok()?;
    output
        .status
        .success()
        .then(|| parse_task(&String::from_utf8_lossy(&output.stdout)))
}

fn schtasks(arguments: &[&std::ffi::OsStr]) -> io::Result<Output> {
    Command::new(system_program("schtasks.exe"))
        .args(arguments)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
}

fn succeeded(output: Output) -> io::Result<()> {
    if output.status.success() {
        return Ok(());
    }
    // Typically "access denied". The text is in the console's character set
    // and may be garbled for other languages than English; the log still
    // shows that, and when, it failed.
    let reason = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    Err(io::Error::new(io::ErrorKind::PermissionDenied, reason))
}

/// The task definition: start `executable` for the user with the highest
/// privileges that user has, on demand only.
fn task_xml(executable: &Path, user: &str) -> String {
    // A scheduled task defaults to a priority below normal, to stopping when
    // the computer goes on battery, and to being ended after three days.
    // None of that suits a program the user interacts with all day.
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Starts mondeck with administrator rights, which some graphics drivers require for switching monitor inputs. Managed from the menu of the mondeck icon.</Description>
  </RegistrationInfo>
  <Triggers />
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{command}</Command>
      <Arguments>{TASK_ARGUMENT}</Arguments>
    </Exec>
  </Actions>
</Task>
"#,
        user = escape_xml(user),
        command = escape_xml(&executable.to_string_lossy()),
    )
}

/// The bytes of a UTF-16 file with a byte order mark, which is the encoding
/// the definition declares.
fn utf16_file(text: &str) -> Vec<u8> {
    std::iter::once(0xFEFF)
        .chain(text.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn escape_xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn unescape_xml(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Reads the facts from a task definition as `schtasks /Query /XML` prints
/// it. Settings that have their default value are left out of that output; a
/// task is enabled unless its settings say otherwise.
fn parse_task(xml: &str) -> TaskFacts {
    let settings = element(xml, "Settings").unwrap_or_default();
    TaskFacts {
        enabled: element(settings, "Enabled")
            .is_none_or(|value| !value.eq_ignore_ascii_case("false")),
        user: element(xml, "UserId").map(unescape_xml).unwrap_or_default(),
        command: element(xml, "Command")
            .map(unescape_xml)
            .unwrap_or_default(),
    }
}

/// Text content of the first element with this name.
fn element<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let (_, rest) = xml.split_once(&format!("<{name}>"))?;
    let (content, _) = rest.split_once(&format!("</{name}>"))?;
    Some(content.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROGRAM: &str = r"C:\Program Files\mondeck\mondeck.exe";
    const USER: &str = "S-1-5-21-1111111111-2222222222-3333333333-1001";

    /// What `schtasks /Query /XML` printed for a task registered from
    /// [`task_xml`] on Windows 11: defaults are dropped and a `URI` is added.
    const QUERIED: &str = "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\r\r\n\
        <Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\r\r\n\
        <RegistrationInfo>\r\r\n<Description>Starts mondeck</Description>\r\r\n<URI>\\mondeck</URI>\r\r\n</RegistrationInfo>\r\r\n\
        <Principals>\r\r\n<Principal id=\"Author\">\r\r\n\
        <UserId>S-1-5-21-1111111111-2222222222-3333333333-1001</UserId>\r\r\n\
        <LogonType>InteractiveToken</LogonType>\r\r\n<RunLevel>HighestAvailable</RunLevel>\r\r\n</Principal>\r\r\n</Principals>\r\r\n\
        <Settings>\r\r\n<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>\r\r\n\
        <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>\r\r\n<Priority>5</Priority>\r\r\n</Settings>\r\r\n\
        <Triggers />\r\r\n<Actions Context=\"Author\">\r\r\n<Exec>\r\r\n\
        <Command>C:\\Program Files\\mondeck\\mondeck.exe</Command>\r\r\n<Arguments>--task</Arguments>\r\r\n\
        </Exec>\r\r\n</Actions>\r\r\n</Task>";

    #[test]
    fn definition_starts_the_program_for_the_user_with_full_rights() {
        let xml = task_xml(Path::new(PROGRAM), USER);
        assert!(xml.contains(&format!("<UserId>{USER}</UserId>")));
        assert!(xml.contains(&format!("<Command>{PROGRAM}</Command>")));
        assert!(xml.contains("<Arguments>--task</Arguments>"));
        assert!(xml.contains("<RunLevel>HighestAvailable</RunLevel>"));
        assert!(xml.contains("<Triggers />"), "started on demand only");
        assert!(xml.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
        assert!(xml.contains("<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>"));
    }

    #[test]
    fn definition_reads_back_as_written() {
        let facts = parse_task(&task_xml(Path::new(PROGRAM), USER));
        assert_eq!(
            facts,
            TaskFacts {
                enabled: true,
                user: USER.to_owned(),
                command: PROGRAM.to_owned(),
            }
        );
    }

    #[test]
    fn special_characters_in_the_path_survive_the_definition() {
        let odd = Path::new(r"C:\Program Files\R&D <tools>\mondeck.exe");
        let xml = task_xml(odd, USER);
        assert!(
            xml.contains(r"<Command>C:\Program Files\R&amp;D &lt;tools&gt;\mondeck.exe</Command>")
        );
        assert_eq!(parse_task(&xml).command, odd.to_string_lossy());
    }

    #[test]
    fn queried_task_is_understood() {
        assert_eq!(
            parse_task(QUERIED),
            TaskFacts {
                enabled: true,
                user: USER.to_owned(),
                command: PROGRAM.to_owned(),
            }
        );
    }

    #[test]
    fn switched_off_task_is_told_from_a_switched_off_trigger() {
        let task = |settings: &str| {
            format!(
                "<Task><Triggers><LogonTrigger><Enabled>false</Enabled></LogonTrigger></Triggers>\
                 <Settings>{settings}</Settings><Actions/></Task>"
            )
        };
        assert!(parse_task(&task("<Enabled>true</Enabled>")).enabled);
        assert!(parse_task(&task("<Hidden>false</Hidden>")).enabled);
        assert!(!parse_task(&task("<Enabled>false</Enabled>")).enabled);
        assert!(!parse_task(&task("\r\n    <Enabled> false </Enabled>\r\n")).enabled);
    }

    #[test]
    fn text_that_is_no_task_has_no_facts() {
        let facts = parse_task("ERROR: The system cannot find the file specified.");
        assert_eq!(facts.user, "");
        assert_eq!(facts.command, "");
    }

    #[test]
    fn definition_file_is_utf16_with_a_byte_order_mark() {
        assert_eq!(utf16_file("<a>"), [0xFF, 0xFE, b'<', 0, b'a', 0, b'>', 0]);
    }

    #[test]
    fn only_paths_below_the_directory_are_inside() {
        let directory = Path::new(r"C:\Program Files");
        assert!(is_inside(Path::new(PROGRAM), directory));
        assert!(is_inside(
            Path::new(r"c:\program files\mondeck\mondeck.exe"),
            directory
        ));
        assert!(is_inside(
            Path::new(PROGRAM),
            Path::new(r"C:\Program Files\")
        ));
        assert!(!is_inside(
            Path::new(r"C:\Program Files Extra\mondeck.exe"),
            directory
        ));
        assert!(!is_inside(
            Path::new(r"C:\Users\me\Downloads\mondeck.exe"),
            directory
        ));
        assert!(!is_inside(
            Path::new(r"C:\Program Files\..\Users\me\mondeck.exe"),
            directory
        ));
        assert!(!is_inside(Path::new(PROGRAM), Path::new("")));
    }

    #[test]
    fn program_files_is_known_and_a_build_is_not_inside() {
        let directory = program_files().expect("Windows knows the directory");
        assert!(directory.is_dir(), "{}", directory.display());
        // Tests run from the build directory, which is not a place where the
        // arrangement may be offered.
        let test_program = std::env::current_exe().expect("a path");
        assert!(!is_available(&test_program));
        assert!(!is_registered(&test_program));
    }

    #[test]
    fn registering_is_refused_outside_of_program_files() {
        let test_program = std::env::current_exe().expect("a path");
        let error = register(&test_program).expect_err("refused");
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn missing_task_cannot_be_started() {
        // No machine has a task of this name.
        let output = schtasks(&[
            "/Run".as_ref(),
            "/TN".as_ref(),
            "mondeck-test-no-such-task".as_ref(),
        ])
        .expect("schtasks runs");
        assert!(succeeded(output).is_err());
    }
}
