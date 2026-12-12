//! The tray application: glue between the interface, the hotkeys and the
//! DDC thread.
//!
//! Everything here runs on the UI thread. The monitors are only ever touched
//! by the DDC thread; this side keeps a copy of their state, changes the copy
//! the moment the user acts, and sends the matching writes off. Reports from
//! the DDC thread correct the copy afterwards.

use std::cell::{Cell, RefCell};
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;
use std::time::{Duration, Instant};

use mondeck_core::action::{self, Action, Amount, LevelKind, Switch, Target};
use mondeck_core::config::Config;
use mondeck_core::ddc::DdcErrorKind;
use mondeck_core::state::MonitorState;
use mondeck_core::worker::{Command, Event};
use mondeck_win::hotkeys::HotkeyManager;
use mondeck_win::instance::SingleInstance;
use mondeck_win::screen::Screen;
use mondeck_win::window::OwnerEvent;
use mondeck_win::{autostart, elevation, locale, process, screen, settings, shell, theme, window};
use slint::winit_030::winit::event::WindowEvent;
use slint::winit_030::winit::platform::windows::{CornerPreference, WindowAttributesExtWindows};
use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{ComponentHandle, Model, VecModel};

use crate::i18n::{Language, Texts, fill};
use crate::startup::{self, Mode, RunOptions};
use crate::ui::{Flyout, MonitorData, Theme, Tray};
use crate::worker::Worker;
use crate::{logger, model, placement, ui};

/// Gap between the flyout and the edges of the work area, in logical pixels.
const MARGIN: f32 = 12.0;

/// A click on the notification icon while the flyout is open first takes the
/// focus away, which hides the flyout, and then arrives as a click. Within
/// this time after hiding, a click therefore must not open it again.
const REOPEN_GUARD: Duration = Duration::from_millis(300);

/// When to ask again monitors that have not sent their capabilities, counted
/// from the start of the program or from a display change. A monitor that
/// was just connected or switched to this computer may need a moment.
const SETTLE_REPROBES: [Duration; 3] = [
    Duration::from_secs(2),
    Duration::from_secs(6),
    Duration::from_secs(15),
];

/// Shortest time between later attempts, which are made when the flyout is
/// open. A monitor running on guessed capabilities lacks its inputs, so it is
/// asked often; one that never answered is most likely a laptop panel.
const REPROBE_GUESSED: Duration = Duration::from_secs(60);
const REPROBE_SILENT: Duration = Duration::from_secs(600);

/// Window class of the invisible window that stands for a running instance.
const OWNER_CLASS: &str = "mondeck.owner";

/// How many frames the flyout may take to settle on its size before it is
/// revealed regardless.
const SETTLE_FRAMES: u32 = 6;

/// How long the flyout may stay cloaked at most. Frames normally arrive
/// within milliseconds; this is the guard against one that never comes.
const SETTLE_TIMEOUT: Duration = Duration::from_millis(400);

/// How long `--quit` waits for the running copy to be gone.
const QUIT_TIMEOUT: Duration = Duration::from_secs(10);

/// How long a start that hands over to the scheduled task waits for the copy
/// that task starts, and how often it repeats the request meanwhile.
const HANDOVER_TIMEOUT: Duration = Duration::from_secs(10);
const HANDOVER_RETRY: Duration = Duration::from_secs(3);

/// When to read the monitors again after a switch was thrown. A monitor
/// answers nothing sensible for several seconds while it moves its USB port,
/// for one; after that the reading shows whether the switch took.
const CONFIRM_DELAY: Duration = Duration::from_secs(7);

/// The copy that is to take this one's place once it has let go of
/// everything, when "Run as administrator" was switched.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Successor {
    /// Started by the scheduled task, with administrator rights.
    Elevated,
    /// Started by the shell, with the rights of the desktop.
    Ordinary,
}

thread_local! {
    static SUCCESSOR: Cell<Option<Successor>> = const { Cell::new(None) };
}

/// Slint builds the rows of the flyout while drawing a frame, so the height
/// the content needs is only known after a frame. The flyout is therefore
/// shown cloaked, sized once that frame is through, and revealed after that.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Visibility {
    Hidden,
    /// Shown but cloaked, for the given number of frames so far.
    Settling(u32),
    Revealed,
}

struct App {
    flyout: Flyout,
    tray: Tray,
    texts: &'static Texts,
    /// Path of this program, when Windows tells.
    executable: Option<PathBuf>,
    rows: Rc<VecModel<MonitorData>>,
    /// What the interface assumes the monitors are set to.
    monitors: Vec<MonitorState>,
    /// Counts the user's actions. A report requested before the latest action
    /// describes the monitors as they were and is ignored.
    generation: u64,
    worker: Worker,
    hotkeys: HotkeyManager,
    /// Actions of the registered hotkeys, indexed by hotkey id.
    bindings: Vec<Action>,
    config_path: PathBuf,
    visibility: Visibility,
    /// The screen the flyout was opened on.
    screen: Option<Screen>,
    hidden_at: Option<Instant>,
    /// Whether the notice outlives the flyout being hidden.
    notice_stays: bool,
    /// How many of [`SETTLE_REPROBES`] have been used since the last start or
    /// display change.
    settle_reprobes: usize,
    last_reprobe: Instant,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `action` on the application. For callbacks that Slint invokes from
/// its event loop.
fn with_app(action: impl FnOnce(&mut App)) {
    APP.with(|cell| match cell.try_borrow_mut() {
        Ok(mut app) => {
            if let Some(app) = app.as_mut() {
                action(app);
            }
        }
        Err(_) => log::warn!("an event arrived while another one was handled and was dropped"),
    });
}

/// Queues `action` to run on the application from the event loop. For
/// everything that does not come from there: the DDC thread, and the window
/// procedures of the hotkeys, the notification icon and the flyout, which
/// Windows calls in between or in the middle of the loop's own work.
fn post(action: impl FnOnce(&mut App) + Send + 'static) {
    if slint::invoke_from_event_loop(move || with_app(action)).is_err() {
        log::error!("the event loop is gone");
    }
}

/// Does what the arguments ask for; see [`startup`]. Without arguments that
/// is running in the notification area.
pub fn run() -> ExitCode {
    process::load_libraries_from_system_only();
    if process::is_elevated() {
        process::restore_system_locations();
    }
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match startup::parse(&arguments) {
        Ok(Mode::Run(options)) => run_application(options),
        Ok(Mode::Quit) => {
            if window::close_and_wait(OWNER_CLASS, QUIT_TIMEOUT) {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Ok(Mode::Autostart(true)) => {
            exit_code(std::env::current_exe().and_then(|executable| autostart::enable(&executable)))
        }
        Ok(Mode::Autostart(false)) => exit_code(autostart::disable()),
        Ok(Mode::RemoveTask) => exit_code(elevation::unregister()),
        Ok(Mode::Elevation { enable, user }) => change_elevation(enable, user.as_deref()),
        // There is no console to complain on.
        Err(_) => ExitCode::from(startup::EXIT_USAGE),
    }
}

fn exit_code(result: io::Result<()>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

/// The part of switching "Run as administrator" that needs the rights: this
/// program, started again with them, registers or removes the task.
fn change_elevation(enable: bool, asked_by: Option<&str>) -> ExitCode {
    logger::init(&log_path());
    // With an account of its own, the one who gave consent is not the one
    // who asked, and a task for the former would start nothing for the
    // latter.
    let same_user = match (asked_by, process::user_sid()) {
        (Some(asked_by), Ok(user)) => asked_by.eq_ignore_ascii_case(&user),
        _ => true,
    };
    let result = if !same_user {
        log::warn!("consent was given by another account; nothing was changed");
        log::logger().flush();
        return ExitCode::from(startup::EXIT_OTHER_ACCOUNT);
    } else if enable {
        std::env::current_exe().and_then(|executable| elevation::register(&executable))
    } else {
        elevation::unregister()
    };
    match &result {
        Ok(()) => log::info!(
            "run as administrator switched {}",
            if enable { "on" } else { "off" }
        ),
        Err(error) => log::error!("cannot switch run as administrator: {error}"),
    }
    log::logger().flush();
    exit_code(result)
}

fn run_application(options: RunOptions) -> ExitCode {
    // A copy is running already, with whichever rights. At most it is asked
    // to show itself.
    if window::is_running(OWNER_CLASS) {
        if options.show {
            window::request_show(OWNER_CLASS);
        }
        return ExitCode::SUCCESS;
    }
    let executable = std::env::current_exe().ok();

    // With "Run as administrator" on, the scheduled task starts the copy
    // that stays, and this one only brought the request.
    let hand_over = !options.from_task
        && !process::is_elevated()
        && executable.as_deref().is_some_and(elevation::is_registered);
    if hand_over && handed_over() {
        if options.show {
            window::request_show(OWNER_CLASS);
        }
        return ExitCode::SUCCESS;
    }

    let Some(instance) = SingleInstance::acquire("mondeck") else {
        // Another start got here first and has no window yet, or the copy
        // that had one is on its way out.
        if options.show {
            show_when_running();
        }
        return ExitCode::SUCCESS;
    };
    logger::init(&log_path());
    std::panic::set_hook(Box::new(|panic| {
        // Half an application is worse than none: its icon would stay in the
        // notification area and do nothing.
        log::error!("{panic}");
        log::logger().flush();
        std::process::exit(101);
    }));
    log::info!(
        "mondeck {} starting{}{}",
        env!("CARGO_PKG_VERSION"),
        if process::is_elevated() {
            " with administrator rights"
        } else {
            ""
        },
        if options.from_task {
            ", by the scheduled task"
        } else {
            ""
        }
    );
    if hand_over {
        // Better without the rights than not at all.
        log::warn!("the scheduled task did not bring the program up; running without it");
    }
    if let Some(executable) = &executable
        && let Err(error) = autostart::follow(executable)
    {
        log::warn!("cannot update the start with Windows: {error}");
    }

    let outcome = match start(options, executable.clone()) {
        Ok(()) => {
            log::info!("exiting");
            ExitCode::SUCCESS
        }
        Err(error) => {
            log::error!("{error}");
            ExitCode::FAILURE
        }
    };

    // Only now may another copy start: this one has let go of the monitors,
    // the hotkeys, its window and its name.
    drop(instance);
    if let (Some(successor), Some(executable)) = (SUCCESSOR.take(), executable) {
        let started = match successor {
            Successor::Elevated => elevation::start(),
            Successor::Ordinary => shell::start_unelevated(&executable),
        };
        if let Err(error) = started {
            log::error!("cannot start again: {error}");
        }
    }
    log::logger().flush();
    outcome
}

/// Where this process logs. A copy with administrator rights does not write
/// into the user's folders: other programs of the user control those and
/// could make the file land somewhere else. It logs next to the program,
/// where only administrators can write.
fn log_path() -> PathBuf {
    if process::is_elevated()
        && let Ok(executable) = std::env::current_exe()
    {
        return executable.with_file_name("mondeck.log");
    }
    settings::log_path()
}

/// Has the scheduled task start the program and waits until that copy is
/// there. The task scheduler accepts requests it then drops, such as one
/// that arrives while the copy it started before is still on its way out,
/// so the request is repeated. Returns false when no copy came up.
fn handed_over() -> bool {
    let deadline = Instant::now() + HANDOVER_TIMEOUT;
    let mut asked: Option<Instant> = None;
    while Instant::now() < deadline {
        if window::is_running(OWNER_CLASS) {
            return true;
        }
        if asked.is_none_or(|at| at.elapsed() >= HANDOVER_RETRY) {
            if elevation::start().is_err() {
                return false;
            }
            asked = Some(Instant::now());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

/// Waits for a copy that is about to be there, and asks it to show its
/// flyout.
fn show_when_running() {
    let deadline = Instant::now() + HANDOVER_TIMEOUT;
    while Instant::now() < deadline {
        if window::request_show(OWNER_CLASS) {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn start(
    options: RunOptions,
    executable: Option<PathBuf>,
) -> Result<(), Box<dyn std::error::Error>> {
    let owner = window::create_owner(OWNER_CLASS, |event| match event {
        OwnerEvent::CloseRequested => quit(),
        OwnerEvent::DisplayChanged => post(App::on_display_change),
        OwnerEvent::ShowRequested => post(App::show_flyout),
    })?;
    slint::BackendSelector::new()
        .backend_name("winit".to_owned())
        .renderer_name("software".to_owned())
        .with_winit_window_attributes_hook(move |attributes| {
            // An owned window has no taskbar button and stays out of Alt+Tab.
            attributes
                .with_owner_window(owner)
                .with_skip_taskbar(true)
                .with_undecorated_shadow(true)
                .with_corner_preference(CornerPreference::Round)
        })
        .select()?;

    let config_path = settings::config_path();
    let (config, config_error) = match settings::load_config(&config_path) {
        Ok(config) => (config, None),
        Err(error) => {
            log::error!("{error}");
            (Config::default(), Some(error.to_string()))
        }
    };

    let texts = language(&config).texts();
    let flyout = Flyout::new()?;
    let rows = Rc::new(VecModel::<MonitorData>::default());
    flyout.set_monitors(rows.clone().into());
    flyout.set_status(texts.searching.into());
    flyout.set_wheel_step(wheel_step(&config));
    connect_flyout(&flyout);

    let tray = Tray::new()?;
    tray.set_image(tray_image());
    tray.set_about(format!("mondeck {}", env!("CARGO_PKG_VERSION")).into());
    tray.set_autostart(autostart::is_enabled());
    let elevation_available = executable.as_deref().is_some_and(elevation::is_available);
    tray.set_elevation_available(elevation_available);
    tray.set_elevated(executable.as_deref().is_some_and(elevation::is_registered));
    connect_tray(&tray, config_path.clone());
    show_texts(&flyout, &tray, texts);

    let worker = Worker::spawn(config.clone(), |event| post(move |app| app.on_event(event)))?;
    let hotkeys = HotkeyManager::new(|id| post(move |app| app.on_hotkey(id)))?;

    let mut app = App {
        flyout,
        tray,
        texts,
        executable,
        rows,
        monitors: Vec::new(),
        generation: 0,
        worker,
        hotkeys,
        bindings: Vec::new(),
        config_path,
        visibility: Visibility::Hidden,
        screen: None,
        hidden_at: None,
        notice_stays: false,
        settle_reprobes: 0,
        last_reprobe: Instant::now(),
    };
    app.register_hotkeys(&config);
    if let Some(error) = config_error {
        // Shown when the flyout is opened; nothing pops up at logon.
        app.set_notice(&fill(texts.config_not_loaded, error), true, true);
    }
    app.request_refresh(true, false);
    APP.with(|cell| *cell.borrow_mut() = Some(app));

    if options.show {
        post(App::show_flyout);
    }

    slint::run_event_loop_until_quit()?;

    // Stops the DDC thread and removes the hotkeys and the icon while the
    // toolkit is still around.
    APP.with(|cell| cell.borrow_mut().take());
    // Gone before the process is, so that a copy started from here on does
    // not take this one for running.
    window::destroy_owner(owner);
    Ok(())
}

fn wheel_step(config: &Config) -> i32 {
    i32::from(config.general.wheel_step.max(1))
}

fn language(config: &Config) -> Language {
    Language::choose(config.general.language, locale::display_language())
}

/// Puts the texts of a language into the parts of the interface that carry
/// their own.
fn show_texts(flyout: &Flyout, tray: &Tray, texts: &Texts) {
    let flyout_texts = flyout.global::<ui::Texts>();
    flyout_texts.set_not_responding(texts.not_responding.into());

    let menu = tray.global::<ui::Texts>();
    menu.set_menu_autostart(texts.menu_autostart.into());
    menu.set_menu_elevated(texts.menu_elevated.into());
    menu.set_menu_open_config(texts.menu_open_config.into());
    menu.set_menu_reload_config(texts.menu_reload_config.into());
    menu.set_menu_quit(texts.menu_quit.into());
}

/// The notification icon at the size Windows shows it, so it is not scaled.
fn tray_image() -> slint::Image {
    let bitmap = mondeck_icon::render(screen::small_icon_size());
    let pixels = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
        &bitmap.rgba,
        bitmap.size,
        bitmap.size,
    );
    slint::Image::from_rgba8(pixels)
}

fn target(monitor: i32) -> Target {
    Target::Index(usize::try_from(monitor).unwrap_or(usize::MAX))
}

fn connect_flyout(flyout: &Flyout) {
    flyout.on_set_brightness(|monitor, value| {
        with_app(|app| app.set_level(monitor, LevelKind::Brightness, value));
    });
    flyout.on_set_volume(|monitor, value| {
        with_app(|app| app.set_level(monitor, LevelKind::Volume, value));
    });
    flyout.on_toggle_mute(|monitor| {
        with_app(|app| app.act(target(monitor), &Action::Mute(Switch::Toggle)));
    });
    flyout.on_select_input(|monitor, input| with_app(|app| app.select_input(monitor, input)));
    flyout.on_select_control(|monitor, control, option| {
        with_app(|app| app.select_control(monitor, control, option));
    });
    flyout.on_dismiss(|| with_app(App::hide_flyout));
    // Alt+F4 and the like close the flyout the same way Escape does.
    flyout.window().on_close_requested(|| {
        post(App::hide_flyout);
        slint::CloseRequestResponse::KeepWindowShown
    });

    flyout.window().on_winit_window_event(|_, event| {
        match event {
            // A flyout goes away when the user turns to something else.
            WindowEvent::Focused(false) => post(App::hide_flyout),
            // Posted, so that it runs once Slint has drawn the frame.
            WindowEvent::RedrawRequested => post(App::after_frame),
            _ => {}
        }
        EventResult::Propagate
    });
}

fn connect_tray(tray: &Tray, config_path: PathBuf) {
    tray.on_activate(|| post(App::toggle_flyout));
    tray.on_toggle_autostart(|| post(App::toggle_autostart));
    tray.on_toggle_elevation(|| post(App::toggle_elevation));
    tray.on_reload_config(|| post(App::reload_config));
    tray.on_open_config(move || {
        // Not through the application: starting the editor can make Windows
        // dispatch other events to this thread before it returns.
        if let Err(error) = shell::open_in_editor(&config_path) {
            log::warn!("cannot open {}: {error}", config_path.display());
        }
    });
    tray.on_quit(quit);
}

fn quit() {
    if slint::quit_event_loop().is_err() {
        log::error!("the event loop is gone");
    }
}

impl App {
    fn request_refresh(&mut self, rescan: bool, reprobe: bool) {
        if reprobe {
            self.last_reprobe = Instant::now();
        }
        self.worker.send(Command::Refresh {
            generation: self.generation,
            rescan,
            reprobe,
        });
    }

    /// Carries out an action: the interface changes at once, the monitors
    /// follow as fast as DDC allows.
    fn act(&mut self, target: Target, action: &Action) {
        if *action == Action::ToggleFlyout {
            self.toggle_flyout();
            return;
        }
        let writes = action::apply(&mut self.monitors, target, action);
        if writes.is_empty() {
            return;
        }
        if matches!(action, Action::Level { .. }) {
            // A slider produces these by the dozen.
            log::debug!("{action:?}");
        } else {
            log::info!("{action:?}");
        }
        self.generation += 1;
        for write in writes {
            self.worker.send(Command::Write(write));
        }
        self.show_values();
        if matches!(action, Action::Control { .. }) {
            // What the flyout shows is an assumption until the monitor has
            // been read again.
            slint::Timer::single_shot(CONFIRM_DELAY, || {
                with_app(|app| app.request_refresh(false, false));
            });
        }
    }

    fn set_level(&mut self, monitor: i32, kind: LevelKind, value: i32) {
        let value = u16::try_from(value.max(0)).unwrap_or(u16::MAX);
        self.act(
            target(monitor),
            &Action::Level {
                kind,
                amount: Amount::Absolute(value),
            },
        );
    }

    fn select_input(&mut self, monitor: i32, input: i32) {
        let id = usize::try_from(monitor)
            .ok()
            .and_then(|monitor| self.monitors.get(monitor))
            .zip(usize::try_from(input).ok())
            .and_then(|(state, input)| state.layout.inputs.get(input))
            .map(|input| input.id.clone());
        if let Some(id) = id {
            self.act(target(monitor), &Action::Input(id));
            // The monitor is about to show something else.
            self.hide_flyout();
        }
    }

    fn select_control(&mut self, monitor: i32, control: i32, option: i32) {
        let ids = usize::try_from(monitor)
            .ok()
            .and_then(|monitor| self.monitors.get(monitor))
            .zip(usize::try_from(control).ok())
            .and_then(|(state, control)| state.layout.controls.get(control))
            .zip(usize::try_from(option).ok())
            .and_then(|(control, option)| {
                Some((control.id.clone(), control.options.get(option)?.id.clone()))
            });
        if let Some((control, option)) = ids {
            self.act(target(monitor), &Action::Control { control, option });
        }
    }

    fn on_hotkey(&mut self, id: u32) {
        if let Some(action) = self.bindings.get(id as usize).cloned() {
            self.act(Target::All, &action);
        }
    }

    fn on_event(&mut self, event: Event) {
        match event {
            Event::States {
                generation,
                states,
                guessed,
                silent,
            } => {
                if generation == self.generation {
                    self.show_states(states);
                } else {
                    log::debug!(
                        "report {generation} is older than action {}",
                        self.generation
                    );
                }
                self.reprobe_if_due(guessed, silent);
            }
            Event::WriteFailed { request, error } => {
                log::warn!(
                    "write of 0x{:02X} to {} failed: {error}",
                    request.code,
                    request.key
                );
                let text = match error.kind {
                    DdcErrorKind::NeedsElevation if self.tray.get_elevation_available() => {
                        self.texts.needs_elevation.to_owned()
                    }
                    DdcErrorKind::NeedsElevation => {
                        self.texts.needs_elevation_not_installed.to_owned()
                    }
                    DdcErrorKind::Unsupported => fill(self.texts.adapter_cannot_send, &error),
                    DdcErrorKind::Failed => fill(self.texts.monitor_refused, &error),
                };
                self.announce(&text, true, false);
                // The assumed state is wrong now; find out the real one.
                self.request_refresh(true, false);
            }
        }
    }

    /// A monitor came or went. That is also what switching the monitor to
    /// this computer's input looks like, so without this the hotkeys would
    /// keep acting on whatever was connected when the flyout was last open.
    fn on_display_change(&mut self) {
        self.settle_reprobes = 0;
        self.request_refresh(true, true);
    }

    /// Asks monitors that have not sent their capabilities again: a few times
    /// soon after start or a display change, later only now and then while
    /// the flyout is open.
    fn reprobe_if_due(&mut self, guessed: bool, silent: bool) {
        if !guessed && !silent {
            return;
        }
        if let Some(&delay) = SETTLE_REPROBES.get(self.settle_reprobes) {
            self.settle_reprobes += 1;
            slint::Timer::single_shot(delay, || with_app(|app| app.request_refresh(true, true)));
            return;
        }
        let interval = if guessed {
            REPROBE_GUESSED
        } else {
            REPROBE_SILENT
        };
        if self.visibility != Visibility::Hidden && self.last_reprobe.elapsed() >= interval {
            self.request_refresh(true, true);
        }
    }

    /// Takes over a report from the DDC thread.
    fn show_states(&mut self, states: Vec<MonitorState>) {
        let same_layout = states.len() == self.monitors.len()
            && states
                .iter()
                .zip(&self.monitors)
                .all(|(new, old)| new.key == old.key && new.layout == old.layout);
        self.monitors = states;
        if same_layout {
            self.show_values();
        } else {
            let rows: Vec<MonitorData> = self.monitors.iter().map(model::monitor_data).collect();
            self.rows.set_vec(rows);
            self.tray
                .set_hint(model::hint(&self.monitors, self.texts).into());
        }
        self.flyout.set_status(
            if self.monitors.is_empty() {
                self.texts.no_monitors
            } else {
                ""
            }
            .into(),
        );
    }

    /// Copies the assumed values into the rows the interface shows.
    fn show_values(&mut self) {
        for (index, state) in self.monitors.iter().enumerate() {
            if let Some(mut row) = self.rows.row_data(index) {
                model::update_values(&mut row, state);
                self.rows.set_row_data(index, row);
            }
        }
        self.tray
            .set_hint(model::hint(&self.monitors, self.texts).into());
    }

    fn toggle_flyout(&mut self) {
        if self.visibility != Visibility::Hidden {
            self.hide_flyout();
        } else if self.hidden_at.is_none_or(|at| at.elapsed() >= REOPEN_GUARD) {
            self.show_flyout();
        }
    }

    fn show_flyout(&mut self) {
        if self.visibility != Visibility::Hidden {
            return;
        }
        self.flyout
            .global::<Theme>()
            .set_dark(theme::system_uses_dark_mode());
        // The corner of the screen the pointer is on: the notification area
        // that was just clicked, or the screen in use for a hotkey.
        let (x, y) = screen::cursor_position().unwrap_or((0, 0));
        self.screen = screen::screen_at(x, y);

        self.set_cloaked(true);
        self.place();
        if let Err(error) = self.flyout.show() {
            log::error!("cannot show the flyout: {error}");
            self.set_cloaked(false);
            return;
        }
        // The very first time, the window only exists from here on.
        self.set_cloaked(true);
        self.visibility = Visibility::Settling(0);
        slint::Timer::single_shot(SETTLE_TIMEOUT, || with_app(App::reveal));
        // The monitors may have changed since the last look.
        self.request_refresh(true, false);
    }

    /// Ends the cloaked phase of an opening flyout.
    fn reveal(&mut self) {
        if !matches!(self.visibility, Visibility::Settling(_)) {
            return;
        }
        self.set_cloaked(false);
        self.take_foreground();
        self.visibility = Visibility::Revealed;
    }

    fn hide_flyout(&mut self) {
        if self.visibility == Visibility::Hidden {
            return;
        }
        if let Err(error) = self.flyout.hide() {
            log::warn!("cannot hide the flyout: {error}");
        }
        self.visibility = Visibility::Hidden;
        self.hidden_at = Some(Instant::now());
        if !self.notice_stays {
            self.flyout.set_notice("".into());
        }
    }

    /// Runs after every frame the flyout has drawn: by now the height its
    /// content needs is known.
    fn after_frame(&mut self) {
        let Visibility::Settling(frames) = self.visibility else {
            if self.visibility == Visibility::Revealed {
                // The content may have changed under an open flyout.
                self.fit();
            }
            return;
        };
        if self.fit() || frames >= SETTLE_FRAMES {
            self.reveal();
        } else {
            self.visibility = Visibility::Settling(frames + 1);
            // Windows may refuse the new size, in which case nothing would
            // prompt another frame.
            self.flyout.window().request_redraw();
        }
    }

    /// Makes the window as large as its content. Returns true when it already
    /// was; otherwise the change is under way and another frame follows.
    fn fit(&self) -> bool {
        let Some(screen) = self.screen else {
            return true;
        };
        let wanted = self.wanted_size(screen);
        let actual = self.flyout.window().size();
        let fits = (actual.width as i32 - wanted.0).abs() <= 1
            && (actual.height as i32 - wanted.1).abs() <= 1;
        if !fits {
            self.place();
        }
        fits
    }

    /// Size of the content in physical pixels.
    fn wanted_size(&self, screen: Screen) -> (i32, i32) {
        (
            placement::physical(self.flyout.get_content_width(), screen.scale),
            placement::physical(self.flyout.get_content_height(), screen.scale),
        )
    }

    /// Sizes the flyout to its content and keeps it in its corner.
    fn place(&self) {
        let Some(screen) = self.screen else {
            return;
        };
        let margin = placement::physical(MARGIN, screen.scale);
        let (left, top) =
            placement::flyout_origin(screen.work_area, self.wanted_size(screen), margin);

        // Position first: moving to a monitor with another scale factor
        // changes what the logical size means in pixels.
        let window = self.flyout.window();
        window.set_position(slint::PhysicalPosition::new(left, top));
        window.set_size(slint::LogicalSize::new(
            self.flyout.get_content_width(),
            self.flyout.get_content_height(),
        ));
    }

    /// Handle of the flyout's window, once Slint has created it.
    fn window_handle(&self) -> Option<isize> {
        self.flyout
            .window()
            .with_winit_window(|window| {
                match window.window_handle().map(|handle| handle.as_raw()) {
                    Ok(RawWindowHandle::Win32(handle)) => Some(handle.hwnd.get()),
                    _ => None,
                }
            })
            .flatten()
    }

    fn set_cloaked(&self, cloaked: bool) {
        if let Some(handle) = self.window_handle()
            && !window::set_cloaked(handle, cloaked)
        {
            log::debug!("the window manager refused to change the cloak");
        }
    }

    /// Gives the flyout the keyboard focus. Without it Windows would not tell
    /// the flyout when the user clicks somewhere else.
    fn take_foreground(&self) {
        match self.window_handle() {
            Some(handle) if window::bring_to_foreground(handle) => {}
            Some(_) => log::debug!("Windows refused to give the flyout the foreground"),
            None => log::warn!("the flyout has no window"),
        }
    }

    /// Puts a notice at the top of the flyout. With `stays` it survives the
    /// flyout being closed, for problems that last until something is fixed.
    fn set_notice(&mut self, text: &str, problem: bool, stays: bool) {
        self.flyout.set_notice(text.into());
        self.flyout.set_notice_is_problem(problem);
        self.notice_stays = stays;
    }

    /// Shows a notice to the user right now.
    fn announce(&mut self, text: &str, problem: bool, stays: bool) {
        self.set_notice(text, problem, stays);
        // An open flyout adjusts itself after its next frame.
        self.show_flyout();
    }

    /// Registers the hotkeys of a configuration and returns the ones Windows
    /// refused, usually because another program holds them.
    fn register_hotkeys(&mut self, config: &Config) -> Vec<String> {
        self.hotkeys.unregister_all();
        self.bindings.clear();
        let mut refused = Vec::new();
        for (hotkey, action) in config.bindings().unwrap_or_default() {
            // Holding a key for "a bit more" keeps stepping; everything else
            // happens once per press.
            let repeat = matches!(
                action,
                Action::Level {
                    amount: Amount::Relative(_),
                    ..
                }
            );
            let id = self.bindings.len() as u32;
            match self.hotkeys.register(id, hotkey, repeat) {
                Ok(()) => self.bindings.push(action),
                Err(error) => {
                    log::warn!("hotkey {hotkey} is not available: {error}");
                    refused.push(hotkey.to_string());
                }
            }
        }
        refused
    }

    fn reload_config(&mut self) {
        match settings::load_config(&self.config_path) {
            Ok(config) => {
                let refused = self.register_hotkeys(&config);
                self.flyout.set_wheel_step(wheel_step(&config));
                self.texts = language(&config).texts();
                show_texts(&self.flyout, &self.tray, self.texts);
                self.tray
                    .set_hint(model::hint(&self.monitors, self.texts).into());
                self.worker.send(Command::Configure(config));
                self.request_refresh(true, false);
                if refused.is_empty() {
                    self.announce(self.texts.config_applied, false, false);
                } else {
                    let text = fill(self.texts.config_applied_hotkeys_taken, refused.join(", "));
                    self.announce(&text, true, false);
                }
                log::info!("configuration reloaded");
            }
            Err(error) => {
                log::warn!("{error}");
                self.announce(&fill(self.texts.config_not_applied, error), true, true);
            }
        }
    }

    fn toggle_autostart(&mut self) {
        let result = if autostart::is_enabled() {
            autostart::disable()
        } else {
            std::env::current_exe().and_then(|executable| autostart::enable(&executable))
        };
        if let Err(error) = result {
            log::warn!("cannot change autostart: {error}");
        }
        // The menu shows what is in the registry, whatever just happened.
        self.tray.set_autostart(autostart::is_enabled());
    }

    /// Switches "Run as administrator". Only an administrator may register
    /// or remove the scheduled task behind it, so unless this copy already
    /// runs as one, the program starts itself again for that and Windows
    /// asks the user for consent.
    fn toggle_elevation(&mut self) {
        let Some(executable) = self.executable.clone() else {
            return;
        };
        let enable = !elevation::is_registered(&executable);
        log::info!(
            "switching run as administrator {}",
            if enable { "on" } else { "off" }
        );
        let result = if process::is_elevated() {
            if enable {
                elevation::register(&executable)
            } else {
                elevation::unregister()
            }
            .map(|()| true)
        } else {
            change_elevation_with_consent(&executable, enable)
        };
        let registered = elevation::is_registered(&executable);
        // The menu shows what is registered, whatever just happened.
        self.tray.set_elevated(registered);

        match result {
            Ok(true) if registered == enable => {
                // The rights of a running program cannot change: another
                // copy takes over, started the way that gives the rights
                // now wanted.
                let successor = match (enable, process::is_elevated()) {
                    (true, false) => Some(Successor::Elevated),
                    (false, true) => Some(Successor::Ordinary),
                    _ => None,
                };
                if successor.is_some() {
                    SUCCESSOR.set(successor);
                    quit();
                }
            }
            Ok(true) => {
                log::error!("the scheduled task is not as it was asked for");
                self.announce(
                    &fill(self.texts.elevation_not_changed, "schtasks"),
                    true,
                    false,
                );
            }
            Ok(false) => self.announce(self.texts.elevation_other_account, true, false),
            Err(error) if error.raw_os_error() == Some(elevation::DECLINED) => {
                log::info!("consent was declined");
            }
            Err(error) => {
                log::error!("cannot switch run as administrator: {error}");
                self.announce(&fill(self.texts.elevation_not_changed, error), true, false);
            }
        }
    }
}

/// Has a copy of this program, started with administrator rights, register
/// or remove the scheduled task. Returns false when the consent was given
/// with another account, for which nothing is changed.
fn change_elevation_with_consent(executable: &Path, enable: bool) -> io::Result<bool> {
    let switch = if enable { "on" } else { "off" };
    let arguments = match process::user_sid() {
        Ok(user) => format!("--elevation {switch} --user {user}"),
        Err(_) => format!("--elevation {switch}"),
    };
    match elevation::run_elevated(executable, &arguments)? {
        0 => Ok(true),
        code if code == u32::from(startup::EXIT_OTHER_ACCOUNT) => Ok(false),
        code => Err(io::Error::other(format!(
            "the program ended with code {code}; see the log"
        ))),
    }
}
