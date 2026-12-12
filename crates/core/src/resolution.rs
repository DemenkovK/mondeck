//! The size of a computer's picture on a monitor.

use std::fmt;
use std::str::FromStr;

use serde::Deserialize;

/// Width and height in pixels, written `2560x1600`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct Resolution {
    pub width: u32,
    pub height: u32,
}

impl Resolution {
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }
}

impl fmt::Display for Resolution {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}x{}", self.width, self.height)
    }
}

impl FromStr for Resolution {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let error =
            || format!("invalid resolution {text:?}: expected width x height, such as 2560x1600");
        let (width, height) = text.split_once(['x', 'X']).ok_or_else(error)?;
        let side = |digits: &str| {
            digits
                .trim()
                .parse::<u32>()
                .ok()
                .filter(|&pixels| pixels > 0)
        };
        match (side(width), side(height)) {
            (Some(width), Some(height)) => Ok(Self { width, height }),
            _ => Err(error()),
        }
    }
}

impl TryFrom<String> for Resolution {
    type Error = String;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

/// Picks the refresh rate for a new resolution from the rates it is offered
/// at: the one in use now if it is there, otherwise the highest below it,
/// otherwise the lowest there is. Changing the size of the picture should
/// not make it faster than it was.
pub fn refresh_rate(current: u32, offered: &[u32]) -> Option<u32> {
    offered
        .iter()
        .copied()
        .filter(|&rate| rate <= current)
        .max()
        .or_else(|| offered.iter().copied().min())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolution_is_written_width_x_height() {
        assert_eq!("2560x1600".parse(), Ok(Resolution::new(2560, 1600)));
        assert_eq!(" 1920 X 1600 ".parse(), Ok(Resolution::new(1920, 1600)));
        assert_eq!(Resolution::new(3840, 1600).to_string(), "3840x1600");
    }

    #[test]
    fn nonsense_is_rejected_with_an_example() {
        for text in [
            "",
            "2560",
            "2560x",
            "x1600",
            "0x1600",
            "2560x-1",
            "wide",
            "2560x1600x60",
        ] {
            let error = text.parse::<Resolution>().expect_err(text);
            assert!(error.contains("2560x1600"), "{error}");
        }
    }

    #[test]
    fn refresh_rate_stays_or_goes_down() {
        assert_eq!(refresh_rate(60, &[30, 60, 120, 144]), Some(60));
        assert_eq!(refresh_rate(144, &[30, 60, 120]), Some(120));
        assert_eq!(refresh_rate(59, &[30, 60, 120]), Some(30));
        // Nothing as slow as now: the slowest there is.
        assert_eq!(refresh_rate(24, &[60, 120]), Some(60));
        assert_eq!(refresh_rate(60, &[]), None);
    }
}
