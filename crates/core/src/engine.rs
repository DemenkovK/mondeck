//! Ties monitors, their capabilities and the configuration together.
//!
//! The engine owns the DDC devices. It does blocking I/O and is meant to live
//! on its own thread in the tray application; the command line tool calls it
//! directly.

use std::collections::HashMap;
use std::time::Duration;

use crate::action::WriteRequest;
use crate::caps::Capabilities;
use crate::config::Config;
use crate::ddc::{Ddc, DdcError, RetryPolicy, retry};
use crate::layout::{self, MonitorLayout};
use crate::monitor::MonitorInfo;
use crate::state::{self, MonitorState, Probe};
use crate::vcp;

/// Source of monitors: the operating system, or a mock in tests.
pub trait Backend {
    type Device: Ddc;

    /// Lists the monitors that are part of the desktop right now. Devices
    /// from an earlier call may stop working after a display change.
    fn enumerate(&mut self) -> Vec<(MonitorInfo, Self::Device)>;
}

/// A monitor that answers over DDC/CI.
#[derive(Debug)]
pub struct Session<D> {
    pub info: MonitorInfo,
    pub capabilities: Capabilities,
    /// False when the capabilities had to be guessed because the monitor did
    /// not send them; see [`Probe::Partial`].
    pub complete: bool,
    pub layout: MonitorLayout,
    pub device: D,
}

pub struct Engine<B: Backend> {
    backend: B,
    config: Config,
    policy: RetryPolicy,
    probe_policy: RetryPolicy,
    sessions: Vec<Session<B::Device>>,
    unsupported: Vec<MonitorInfo>,
    /// Probe results by monitor key. Probing takes seconds, so it is done
    /// once per monitor unless [`Engine::retry_incomplete`] asks again.
    probed: HashMap<String, Probe>,
    last_states: HashMap<String, MonitorState>,
}

impl<B: Backend> Engine<B> {
    pub fn new(backend: B, config: Config) -> Self {
        Self {
            backend,
            config,
            policy: RetryPolicy::default(),
            probe_policy: RetryPolicy::new(4, Duration::from_millis(250)),
            sessions: Vec::new(),
            unsupported: Vec::new(),
            probed: HashMap::new(),
            last_states: HashMap::new(),
        }
    }

    /// Policy for reads and writes of VCP values.
    pub fn with_retry_policy(mut self, policy: RetryPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// Policy for the capabilities request made when a monitor is first seen.
    pub fn with_probe_policy(mut self, policy: RetryPolicy) -> Self {
        self.probe_policy = policy;
        self
    }

    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }

    /// Replaces the configuration and re-applies profiles to known monitors.
    pub fn set_config(&mut self, config: Config) {
        self.config = config;
        for session in &mut self.sessions {
            session.layout = layout::resolve(
                &session.info,
                &session.capabilities,
                self.config.profile_for(&session.info),
            );
        }
    }

    /// Looks for monitors again. New ones are probed; known ones reuse their
    /// cached capabilities but get a fresh device.
    pub fn rescan(&mut self) {
        let found = self.backend.enumerate();
        self.sessions.clear();
        self.unsupported.clear();
        // Keep what is known about monitors that went away, in case they come
        // back, but not the open questions about them.
        self.probed.retain(|key, probed| {
            probed.is_complete() || found.iter().any(|(info, _)| info.key == *key)
        });

        for (info, mut device) in found {
            let probed = match self.probed.get(&info.key) {
                Some(known) => known.clone(),
                None => {
                    let probed = state::probe(&mut device, self.probe_policy, self.policy);
                    if !probed.is_complete() {
                        log::info!("{}: incomplete probe: {probed:?}", info.display_name());
                    }
                    self.probed.insert(info.key.clone(), probed.clone());
                    probed
                }
            };
            let complete = probed.is_complete();
            match probed {
                Probe::Complete(capabilities) | Probe::Partial(capabilities) => {
                    let layout =
                        layout::resolve(&info, &capabilities, self.config.profile_for(&info));
                    self.sessions.push(Session {
                        info,
                        capabilities,
                        complete,
                        layout,
                        device,
                    });
                }
                Probe::Silent => self.unsupported.push(info),
            }
        }

        let sessions = &self.sessions;
        self.last_states
            .retain(|key, _| sessions.iter().any(|session| session.info.key == *key));
    }

    /// True when some connected monitor did not send its capabilities: it
    /// is either listed as unsupported or runs with guessed capabilities.
    pub fn has_incomplete(&self) -> bool {
        self.probed.values().any(|probed| !probed.is_complete())
    }

    /// True when some connected monitor runs with guessed capabilities.
    pub fn has_guessed(&self) -> bool {
        self.probed
            .values()
            .any(|probed| matches!(probed, Probe::Partial(_)))
    }

    /// True when some connected monitor did not answer at all.
    pub fn has_silent(&self) -> bool {
        self.probed
            .values()
            .any(|probed| matches!(probed, Probe::Silent))
    }

    /// Makes the next [`Engine::rescan`] probe again the monitors that did
    /// not send their capabilities. A monitor that was waking up, or whose
    /// answer collided with other DDC traffic, may answer now.
    pub fn retry_incomplete(&mut self) {
        self.probed.retain(|_, probed| probed.is_complete());
    }

    /// Reads the current state of every monitor.
    pub fn refresh(&mut self) -> Vec<MonitorState> {
        let mut states = Vec::with_capacity(self.sessions.len());
        for session in &mut self.sessions {
            let state = state::read_state(
                &mut session.device,
                &session.info.key,
                &session.layout,
                self.last_states.get(&session.info.key),
                self.policy,
            );
            self.last_states
                .insert(session.info.key.clone(), state.clone());
            states.push(state);
        }
        states
    }

    /// Carries out one write. A failure may only mean that the device went
    /// stale after a display change, so the monitor is looked up again and
    /// the write repeated once before the error is reported.
    ///
    /// Returns whether a command was sent. A conditional write sends none
    /// when the monitor is already where it should be.
    pub fn write(&mut self, request: &WriteRequest) -> Result<bool, DdcError> {
        let result = match self.write_once(request) {
            Err(error) if !error.is_final() => {
                log::info!(
                    "write of 0x{:02X} failed ({error}); looking for the monitor again",
                    request.code
                );
                self.rescan();
                self.write_once(request)
            }
            result => result,
        };
        if result.is_ok() {
            self.remember_write(request);
            self.fit_picture(request);
        }
        result
    }

    /// Gives the computer's picture the size that goes with a write, where
    /// the write names one. Whether that works is up to Windows and does not
    /// decide whether the write counts as done.
    fn fit_picture(&mut self, request: &WriteRequest) {
        let Some(resolution) = request.resolution else {
            return;
        };
        let Some(session) = self
            .sessions
            .iter_mut()
            .find(|session| session.info.key == request.key)
        else {
            return;
        };
        match session.device.set_resolution(resolution) {
            Ok(true) => log::info!("resolution is {resolution}"),
            Ok(false) => log::info!("resolution {resolution} is not offered; left as it is"),
            Err(error) => log::warn!("cannot change the resolution to {resolution}: {error}"),
        }
    }

    /// Brings the remembered state in line with a write that went through.
    /// That state stands in for values a monitor fails to answer for, and
    /// without this a failed read would bring back what was there before the
    /// write. Monitors are slow to answer right after some changes, a switch
    /// of the USB port among them.
    fn remember_write(&mut self, request: &WriteRequest) {
        let Some(state) = self.last_states.get_mut(&request.key) else {
            return;
        };
        // A conditional write leaves the monitor at the value it was
        // conditional on, whether it had to be sent or not.
        let reached = request.unless.unwrap_or(request.value);
        let matches = |choice: &layout::Choice| {
            choice.code == request.code
                && choice.source == request.source
                && choice.value == reached
        };

        if request.source.is_none() && request.unless.is_none() {
            match request.code {
                vcp::BRIGHTNESS => {
                    if let Some(level) = &mut state.brightness {
                        level.value = reached.min(level.max);
                    }
                }
                vcp::VOLUME => {
                    if let Some(level) = &mut state.volume {
                        level.value = reached.min(level.max);
                    }
                }
                vcp::MUTE if state.layout.mute => state.muted = Some(reached == vcp::MUTE_ON),
                _ => {}
            }
        }
        if let Some(input) = state.layout.inputs.iter().position(matches) {
            state.input = Some(input);
        }
        for (control, selected) in state.layout.controls.iter().zip(&mut state.controls) {
            if let Some(option) = control.options.iter().position(matches) {
                *selected = Some(option);
            }
        }
    }

    fn write_once(&mut self, request: &WriteRequest) -> Result<bool, DdcError> {
        let policy = self.policy;
        let session = self
            .sessions
            .iter_mut()
            .find(|session| session.info.key == request.key)
            .ok_or_else(|| DdcError::new("monitor is not connected"))?;
        retry(policy, || {
            // Checked before every attempt: a write that was reported as
            // failed may have reached the monitor all the same, and a flip
            // must not be sent twice.
            if let Some(reached) = request.unless
                && session.device.get_vcp(request.code)?.reads_as(reached)
            {
                return Ok(false);
            }
            match request.source {
                Some(source) => session
                    .device
                    .set_vcp_from(source, request.code, request.value),
                None => session.device.set_vcp(request.code, request.value),
            }
            .map(|()| true)
        })
    }

    /// Monitors that answer over DDC/CI, in enumeration order. This is the
    /// order of the states returned by [`Engine::refresh`].
    pub fn sessions(&self) -> &[Session<B::Device>] {
        &self.sessions
    }

    pub fn session_mut(&mut self, index: usize) -> Option<&mut Session<B::Device>> {
        self.sessions.get_mut(index)
    }

    /// Monitors that are connected but do not answer over DDC/CI.
    pub fn unsupported(&self) -> &[MonitorInfo] {
        &self.unsupported
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::{self, Target};
    use crate::ddc::DdcErrorKind;
    use crate::fixtures::LG_CAPABILITIES;
    use crate::mock::{MockBackend, MockDdc, MockMonitor};
    use crate::state::Level;

    const POLICY: RetryPolicy = RetryPolicy::immediate(3);

    fn lg() -> MockMonitor {
        MockMonitor::default()
            .with_capabilities(LG_CAPABILITIES)
            .with_value(0x10, 35, 100)
            .with_value(0x62, 25, 100)
            .with_value(0x8D, 2, 100)
            .with_value(0x60, 0x10, 18)
    }

    fn engine_with(
        monitors: Vec<(&str, &str, MockMonitor)>,
    ) -> (Engine<MockBackend>, Vec<MockDdc>) {
        let mut backend = MockBackend::default();
        let handles = monitors
            .into_iter()
            .map(|(key, id, monitor)| backend.add(key, id, monitor))
            .collect();
        let mut engine = Engine::new(backend, Config::default())
            .with_retry_policy(POLICY)
            .with_probe_policy(POLICY);
        engine.rescan();
        (engine, handles)
    }

    fn write(key: &str, code: u8, value: u16) -> WriteRequest {
        WriteRequest {
            key: key.to_owned(),
            code,
            value,
            source: None,
            unless: None,
            resolution: None,
        }
    }

    #[test]
    fn monitors_without_ddc_are_listed_separately() {
        let (mut engine, _) = engine_with(vec![
            ("panel", "TMX1603", MockMonitor::default()),
            ("lg", "TST1234", lg()),
        ]);
        assert_eq!(engine.sessions().len(), 1);
        assert_eq!(engine.sessions()[0].info.key, "lg");
        assert_eq!(engine.unsupported().len(), 1);
        assert_eq!(engine.unsupported()[0].key, "panel");

        let states = engine.refresh();
        assert_eq!(states.len(), 1);
        assert_eq!(
            states[0].brightness,
            Some(Level {
                value: 35,
                max: 100
            })
        );
        assert_eq!(states[0].layout.inputs.len(), 4);
        assert_eq!(states[0].input, Some(3));
    }

    #[test]
    fn capabilities_are_requested_once_per_monitor() {
        let (mut engine, handles) = engine_with(vec![
            ("panel", "TMX1603", MockMonitor::default()),
            ("lg", "TST1234", lg()),
        ]);
        engine.rescan();
        engine.rescan();
        assert_eq!(handles[1].monitor().capability_requests, 1);
        // The panel never answered: three attempts on the first scan only.
        assert_eq!(handles[0].monitor().capability_requests, 3);
        assert_eq!(engine.backend_mut().enumerations, 3);
    }

    #[test]
    fn silent_monitor_is_probed_again_on_request() {
        let (mut engine, handles) = engine_with(vec![("lg", "TST1234", lg())]);
        assert_eq!(engine.sessions().len(), 1);

        let late = MockMonitor { dead: true, ..lg() };
        let late = engine.backend_mut().add("late", "DEL4321", late);
        engine.rescan();
        assert_eq!(engine.sessions().len(), 1);
        assert_eq!(engine.unsupported().len(), 1);

        late.monitor().dead = false;
        engine.rescan();
        assert_eq!(engine.sessions().len(), 1, "negative result is cached");

        assert!(engine.has_incomplete());
        engine.retry_incomplete();
        engine.rescan();
        assert_eq!(engine.sessions().len(), 2);
        assert!(engine.unsupported().is_empty());
        assert!(!engine.has_incomplete());
        assert_eq!(handles[0].monitor().capability_requests, 1);
    }

    #[test]
    fn guessed_capabilities_are_replaced_once_the_monitor_answers() {
        // The capabilities request collides with something three times.
        let (mut engine, handles) = engine_with(vec![(
            "lg",
            "TST1234",
            MockMonitor {
                capability_failures: 3,
                ..lg()
            },
        )]);
        assert!(engine.has_incomplete());
        assert!(!engine.sessions()[0].complete);
        let guessed = engine.refresh();
        assert_eq!(
            guessed[0].brightness,
            Some(Level {
                value: 35,
                max: 100
            })
        );
        assert!(
            guessed[0].layout.inputs.is_empty(),
            "inputs are unknown without capabilities"
        );

        // A plain rescan keeps the guess instead of asking again.
        engine.rescan();
        assert_eq!(handles[0].monitor().capability_requests, 3);

        engine.retry_incomplete();
        engine.rescan();
        assert!(!engine.has_incomplete());
        assert!(engine.sessions()[0].complete);
        assert_eq!(engine.refresh()[0].layout.inputs.len(), 4);
    }

    #[test]
    fn disconnected_monitor_disappears() {
        let (mut engine, _) = engine_with(vec![("a", "TST1234", lg()), ("b", "TST1234", lg())]);
        assert_eq!(engine.refresh().len(), 2);
        engine.backend_mut().monitors.remove(0);
        engine.rescan();
        let states = engine.refresh();
        assert_eq!(states.len(), 1);
        assert_eq!(states[0].key, "b");
    }

    #[test]
    fn open_questions_go_away_with_the_monitor() {
        let (mut engine, _) = engine_with(vec![
            ("panel", "TMX1603", MockMonitor::default()),
            (
                "flaky",
                "DEL4321",
                MockMonitor {
                    capability_failures: 3,
                    ..lg()
                },
            ),
            ("lg", "TST1234", lg()),
        ]);
        assert!(engine.has_silent() && engine.has_guessed() && engine.has_incomplete());

        engine.backend_mut().monitors.remove(0);
        engine.rescan();
        assert!(!engine.has_silent());
        assert!(engine.has_guessed());

        engine.backend_mut().monitors.remove(0);
        engine.rescan();
        assert!(!engine.has_guessed() && !engine.has_incomplete());
    }

    #[test]
    fn capabilities_survive_a_disconnect() {
        let (mut engine, handles) = engine_with(vec![("lg", "TST1234", lg())]);
        let monitor = engine.backend_mut().monitors.remove(0);
        engine.rescan();
        assert!(engine.sessions().is_empty());

        engine.backend_mut().monitors.push(monitor);
        engine.rescan();
        assert_eq!(engine.sessions().len(), 1);
        assert_eq!(handles[0].monitor().capability_requests, 1);
    }

    #[test]
    fn actions_reach_the_hardware() {
        let (mut engine, handles) = engine_with(vec![("lg", "TST1234", lg())]);
        let mut states = engine.refresh();

        let brightness = "brightness:+15".parse().expect("valid action");
        let input = "input:hdmi1".parse().expect("valid action");
        let mut writes = action::apply(&mut states, Target::All, &brightness);
        writes.extend(action::apply(&mut states, Target::All, &input));
        for request in &writes {
            engine.write(request).expect("write succeeds");
        }

        assert_eq!(handles[0].monitor().writes, [(0x10, 50), (0x60, 0x11)]);
        // What the interface assumed matches what the monitor now reports.
        assert_eq!(engine.refresh(), states);
    }

    #[test]
    fn transient_write_failure_is_retried() {
        let (mut engine, handles) = engine_with(vec![("lg", "TST1234", lg())]);
        handles[0].monitor().failures.insert(0x10, 2);
        engine
            .write(&write("lg", 0x10, 70))
            .expect("third attempt succeeds");
        assert_eq!(handles[0].monitor().writes, [(0x10, 70)]);
        assert_eq!(engine.backend_mut().enumerations, 1, "no rescan was needed");
    }

    #[test]
    fn stale_device_is_replaced_by_a_rescan() {
        let (mut engine, handles) = engine_with(vec![("lg", "TST1234", lg())]);
        // The handle the engine holds dies; the monitor reappears as a new device.
        handles[0].monitor().dead = true;
        let replacement = MockDdc::new(lg());
        engine.backend_mut().monitors[0].1 = replacement.clone();

        engine
            .write(&write("lg", 0x62, 40))
            .expect("write succeeds after the rescan");
        assert!(handles[0].monitor().writes.is_empty());
        assert_eq!(replacement.monitor().writes, [(0x62, 40)]);
        assert_eq!(engine.backend_mut().enumerations, 2);
        assert_eq!(
            replacement.monitor().capability_requests,
            0,
            "capabilities came from the cache"
        );
    }

    #[test]
    fn write_to_an_unreachable_monitor_fails() {
        let (mut engine, handles) = engine_with(vec![("lg", "TST1234", lg())]);
        handles[0].monitor().dead = true;
        assert!(engine.write(&write("lg", 0x10, 1)).is_err());
        assert_eq!(
            engine.write(&write("gone", 0x10, 1)),
            Err(DdcError::new("monitor is not connected"))
        );
    }

    #[test]
    fn new_configuration_changes_the_layout() {
        let (mut engine, _) = engine_with(vec![("lg", "TST1234", lg())]);
        assert_eq!(engine.refresh()[0].layout.name, "LG");

        let config = Config::parse(
            r#"
            [[monitor]]
            match = ["TST1234"]
            name = "Desk"
            [[monitor.input]]
            id = "laptop"
            value = 0x10
            "#,
        )
        .expect("valid configuration");
        engine.set_config(config);

        let states = engine.refresh();
        assert_eq!(states[0].layout.name, "Desk");
        assert_eq!(states[0].layout.inputs.len(), 1);
        assert_eq!(states[0].input, Some(0));
        // Still in force after the monitors are enumerated again.
        engine.rescan();
        assert_eq!(engine.refresh()[0].layout.name, "Desk");
    }

    #[test]
    fn write_with_a_source_address_takes_the_raw_path() {
        let (mut engine, handles) = engine_with(vec![("lg", "TST1234", lg())]);
        let request = WriteRequest {
            key: "lg".to_owned(),
            code: 0xF4,
            value: 0x90,
            source: Some(0x50),
            unless: None,
            resolution: None,
        };
        engine.write(&request).expect("write succeeds");
        assert_eq!(handles[0].monitor().alt_writes, [(0x50, 0xF4, 0x90)]);
        assert!(handles[0].monitor().writes.is_empty());
    }

    #[test]
    fn refusal_for_lack_of_rights_is_reported_at_once() {
        let (mut engine, handles) = engine_with(vec![("lg", "TST1234", lg())]);
        handles[0].monitor().alt_error = Some(DdcError::of_kind(
            DdcErrorKind::NeedsElevation,
            "administrators only",
        ));
        let request = WriteRequest {
            key: "lg".to_owned(),
            code: 0xF4,
            value: 0x90,
            source: Some(0x50),
            unless: None,
            resolution: None,
        };
        let error = engine.write(&request).expect_err("refused");
        assert_eq!(error.kind, DdcErrorKind::NeedsElevation);
        assert_eq!(
            engine.backend_mut().enumerations,
            1,
            "looking again would not help"
        );
    }

    #[test]
    fn known_monitor_gets_its_builtin_profile() {
        let (mut engine, handles) = engine_with(vec![("lg", "GSM77D4", lg())]);
        let mut states = engine.refresh();
        assert_eq!(states[0].layout.name, "LG 38WR85QC");
        assert_eq!(
            states[0]
                .input
                .map(|index| states[0].layout.inputs[index].id.as_str()),
            Some("usbc")
        );

        let action = "input:hdmi1".parse().expect("valid action");
        for request in action::apply(&mut states, Target::All, &action) {
            engine.write(&request).expect("write succeeds");
        }
        assert_eq!(handles[0].monitor().alt_writes, [(0x50, 0xF4, 0x90)]);
    }

    /// The USB upstream switch of the LG: it flips on any write and reads 1
    /// on USB-C, 0 on USB-B.
    fn lg_with_usb_switch() -> MockMonitor {
        lg().with_flip(0x55, 1, 0)
    }

    fn flip_unless(reached: u16) -> WriteRequest {
        WriteRequest {
            unless: Some(reached),
            ..write("lg", 0x55, 3)
        }
    }

    #[test]
    fn conditional_flip_is_sent_only_when_the_monitor_is_elsewhere() {
        let (mut engine, handles) = engine_with(vec![("lg", "TST1234", lg_with_usb_switch())]);

        assert_eq!(engine.write(&flip_unless(1)), Ok(false), "already there");
        assert!(handles[0].monitor().writes.is_empty());

        assert_eq!(engine.write(&flip_unless(0)), Ok(true), "flipped");
        assert_eq!(handles[0].monitor().writes, [(0x55, 3)]);
        assert_eq!(handles[0].monitor().values[&0x55].current, 0);

        // Asking for the same again must not flip it back.
        assert_eq!(engine.write(&flip_unless(0)), Ok(false), "already there");
        assert_eq!(handles[0].monitor().writes, [(0x55, 3)]);
        // An ordinary write is always sent.
        assert_eq!(engine.write(&write("lg", 0x10, 35)), Ok(true));
    }

    #[test]
    fn conditional_flip_is_not_sent_blindly() {
        let (mut engine, handles) = engine_with(vec![("lg", "TST1234", lg_with_usb_switch())]);
        // More failures than attempts, also after the monitor is looked up
        // again: the state stays unknown.
        handles[0].monitor().failures.insert(0x55, 100);
        engine
            .write(&flip_unless(0))
            .expect_err("the state cannot be read");
        assert!(handles[0].monitor().writes.is_empty());
    }

    #[test]
    fn conditional_flip_survives_a_failed_read() {
        let (mut engine, handles) = engine_with(vec![("lg", "TST1234", lg_with_usb_switch())]);
        handles[0].monitor().failures.insert(0x55, 2);
        engine
            .write(&flip_unless(0))
            .expect("third attempt succeeds");
        assert_eq!(handles[0].monitor().writes, [(0x55, 3)]);
    }

    #[test]
    fn written_values_outlive_a_monitor_that_stops_answering() {
        let (mut engine, handles) = engine_with(vec![("lg", "GSM77D4", lg_with_usb_switch())]);
        let mut states = engine.refresh();
        assert_eq!(states[0].brightness.map(|level| level.value), Some(35));
        assert_eq!(states[0].controls[0], Some(1), "USB-C, as read");

        for action in ["brightness:80", "mute:on", "control:usb:usbb"] {
            let action = action.parse().expect("valid action");
            for request in action::apply(&mut states, Target::All, &action) {
                engine.write(&request).expect("write succeeds");
            }
        }
        // Busy with switching its USB port, the monitor answers nothing.
        handles[0].monitor().dead = true;
        let states = engine.refresh();
        assert!(!states[0].online);
        assert_eq!(states[0].brightness.map(|level| level.value), Some(80));
        assert_eq!(states[0].muted, Some(true));
        assert_eq!(states[0].controls[0], Some(0), "USB-B, as written");
    }

    #[test]
    fn picture_gets_the_size_that_goes_with_the_part_of_the_screen() {
        use crate::resolution::Resolution;
        let mut monitor = lg_with_usb_switch().with_value(0xD7, 1, 255);
        // What Windows offers once the size for half the screen was added.
        monitor.offered = vec![Resolution::new(3840, 1600), Resolution::new(1920, 1600)];
        let (mut engine, handles) = engine_with(vec![("lg", "GSM77D4", monitor)]);
        let mut states = engine.refresh();
        let mut choose = |option: &str| {
            let action = format!("control:pbp:{option}")
                .parse()
                .expect("valid action");
            for request in action::apply(&mut states, Target::All, &action) {
                engine.write(&request).expect("write succeeds");
            }
        };

        choose("half");
        // For two thirds the monitor wants the whole picture again.
        choose("wide");
        choose("off");
        assert_eq!(
            handles[0].monitor().writes,
            [(0xD7, 5), (0xD7, 3), (0xD7, 1)]
        );
        assert_eq!(
            handles[0].monitor().resolutions,
            [
                Resolution::new(1920, 1600),
                Resolution::new(3840, 1600),
                Resolution::new(3840, 1600)
            ]
        );

        // Without that size on offer the split is made all the same, and the
        // picture stays as it is.
        handles[0].monitor().offered = vec![Resolution::new(3840, 1600)];
        handles[0].monitor().resolutions.clear();
        choose("half");
        assert_eq!(handles[0].monitor().writes.last(), Some(&(0xD7, 5)));
        assert!(handles[0].monitor().resolutions.is_empty());
    }

    #[test]
    fn builtin_profile_splits_the_screen_of_the_lg() {
        let monitor = lg_with_usb_switch().with_value(0xD7, 1, 255);
        let (mut engine, handles) = engine_with(vec![("lg", "GSM77D4", monitor)]);
        let mut states = engine.refresh();
        let selected = |states: &[MonitorState]| {
            let pbp = &states[0].layout.controls[1];
            states[0].controls[1].map(|index| pbp.options[index].id.clone())
        };
        assert_eq!(selected(&states).as_deref(), Some("off"));

        let halves = "control:pbp:half".parse().expect("valid action");
        for request in action::apply(&mut states, Target::All, &halves) {
            engine.write(&request).expect("write succeeds");
        }
        assert_eq!(handles[0].monitor().writes, [(0xD7, 5)]);
        assert_eq!(selected(&engine.refresh()).as_deref(), Some("half"));
    }

    #[test]
    fn builtin_profile_switches_the_usb_port_of_the_lg() {
        let (mut engine, handles) = engine_with(vec![("lg", "GSM77D4", lg_with_usb_switch())]);
        let mut states = engine.refresh();
        let usb = &states[0].layout.controls[0];
        assert_eq!(
            states[0].controls[0].map(|index| usb.options[index].id.as_str()),
            Some("usbc")
        );

        let to_usb_b = "control:usb:usbb".parse().expect("valid action");
        for request in action::apply(&mut states, Target::All, &to_usb_b) {
            engine.write(&request).expect("write succeeds");
        }
        // Chosen twice, flipped once.
        for request in action::apply(&mut states, Target::All, &to_usb_b) {
            engine.write(&request).expect("write succeeds");
        }
        assert_eq!(handles[0].monitor().writes, [(0x55, 3)]);

        let states = engine.refresh();
        let usb = &states[0].layout.controls[0];
        assert_eq!(
            states[0].controls[0].map(|index| usb.options[index].id.as_str()),
            Some("usbb")
        );
    }
}
