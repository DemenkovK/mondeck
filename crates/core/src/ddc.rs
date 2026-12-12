//! The DDC/CI transport abstraction.

use std::time::Duration;

use crate::vcp::VcpValue;

/// A failed DDC/CI request. DDC is unreliable by nature, so callers usually
/// go through [`retry`] before treating one of these as final.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct DdcError {
    pub message: String,
}

impl DdcError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

/// One monitor reachable over DDC/CI.
pub trait Ddc {
    /// Requests the MCCS capabilities string. Slow: often more than a second.
    fn capabilities(&mut self) -> Result<String, DdcError>;
    fn get_vcp(&mut self, code: u8) -> Result<VcpValue, DdcError>;
    fn set_vcp(&mut self, code: u8, value: u16) -> Result<(), DdcError>;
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
            Err(error) if attempt >= attempts => return Err(error),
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
