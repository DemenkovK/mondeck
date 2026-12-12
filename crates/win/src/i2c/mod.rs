//! Raw access to a monitor's I2C bus through the graphics driver.
//!
//! Windows' own DDC/CI interface always sends from the standard source
//! address. A command that has to come from another one must be put on the
//! bus by hand, and the only way there leads through the library of the
//! vendor whose graphics adapter the monitor hangs on.

mod intel;
mod loader;
mod nvidia;

use mondeck_core::ddc::{DdcError, DdcErrorKind};

/// The I2C bus of one monitor.
#[derive(Debug)]
pub enum Bus {
    Intel(intel::Output),
    Nvidia(nvidia::Output),
}

impl Bus {
    /// Finds the bus of a monitor. Intel's library identifies it by its EDID,
    /// NVIDIA's by the name of the display output, e.g. `\\.\DISPLAY1`.
    pub fn find(output: &str, edid: Option<&[u8]>) -> Result<Self, DdcError> {
        let intel = match edid {
            Some(edid) => intel::Output::find(edid),
            None => Err("the EDID of the monitor is not known".to_owned()),
        };
        let intel = match intel {
            Ok(output) => return Ok(Bus::Intel(output)),
            Err(reason) => reason,
        };
        let nvidia = match nvidia::Output::find(output) {
            Ok(output) => return Ok(Bus::Nvidia(output)),
            Err(reason) => reason,
        };
        Err(DdcError::of_kind(
            DdcErrorKind::Unsupported,
            format!("no raw I2C access to this monitor (Intel: {intel}; NVIDIA: {nvidia})"),
        ))
    }

    /// Writes `data` to the device at `address`, given in its 8-bit form.
    pub fn write(&self, address: u8, data: &[u8]) -> Result<(), DdcError> {
        match self {
            Bus::Intel(output) => output.write(address, data),
            Bus::Nvidia(output) => output.write(address, data),
        }
    }

    /// For diagnostics: which library reaches the monitor, and how.
    pub fn describe(&self) -> String {
        match self {
            Bus::Intel(output) => output.describe(),
            Bus::Nvidia(output) => output.describe(),
        }
    }
}
