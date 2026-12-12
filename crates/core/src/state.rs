//! Current values of a monitor's controls, and how to read them.

use std::collections::BTreeMap;

use crate::caps::Capabilities;
use crate::ddc::{Ddc, RetryPolicy, retry};
use crate::layout::{Choice, MonitorLayout};
use crate::vcp::{self, VcpValue};

/// A continuous setting such as brightness.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Level {
    pub value: u16,
    pub max: u16,
}

impl Level {
    /// Range assumed when the monitor does not report one.
    pub const DEFAULT_MAX: u16 = 100;

    fn from_vcp(reply: VcpValue) -> Self {
        let max = if reply.maximum == 0 {
            Self::DEFAULT_MAX
        } else {
            reply.maximum
        };
        Self {
            value: reply.current.min(max),
            max,
        }
    }
}

/// Everything the interface shows for one monitor. A field is `None` when the
/// monitor does not have the feature or did not answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorState {
    /// [`crate::monitor::MonitorInfo::key`] of the monitor.
    pub key: String,
    pub layout: MonitorLayout,
    /// False when none of the requests of the last read was answered.
    pub online: bool,
    pub brightness: Option<Level>,
    pub volume: Option<Level>,
    pub muted: Option<bool>,
    /// Index into [`MonitorLayout::inputs`].
    pub input: Option<usize>,
    /// Selected option of each of [`MonitorLayout::controls`].
    pub controls: Vec<Option<usize>>,
}

/// What a monitor said about itself when it was probed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Probe {
    /// The monitor sent its capabilities string.
    Complete(Capabilities),
    /// The capabilities request failed, but the monitor answered for the
    /// codes listed here. Its inputs are unknown. This happens for a few
    /// monitors always, and for any monitor when the request collides with
    /// other DDC traffic, so it is worth probing again later.
    Partial(Capabilities),
    /// Nothing answered: the monitor has no DDC/CI, as built-in laptop
    /// panels do not, or it is not ready yet.
    Silent,
}

impl Probe {
    pub fn capabilities(&self) -> Option<&Capabilities> {
        match self {
            Probe::Complete(capabilities) | Probe::Partial(capabilities) => Some(capabilities),
            Probe::Silent => None,
        }
    }

    pub fn is_complete(&self) -> bool {
        matches!(self, Probe::Complete(_))
    }
}

/// Finds out what a monitor supports. The capabilities request is slow and
/// the one most likely to fail, so it gets its own, more patient policy.
pub fn probe<D: Ddc + ?Sized>(
    device: &mut D,
    capabilities_policy: RetryPolicy,
    policy: RetryPolicy,
) -> Probe {
    if let Ok(raw) = retry(capabilities_policy, || device.capabilities()) {
        let capabilities = Capabilities::parse(&raw);
        if !capabilities.is_empty() {
            return Probe::Complete(capabilities);
        }
    }

    let mut capabilities = Capabilities::default();
    for code in [vcp::BRIGHTNESS, vcp::VOLUME, vcp::MUTE, vcp::INPUT_SOURCE] {
        if retry(policy, || device.get_vcp(code)).is_ok() {
            capabilities.vcp.insert(code, Vec::new());
        }
    }
    if capabilities.is_empty() {
        Probe::Silent
    } else {
        Probe::Partial(capabilities)
    }
}

/// Reads the current value of every control in the layout. Values the
/// monitor does not answer for are taken from `previous`, if that state
/// describes the same layout.
pub fn read_state<D: Ddc + ?Sized>(
    device: &mut D,
    key: &str,
    layout: &MonitorLayout,
    previous: Option<&MonitorState>,
    policy: RetryPolicy,
) -> MonitorState {
    let previous = previous.filter(|state| state.layout == *layout);
    let mut reader = Reader {
        device,
        policy,
        replies: BTreeMap::new(),
    };

    let brightness = layout
        .brightness
        .then(|| reader.get(vcp::BRIGHTNESS).map(Level::from_vcp))
        .flatten()
        .or_else(|| previous.and_then(|state| state.brightness));
    let volume = layout
        .volume
        .then(|| reader.get(vcp::VOLUME).map(Level::from_vcp))
        .flatten()
        .or_else(|| previous.and_then(|state| state.volume));
    let muted = layout
        .mute
        .then(|| {
            reader
                .get(vcp::MUTE)
                .map(|reply| reply.low_byte() == vcp::MUTE_ON)
        })
        .flatten()
        .or_else(|| previous.and_then(|state| state.muted));
    let input = layout
        .own_input
        .or_else(|| reader.selected(&layout.inputs))
        .or_else(|| previous.and_then(|state| state.input));
    let controls = layout
        .controls
        .iter()
        .enumerate()
        .map(|(index, control)| {
            reader
                .selected(&control.options)
                .or_else(|| previous.and_then(|state| state.controls.get(index).copied().flatten()))
        })
        .collect();

    let answered = reader
        .replies
        .values()
        .filter(|reply| reply.is_some())
        .count();
    MonitorState {
        key: key.to_owned(),
        layout: layout.clone(),
        online: reader.replies.is_empty() || answered > 0,
        brightness,
        volume,
        muted,
        input,
        controls,
    }
}

/// Reads each VCP code at most once per [`read_state`] call.
struct Reader<'a, D: Ddc + ?Sized> {
    device: &'a mut D,
    policy: RetryPolicy,
    replies: BTreeMap<u8, Option<VcpValue>>,
}

impl<D: Ddc + ?Sized> Reader<'_, D> {
    fn get(&mut self, code: u8) -> Option<VcpValue> {
        if let Some(reply) = self.replies.get(&code) {
            return *reply;
        }
        let reply = retry(self.policy, || self.device.get_vcp(code)).ok();
        self.replies.insert(code, reply);
        reply
    }

    /// Index of the choice whose value the monitor currently reports.
    /// Choices sent from another source address cannot be read back.
    fn selected(&mut self, choices: &[Choice]) -> Option<usize> {
        choices.iter().position(|choice| {
            choice.source.is_none()
                && self.get(choice.code).is_some_and(|reply| {
                    // Monitors put noise in the high byte of single-byte values.
                    reply.current == choice.value
                        || (choice.value <= 0xFF && reply.low_byte() == choice.value)
                })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::LG_CAPABILITIES;
    use crate::layout::{Control, resolve};
    use crate::mock::{MockDdc, MockMonitor};
    use crate::monitor::MonitorInfo;

    const POLICY: RetryPolicy = RetryPolicy::immediate(3);

    fn lg_device() -> MockDdc {
        MockDdc::new(
            MockMonitor::default()
                .with_capabilities(LG_CAPABILITIES)
                .with_value(0x10, 35, 100)
                .with_value(0x62, 25, 100)
                .with_value(0x8D, 2, 100)
                .with_value(0x60, 0x0F, 18),
        )
    }

    fn lg_layout() -> MonitorLayout {
        resolve(
            &MonitorInfo::default(),
            &Capabilities::parse(LG_CAPABILITIES),
            None,
        )
    }

    #[test]
    fn probe_parses_the_capabilities_string() {
        let mut device = lg_device();
        let Probe::Complete(capabilities) = probe(&mut device, POLICY, POLICY) else {
            panic!("the capabilities string was available");
        };
        assert_eq!(capabilities.model.as_deref(), Some("WK95U"));
        assert_eq!(device.monitor().capability_requests, 1);
    }

    #[test]
    fn probe_retries_a_flaky_capabilities_request() {
        let mut device = lg_device();
        device.monitor().capability_failures = 2;
        assert!(probe(&mut device, POLICY, POLICY).is_complete());
        assert_eq!(device.monitor().capability_requests, 3);
    }

    #[test]
    fn probe_falls_back_to_asking_for_single_features() {
        let mut device = MockDdc::new(
            MockMonitor::default()
                .with_value(0x10, 50, 100)
                .with_value(0x60, 0x11, 0),
        );
        let Probe::Partial(capabilities) = probe(&mut device, POLICY, POLICY) else {
            panic!("only single features answer");
        };
        assert!(capabilities.supports(0x10));
        assert!(capabilities.supports(0x60));
        assert!(!capabilities.supports(0x62));
        assert!(capabilities.values(0x60).is_empty());
    }

    #[test]
    fn probe_gives_the_capabilities_request_its_own_patience() {
        let mut device = lg_device();
        device.monitor().capability_failures = 4;
        // Three attempts are not enough, five are.
        assert!(!probe(&mut device, RetryPolicy::immediate(3), POLICY).is_complete());
        device.monitor().capability_failures = 4;
        assert!(probe(&mut device, RetryPolicy::immediate(5), POLICY).is_complete());
    }

    #[test]
    fn fallback_probing_retries_single_features() {
        let mut device = MockDdc::new(MockMonitor::default().with_value(0x10, 50, 100));
        device.monitor().failures.insert(0x10, 2);
        let probed = probe(&mut device, POLICY, POLICY);
        assert!(
            probed
                .capabilities()
                .is_some_and(|capabilities| capabilities.supports(0x10))
        );
        assert!(!probed.is_complete());
    }

    #[test]
    fn probe_reports_a_monitor_without_ddc() {
        let mut device = MockDdc::new(MockMonitor::default());
        assert_eq!(probe(&mut device, POLICY, POLICY), Probe::Silent);
        assert_eq!(Probe::Silent.capabilities(), None);
    }

    #[test]
    fn state_is_read_from_the_monitor() {
        let mut device = lg_device();
        let state = read_state(&mut device, "lg", &lg_layout(), None, POLICY);
        assert_eq!(state.key, "lg");
        assert!(state.online);
        assert_eq!(
            state.brightness,
            Some(Level {
                value: 35,
                max: 100
            })
        );
        assert_eq!(
            state.volume,
            Some(Level {
                value: 25,
                max: 100
            })
        );
        assert_eq!(state.muted, Some(false));
        // 0x0F is the third input the monitor lists: DP 1.
        assert_eq!(state.input, Some(2));
        assert!(state.controls.is_empty());
    }

    #[test]
    fn muted_monitor_is_reported_as_muted() {
        let mut device = lg_device();
        device.monitor().values.insert(0x8D, VcpValue::new(1, 100));
        let state = read_state(&mut device, "lg", &lg_layout(), None, POLICY);
        assert_eq!(state.muted, Some(true));
    }

    #[test]
    fn missing_maximum_defaults_to_one_hundred() {
        let mut device = lg_device();
        device.monitor().values.insert(0x10, VcpValue::new(250, 0));
        let state = read_state(&mut device, "lg", &lg_layout(), None, POLICY);
        assert_eq!(
            state.brightness,
            Some(Level {
                value: 100,
                max: 100
            })
        );
    }

    #[test]
    fn noise_in_the_high_byte_of_the_input_is_ignored() {
        let mut device = lg_device();
        device
            .monitor()
            .values
            .insert(0x60, VcpValue::new(0x3311, 18));
        let state = read_state(&mut device, "lg", &lg_layout(), None, POLICY);
        assert_eq!(state.input, Some(0));
    }

    #[test]
    fn unlisted_input_value_selects_nothing() {
        let mut device = lg_device();
        device
            .monitor()
            .values
            .insert(0x60, VcpValue::new(0x1B, 18));
        let state = read_state(&mut device, "lg", &lg_layout(), None, POLICY);
        assert_eq!(state.input, None);
    }

    #[test]
    fn transient_failures_are_retried() {
        let mut device = lg_device();
        device.monitor().failures.insert(0x10, 2);
        let state = read_state(&mut device, "lg", &lg_layout(), None, POLICY);
        assert_eq!(
            state.brightness,
            Some(Level {
                value: 35,
                max: 100
            })
        );
    }

    #[test]
    fn unanswered_values_come_from_the_previous_state() {
        let mut device = lg_device();
        let layout = lg_layout();
        let before = read_state(&mut device, "lg", &layout, None, POLICY);

        device.monitor().failures.insert(0x10, u32::MAX);
        device.monitor().values.insert(0x62, VcpValue::new(40, 100));
        let after = read_state(&mut device, "lg", &layout, Some(&before), POLICY);
        assert!(after.online);
        assert_eq!(after.brightness, before.brightness);
        assert_eq!(
            after.volume,
            Some(Level {
                value: 40,
                max: 100
            })
        );
    }

    #[test]
    fn silent_monitor_is_offline_but_keeps_its_last_values() {
        let mut device = lg_device();
        let layout = lg_layout();
        let before = read_state(&mut device, "lg", &layout, None, POLICY);

        device.monitor().dead = true;
        let after = read_state(&mut device, "lg", &layout, Some(&before), POLICY);
        assert!(!after.online);
        assert_eq!(after.brightness, before.brightness);
        assert_eq!(after.input, before.input);

        let fresh = read_state(&mut device, "lg", &layout, None, POLICY);
        assert!(!fresh.online);
        assert_eq!(fresh.brightness, None);
        assert_eq!(fresh.input, None);
    }

    #[test]
    fn previous_state_of_another_layout_is_not_reused() {
        let mut device = lg_device();
        let layout = lg_layout();
        let mut before = read_state(&mut device, "lg", &layout, None, POLICY);
        before.layout.name = "something else".to_owned();

        device.monitor().dead = true;
        let after = read_state(&mut device, "lg", &layout, Some(&before), POLICY);
        assert_eq!(after.brightness, None);
    }

    #[test]
    fn custom_controls_are_read_once_per_code() {
        let choice = |id: &str, code: u8, value: u16| Choice {
            id: id.to_owned(),
            label: id.to_owned(),
            code,
            value,
            source: None,
        };
        let layout = MonitorLayout {
            name: "test".to_owned(),
            controls: vec![
                Control {
                    id: "usb".to_owned(),
                    label: "USB".to_owned(),
                    options: vec![choice("c", 0xE7, 1), choice("b", 0xE7, 0xFF02)],
                },
                Control {
                    id: "mode".to_owned(),
                    label: "Mode".to_owned(),
                    options: vec![choice("a", 0xF5, 1), choice("b", 0xF5, 2)],
                },
            ],
            ..MonitorLayout::default()
        };
        let mut device = MockDdc::new(
            MockMonitor::default()
                .with_value(0xE7, 0xFF02, 0xFFFF)
                .with_value(0xF5, 7, 0xFF),
        );
        let state = read_state(&mut device, "m", &layout, None, POLICY);
        assert_eq!(state.controls, [Some(1), None]);
        assert_eq!(device.monitor().reads, [0xE7, 0xF5]);
    }

    #[test]
    fn layout_without_controls_counts_as_online() {
        let mut device = MockDdc::new(MockMonitor::default());
        let state = read_state(&mut device, "m", &MonitorLayout::default(), None, POLICY);
        assert!(state.online);
    }

    #[test]
    fn own_input_is_reported_without_asking_the_monitor() {
        let mut device = lg_device();
        let mut layout = lg_layout();
        layout.own_input = Some(3);
        let state = read_state(&mut device, "lg", &layout, None, POLICY);
        // The monitor says 0x0F, the third input; the profile knows better.
        assert_eq!(state.input, Some(3));
        assert!(!device.monitor().reads.contains(&0x60));
    }

    #[test]
    fn choices_sent_from_another_address_are_not_read_back() {
        let mut device = lg_device();
        let mut layout = lg_layout();
        for input in &mut layout.inputs {
            input.source = Some(0x50);
        }
        let state = read_state(&mut device, "lg", &layout, None, POLICY);
        assert_eq!(state.input, None);
        assert!(!device.monitor().reads.contains(&0x60));
    }
}
