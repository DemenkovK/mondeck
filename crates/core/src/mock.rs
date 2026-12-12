//! In-memory monitors for tests of this crate and of the crates built on it.

use std::cell::{RefCell, RefMut};
use std::collections::BTreeMap;
use std::rc::Rc;

use crate::ddc::{Ddc, DdcError};
use crate::engine::Backend;
use crate::monitor::MonitorInfo;
use crate::resolution::Resolution;
use crate::vcp::VcpValue;

/// The simulated hardware behind a [`MockDdc`].
#[derive(Debug, Default)]
pub struct MockMonitor {
    /// Capabilities string; `None` makes the request fail.
    pub capabilities: Option<String>,
    /// Number of upcoming capabilities requests that fail.
    pub capability_failures: u32,
    pub capability_requests: u32,
    pub values: BTreeMap<u8, VcpValue>,
    /// Codes that ignore the value written to them and switch between these
    /// two values on every write.
    pub flips: BTreeMap<u8, (u16, u16)>,
    /// Number of upcoming requests that fail, per VCP code.
    pub failures: BTreeMap<u8, u32>,
    /// Makes every request fail, like a monitor switched to another input.
    pub dead: bool,
    /// Codes of all read requests, including failed ones.
    pub reads: Vec<u8>,
    /// Successful writes, in order.
    pub writes: Vec<(u8, u16)>,
    /// Successful writes from another source address: source, code, value.
    pub alt_writes: Vec<(u8, u8, u16)>,
    /// What a write from another source address fails with, if set.
    pub alt_error: Option<DdcError>,
    /// The picture sizes the computer is offered for this monitor.
    pub offered: Vec<Resolution>,
    /// The sizes the picture was given, in order.
    pub resolutions: Vec<Resolution>,
}

impl MockMonitor {
    pub fn with_capabilities(mut self, capabilities: &str) -> Self {
        self.capabilities = Some(capabilities.to_owned());
        self
    }

    pub fn with_value(mut self, code: u8, current: u16, maximum: u16) -> Self {
        self.values.insert(code, VcpValue::new(current, maximum));
        self
    }

    /// A feature that reads `current` and flips to `other` and back on any
    /// write.
    pub fn with_flip(mut self, code: u8, current: u16, other: u16) -> Self {
        self.values.insert(code, VcpValue::new(current, 1));
        self.flips.insert(code, (current, other));
        self
    }

    fn check(&mut self, code: u8) -> Result<(), DdcError> {
        if self.dead {
            return Err(DdcError::new("monitor does not answer"));
        }
        if let Some(remaining) = self.failures.get_mut(&code)
            && *remaining > 0
        {
            *remaining -= 1;
            return Err(DdcError::new("transient failure"));
        }
        Ok(())
    }
}

/// A handle to a [`MockMonitor`]. Clones share the monitor, so a test can
/// keep one handle and inspect what the code under test did with another.
#[derive(Debug, Clone, Default)]
pub struct MockDdc(Rc<RefCell<MockMonitor>>);

impl MockDdc {
    pub fn new(monitor: MockMonitor) -> Self {
        Self(Rc::new(RefCell::new(monitor)))
    }

    pub fn monitor(&self) -> RefMut<'_, MockMonitor> {
        self.0.borrow_mut()
    }
}

impl Ddc for MockDdc {
    fn capabilities(&mut self) -> Result<String, DdcError> {
        let mut monitor = self.monitor();
        monitor.capability_requests += 1;
        if monitor.dead {
            return Err(DdcError::new("monitor does not answer"));
        }
        if monitor.capability_failures > 0 {
            monitor.capability_failures -= 1;
            return Err(DdcError::new("transient failure"));
        }
        monitor
            .capabilities
            .clone()
            .ok_or_else(|| DdcError::new("no capabilities string"))
    }

    fn get_vcp(&mut self, code: u8) -> Result<VcpValue, DdcError> {
        let mut monitor = self.monitor();
        monitor.reads.push(code);
        monitor.check(code)?;
        monitor
            .values
            .get(&code)
            .copied()
            .ok_or_else(|| DdcError::new("unsupported VCP code"))
    }

    fn set_vcp(&mut self, code: u8, value: u16) -> Result<(), DdcError> {
        let mut monitor = self.monitor();
        monitor.check(code)?;
        monitor.writes.push((code, value));
        let before = monitor.values.get(&code).copied();
        let maximum = before.map_or(0, |reply| reply.maximum);
        let after = match monitor.flips.get(&code) {
            Some(&(first, second)) if before.map(|reply| reply.current) == Some(first) => second,
            Some(&(first, _)) => first,
            None => value,
        };
        monitor.values.insert(code, VcpValue::new(after, maximum));
        Ok(())
    }

    fn set_vcp_from(&mut self, source: u8, code: u8, value: u16) -> Result<(), DdcError> {
        let mut monitor = self.monitor();
        if let Some(error) = monitor.alt_error.clone() {
            return Err(error);
        }
        monitor.check(code)?;
        monitor.alt_writes.push((source, code, value));
        Ok(())
    }

    fn set_resolution(&mut self, resolution: Resolution) -> Result<bool, DdcError> {
        let mut monitor = self.monitor();
        let offered = monitor.offered.contains(&resolution);
        if offered {
            monitor.resolutions.push(resolution);
        }
        Ok(offered)
    }
}

/// A set of monitors that can be changed between enumerations.
#[derive(Debug, Default)]
pub struct MockBackend {
    pub monitors: Vec<(MonitorInfo, MockDdc)>,
    pub enumerations: u32,
}

impl MockBackend {
    /// Adds a monitor identified by `key` and returns a handle to it.
    pub fn add(&mut self, key: &str, hardware_id: &str, monitor: MockMonitor) -> MockDdc {
        let info = MonitorInfo {
            key: key.to_owned(),
            hardware_id: Some(hardware_id.to_owned()),
            name: Some(key.to_uppercase()),
            ..MonitorInfo::default()
        };
        let device = MockDdc::new(monitor);
        self.monitors.push((info, device.clone()));
        device
    }
}

impl Backend for MockBackend {
    type Device = MockDdc;

    fn enumerate(&mut self) -> Vec<(MonitorInfo, MockDdc)> {
        self.enumerations += 1;
        self.monitors.clone()
    }
}
