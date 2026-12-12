//! The command loop of the tray application's DDC thread.
//!
//! The interface never talks to a monitor itself: a DDC request blocks for
//! tens of milliseconds, and a capabilities request for seconds. It sends
//! [`Command`]s to this loop instead and hears back through [`Event`]s.

use std::sync::mpsc::Receiver;

use crate::action::WriteRequest;
use crate::config::Config;
use crate::ddc::DdcError;
use crate::engine::{Backend, Engine};
use crate::queue::WriteQueue;
use crate::state::MonitorState;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Read the state of every monitor and report it.
    Refresh {
        /// Passed back in [`Event::States`], so that the requester can tell
        /// whether the answer is still current.
        generation: u64,
        /// Enumerate the monitors again first.
        rescan: bool,
        /// Also probe again the monitors that did not send their
        /// capabilities. Slow when one of them still does not answer.
        reprobe: bool,
    },
    Write(WriteRequest),
    Configure(Config),
    /// Leave the loop without finishing pending work.
    Stop,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    States {
        generation: u64,
        states: Vec<MonitorState>,
        /// Some monitor runs on guessed capabilities, because it did not send
        /// its own. Worth a [`Command::Refresh`] with `reprobe` soon.
        guessed: bool,
        /// Some monitor did not answer at all. It may have no DDC/CI, or it
        /// was not ready.
        silent: bool,
    },
    WriteFailed {
        request: WriteRequest,
        error: DdcError,
    },
}

/// Runs until [`Command::Stop`] arrives or every sender is gone; in the
/// second case pending work is finished first.
///
/// Commands that pile up while the loop is busy are taken together: writes
/// are coalesced per monitor and code, refresh requests are merged into one,
/// and the writes go out before the refresh, so that the reported state
/// includes them.
pub fn run<B: Backend>(
    mut engine: Engine<B>,
    commands: Receiver<Command>,
    mut notify: impl FnMut(Event),
) {
    let mut writes = WriteQueue::new();
    let mut refresh: Option<Refresh> = None;
    let mut scanned = false;

    loop {
        // Wait only when there is nothing left to do.
        let first = if writes.is_empty() && refresh.is_none() {
            match commands.recv() {
                Ok(command) => Some(command),
                Err(_) => return,
            }
        } else {
            None
        };

        for command in first.into_iter().chain(commands.try_iter()) {
            match command {
                Command::Write(request) => writes.push(request),
                Command::Refresh {
                    generation,
                    rescan,
                    reprobe,
                } => {
                    let pending = refresh.get_or_insert(Refresh::default());
                    pending.generation = generation;
                    pending.rescan |= rescan;
                    pending.reprobe |= reprobe;
                }
                Command::Configure(config) => engine.set_config(config),
                Command::Stop => return,
            }
        }

        if let Some(request) = writes.pop() {
            if let Err(error) = engine.write(&request) {
                notify(Event::WriteFailed { request, error });
            }
            // Look for newer commands before the next write.
            continue;
        }

        if let Some(request) = refresh.take() {
            if request.reprobe {
                engine.retry_incomplete();
            }
            if request.rescan || request.reprobe || !scanned {
                engine.rescan();
                scanned = true;
            }
            let states = engine.refresh();
            notify(Event::States {
                generation: request.generation,
                states,
                guessed: engine.has_guessed(),
                silent: engine.has_silent(),
            });
        }
    }
}

#[derive(Default)]
struct Refresh {
    generation: u64,
    rescan: bool,
    reprobe: bool,
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;
    use crate::ddc::RetryPolicy;
    use crate::fixtures::LG_CAPABILITIES;
    use crate::mock::{MockBackend, MockDdc, MockMonitor};
    use crate::state::Level;

    fn lg() -> MockMonitor {
        MockMonitor::default()
            .with_capabilities(LG_CAPABILITIES)
            .with_value(0x10, 35, 100)
            .with_value(0x62, 25, 100)
            .with_value(0x8D, 2, 100)
            .with_value(0x60, 0x10, 18)
    }

    fn engine(monitor: MockMonitor) -> (Engine<MockBackend>, MockDdc) {
        let mut backend = MockBackend::default();
        let handle = backend.add("lg", "TST1234", monitor);
        let policy = RetryPolicy::immediate(3);
        let engine = Engine::new(backend, Config::default())
            .with_retry_policy(policy)
            .with_probe_policy(policy);
        (engine, handle)
    }

    /// Runs the loop over the commands, as if they had all arrived while it
    /// was busy, and returns what it reported.
    fn run_all(engine: Engine<MockBackend>, commands: Vec<Command>) -> Vec<Event> {
        let (sender, receiver) = mpsc::channel();
        for command in commands {
            sender.send(command).expect("receiver is alive");
        }
        drop(sender);
        let mut events = Vec::new();
        run(engine, receiver, |event| events.push(event));
        events
    }

    fn write(code: u8, value: u16) -> Command {
        Command::Write(WriteRequest {
            key: "lg".to_owned(),
            code,
            value,
            source: None,
            unless: None,
            resolution: None,
        })
    }

    fn refresh(generation: u64) -> Command {
        Command::Refresh {
            generation,
            rescan: false,
            reprobe: false,
        }
    }

    fn states(event: &Event) -> &[MonitorState] {
        match event {
            Event::States { states, .. } => states,
            other => panic!("expected states, got {other:?}"),
        }
    }

    #[test]
    fn first_refresh_finds_the_monitors() {
        let (engine, _) = engine(lg());
        let events = run_all(engine, vec![refresh(7)]);
        assert_eq!(events.len(), 1);
        assert!(matches!(
            events[0],
            Event::States {
                generation: 7,
                guessed: false,
                silent: false,
                ..
            }
        ));
        assert_eq!(
            states(&events[0])[0].brightness,
            Some(Level {
                value: 35,
                max: 100
            })
        );
    }

    #[test]
    fn slider_storm_becomes_one_write() {
        let (engine, handle) = engine(lg());
        let mut commands = vec![refresh(0)];
        commands.extend((0..=60).map(|value| write(0x10, value)));
        run_all(engine, commands);
        assert_eq!(handle.monitor().writes, [(0x10, 60)]);
    }

    #[test]
    fn writes_go_out_before_the_refresh_they_arrived_with() {
        let (engine, handle) = engine(lg());
        let events = run_all(engine, vec![refresh(1), write(0x10, 80), write(0x62, 10)]);
        assert_eq!(handle.monitor().writes, [(0x10, 80), (0x62, 10)]);
        assert_eq!(events.len(), 1);
        let state = &states(&events[0])[0];
        assert_eq!(
            state.brightness,
            Some(Level {
                value: 80,
                max: 100
            })
        );
        assert_eq!(
            state.volume,
            Some(Level {
                value: 10,
                max: 100
            })
        );
    }

    #[test]
    fn refresh_requests_are_merged_into_the_latest() {
        let (mut engine, _) = engine(lg());
        engine.rescan();
        let events = run_all(
            engine,
            vec![
                refresh(1),
                Command::Refresh {
                    generation: 2,
                    rescan: true,
                    reprobe: false,
                },
                refresh(3),
            ],
        );
        assert_eq!(events.len(), 1);
        assert!(matches!(events[0], Event::States { generation: 3, .. }));
    }

    #[test]
    fn failed_write_is_reported() {
        let (engine, handle) = engine(lg());
        handle.monitor().dead = true;
        let events = run_all(engine, vec![write(0x10, 50)]);
        assert_eq!(events.len(), 1);
        match &events[0] {
            Event::WriteFailed { request, error } => {
                assert_eq!((request.code, request.value), (0x10, 50));
                assert!(!error.message.is_empty());
            }
            other => panic!("expected a failed write, got {other:?}"),
        }
    }

    #[test]
    fn stop_drops_pending_work() {
        let (engine, handle) = engine(lg());
        let events = run_all(
            engine,
            vec![write(0x10, 50), refresh(1), Command::Stop, write(0x10, 60)],
        );
        assert!(events.is_empty());
        assert!(handle.monitor().writes.is_empty());
    }

    #[test]
    fn new_configuration_shows_in_the_next_states() {
        let (engine, _) = engine(lg());
        let config = Config::parse("[[monitor]]\nmatch = [\"TST1234\"]\nname = \"Desk\"\n")
            .expect("valid configuration");
        let events = run_all(engine, vec![refresh(1), Command::Configure(config)]);
        assert_eq!(states(&events[0])[0].layout.name, "Desk");
    }

    #[test]
    fn reprobe_completes_a_monitor_that_was_guessed() {
        let (mut engine, handle) = engine(MockMonitor {
            capability_failures: 3,
            ..lg()
        });
        engine.rescan();
        assert!(engine.has_incomplete());

        let (sender, receiver) = mpsc::channel();
        sender.send(refresh(1)).expect("receiver is alive");
        sender
            .send(Command::Refresh {
                generation: 2,
                rescan: false,
                reprobe: true,
            })
            .expect("receiver is alive");
        drop(sender);
        let mut events = Vec::new();
        run(engine, receiver, |event| events.push(event));

        assert_eq!(events.len(), 1);
        assert!(matches!(
            events[0],
            Event::States {
                generation: 2,
                guessed: false,
                ..
            }
        ));
        assert_eq!(states(&events[0])[0].layout.inputs.len(), 4);
        assert_eq!(handle.monitor().capability_requests, 4);
    }

    #[test]
    fn plain_refresh_reports_incomplete_monitors_without_probing_again() {
        let (mut engine, handle) = engine(MockMonitor {
            capability_failures: 3,
            ..lg()
        });
        engine.rescan();
        let events = run_all(
            engine,
            vec![Command::Refresh {
                generation: 1,
                rescan: true,
                reprobe: false,
            }],
        );
        assert!(matches!(
            events[0],
            Event::States {
                guessed: true,
                silent: false,
                ..
            }
        ));
        assert_eq!(handle.monitor().capability_requests, 3);
    }
}
