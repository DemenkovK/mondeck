//! The DDC/CI transport abstraction.

use crate::resolution::Resolution;
use std::time::Duration;

use crate::vcp::VcpValue;

/// I2C address of a display's DDC/CI interface, in its 8-bit write form.
pub const DISPLAY_ADDRESS: u8 = 0x6E;

/// Source address a host normally gives in DDC/CI messages.
pub const HOST_ADDRESS: u8 = 0x51;

/// Why a request failed, as far as it changes what to do next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DdcErrorKind {
    /// The usual kind. DDC is unreliable by nature, so trying again helps.
    Failed,
    /// The graphics driver only lets administrators do this. Trying again
    /// does not help; running elevated does.
    NeedsElevation,
    /// This connection has no way of doing it at all.
    Unsupported,
}

/// A failed DDC/CI request. Callers usually go through [`retry`] before
/// treating one of these as final.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct DdcError {
    pub kind: DdcErrorKind,
    pub message: String,
}

impl DdcError {
    pub fn new(message: impl Into<String>) -> Self {
        Self::of_kind(DdcErrorKind::Failed, message)
    }

    pub fn of_kind(kind: DdcErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    /// True when repeating the request cannot succeed.
    pub fn is_final(&self) -> bool {
        self.kind != DdcErrorKind::Failed
    }
}

/// One monitor reachable over DDC/CI.
pub trait Ddc {
    /// Requests the MCCS capabilities string. Slow: often more than a second.
    fn capabilities(&mut self) -> Result<String, DdcError>;
    fn get_vcp(&mut self, code: u8) -> Result<VcpValue, DdcError>;
    fn set_vcp(&mut self, code: u8, value: u16) -> Result<(), DdcError>;

    /// Sets a VCP value in a message that names `source` as its sender
    /// instead of [`HOST_ADDRESS`]. Some monitors take vendor commands only
    /// that way: LG's input select wants 0x50. The operating system's DDC
    /// interface cannot do it, so this needs raw access to the I2C bus, which
    /// not every connection has.
    fn set_vcp_from(&mut self, source: u8, code: u8, value: u16) -> Result<(), DdcError> {
        let _ = (code, value);
        Err(DdcError::of_kind(
            DdcErrorKind::Unsupported,
            format!("this connection cannot send from source address 0x{source:02X}"),
        ))
    }

    /// Changes the size of the picture this computer sends to the monitor.
    /// Not a DDC command, but it goes with some: a monitor that shows two
    /// computers side by side wants a narrower picture from each, and does
    /// not always get the computer to notice.
    ///
    /// Returns false, and changes nothing, when the computer is not offered
    /// that size for this monitor at the moment.
    fn set_resolution(&mut self, resolution: Resolution) -> Result<bool, DdcError> {
        let _ = resolution;
        Ok(false)
    }
}

/// The bytes of a "set VCP feature" message, as written to the I2C device at
/// [`DISPLAY_ADDRESS`]: source address, length, opcode, code, value, and a
/// checksum that also covers the display address.
pub fn set_vcp_message(source: u8, code: u8, value: u16) -> [u8; 7] {
    const LENGTH: u8 = 0x80 | 4;
    const SET_VCP: u8 = 0x03;
    let [high, low] = value.to_be_bytes();
    let mut message = [source, LENGTH, SET_VCP, code, high, low, 0];
    message[6] = message[..6]
        .iter()
        .fold(DISPLAY_ADDRESS, |checksum, byte| checksum ^ byte);
    message
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    /// Total number of attempts, including the first one.
    pub attempts: u32,
    /// Pause between attempts.
    pub delay: Duration,
}

impl RetryPolicy {
    pub const fn new(attempts: u32, delay: Duration) -> Self {
        Self { attempts, delay }
    }

    /// A single attempt.
    pub const fn once() -> Self {
        Self::new(1, Duration::ZERO)
    }

    /// Several attempts with no pause, for tests.
    pub const fn immediate(attempts: u32) -> Self {
        Self::new(attempts, Duration::ZERO)
    }
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self::new(3, Duration::from_millis(50))
    }
}

/// Runs `operation` until it succeeds or the policy runs out of attempts, and
/// returns the last error in that case.
pub fn retry<T>(
    policy: RetryPolicy,
    mut operation: impl FnMut() -> Result<T, DdcError>,
) -> Result<T, DdcError> {
    let attempts = policy.attempts.max(1);
    let mut attempt = 1;
    loop {
        match operation() {
            Ok(value) => return Ok(value),
            Err(error) if attempt >= attempts || error.is_final() => return Err(error),
            Err(_) => {
                attempt += 1;
                if !policy.delay.is_zero() {
                    std::thread::sleep(policy.delay);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_success_is_returned() {
        let mut calls = 0;
        let result = retry(RetryPolicy::immediate(3), || {
            calls += 1;
            Ok::<_, DdcError>(calls)
        });
        assert_eq!(result, Ok(1));
    }

    #[test]
    fn failures_are_retried_until_success() {
        let mut calls = 0;
        let result = retry(RetryPolicy::immediate(3), || {
            calls += 1;
            if calls < 3 {
                Err(DdcError::new("busy"))
            } else {
                Ok(calls)
            }
        });
        assert_eq!(result, Ok(3));
    }

    #[test]
    fn last_error_is_returned_when_attempts_run_out() {
        let mut calls = 0;
        let result: Result<(), _> = retry(RetryPolicy::immediate(3), || {
            calls += 1;
            Err(DdcError::new(format!("failure {calls}")))
        });
        assert_eq!(result, Err(DdcError::new("failure 3")));
        assert_eq!(calls, 3);
    }

    #[test]
    fn final_errors_are_not_retried() {
        let mut calls = 0;
        let result: Result<(), _> = retry(RetryPolicy::immediate(5), || {
            calls += 1;
            Err(DdcError::of_kind(DdcErrorKind::NeedsElevation, "no"))
        });
        assert_eq!(
            result.map_err(|error| error.kind),
            Err(DdcErrorKind::NeedsElevation)
        );
        assert_eq!(calls, 1);
    }

    /// Messages seen working on an LG 38WR85QC.
    #[test]
    fn set_messages_match_what_a_monitor_accepted() {
        assert_eq!(
            set_vcp_message(0x51, 0x62, 26),
            [0x51, 0x84, 0x03, 0x62, 0x00, 0x1A, 0xC0]
        );
        assert_eq!(
            set_vcp_message(0x50, 0xF4, 0x0090),
            [0x50, 0x84, 0x03, 0xF4, 0x00, 0x90, 0xDD]
        );
        assert_eq!(
            set_vcp_message(0x50, 0xF4, 0x00D1),
            [0x50, 0x84, 0x03, 0xF4, 0x00, 0xD1, 0x9C]
        );
    }

    #[test]
    fn set_message_carries_both_bytes_of_the_value() {
        let message = set_vcp_message(0x51, 0xE7, 0xFF02);
        assert_eq!(message[4..6], [0xFF, 0x02]);
        let checksum = message
            .iter()
            .fold(DISPLAY_ADDRESS, |checksum, byte| checksum ^ byte);
        assert_eq!(
            checksum, 0,
            "the checksum makes the whole message XOR to zero"
        );
    }

    #[test]
    fn connections_cannot_change_the_source_address_by_default() {
        struct Plain;
        impl Ddc for Plain {
            fn capabilities(&mut self) -> Result<String, DdcError> {
                Ok(String::new())
            }
            fn get_vcp(&mut self, _: u8) -> Result<VcpValue, DdcError> {
                Ok(VcpValue::new(0, 0))
            }
            fn set_vcp(&mut self, _: u8, _: u16) -> Result<(), DdcError> {
                Ok(())
            }
        }
        let error = Plain
            .set_vcp_from(0x50, 0xF4, 0x90)
            .expect_err("not supported");
        assert_eq!(error.kind, DdcErrorKind::Unsupported);
        assert!(error.is_final());
    }

    #[test]
    fn zero_attempts_still_tries_once() {
        let mut calls = 0;
        let result: Result<(), _> = retry(RetryPolicy::immediate(0), || {
            calls += 1;
            Err(DdcError::new("no"))
        });
        assert!(result.is_err());
        assert_eq!(calls, 1);
    }
}
