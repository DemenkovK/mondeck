//! I2C through the Intel Graphics Control Library (`ControlLib.dll`).
//!
//! The declarations follow `igcl_api.h` from Intel's
//! drivers.gpu.control-library. Reading is open to everybody; writing is
//! refused unless the process runs elevated.

use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::{Mutex, OnceLock};

use mondeck_core::ddc::{DdcError, DdcErrorKind};

use super::loader::Library;

type Handle = *mut c_void;

const RESULT_SUCCESS: u32 = 0;
const RESULT_INSUFFICIENT_PERMISSIONS: u32 = 0x4000_0006;

const OPERATION_READ: u32 = 1;
const OPERATION_WRITE: u32 = 2;

/// Send `offset` as a one-byte index before the data. Without an index flag
/// and with an offset of zero, only the data goes on the bus.
const FLAG_1BYTE_INDEX: u32 = 1 << 1;

const MAX_DATA: usize = 0x80;
const EDID_ADDRESS: u32 = 0xA0;
const EDID_BLOCK: usize = 128;

/// `CTL_MAKE_VERSION(1, 1)`: the oldest interface that has what is used here.
const APP_VERSION: u32 = (1 << 16) | 1;

/// Guards against a driver that reports absurd numbers of adapters or
/// outputs.
const MAX_HANDLES: u32 = 64;

#[repr(C)]
struct ApplicationId {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

/// `ctl_init_args_t`
#[repr(C)]
struct InitArgs {
    size: u32,
    version: u8,
    app_version: u32,
    flags: u32,
    supported_version: u32,
    application_uid: ApplicationId,
}

/// `ctl_i2c_access_args_t`
#[repr(C)]
struct I2cArgs {
    size: u32,
    version: u8,
    data_size: u32,
    address: u32,
    operation: u32,
    offset: u32,
    flags: u32,
    rad: u64,
    data: [u8; MAX_DATA],
}

// The sizes the C compiler gives these structures.
const _: () = assert!(size_of::<InitArgs>() == 36);
const _: () = assert!(size_of::<I2cArgs>() == 168);

type Init = unsafe extern "C" fn(*mut InitArgs, *mut Handle) -> u32;
type Enumerate = unsafe extern "C" fn(Handle, *mut u32, *mut Handle) -> u32;
type I2cAccess = unsafe extern "C" fn(Handle, *mut I2cArgs) -> u32;

struct Api {
    handle: Handle,
    enumerate_devices: Enumerate,
    enumerate_outputs: Enumerate,
    i2c_access: I2cAccess,
    // Keeps the functions above valid.
    _library: Library,
}

// SAFETY: the handles are tokens of the library, not tied to a thread, and
// every use goes through the mutex returned by `api`.
unsafe impl Send for Api {}

impl Api {
    fn load() -> Result<Self, String> {
        let library = Library::open("ControlLib.dll")
            .ok_or_else(|| "ControlLib.dll is not installed".to_owned())?;
        // SAFETY: the types are the signatures from igcl_api.h.
        let functions = unsafe {
            (
                library.function::<Init>(c"ctlInit"),
                library.function::<Enumerate>(c"ctlEnumerateDevices"),
                library.function::<Enumerate>(c"ctlEnumerateDisplayOutputs"),
                library.function::<I2cAccess>(c"ctlI2CAccess"),
            )
        };
        let (Some(init), Some(enumerate_devices), Some(enumerate_outputs), Some(i2c_access)) =
            functions
        else {
            return Err("ControlLib.dll lacks the expected functions".to_owned());
        };

        let mut arguments = InitArgs {
            size: size_of::<InitArgs>() as u32,
            version: 0,
            app_version: APP_VERSION,
            flags: 0,
            supported_version: 0,
            application_uid: ApplicationId {
                data1: 0,
                data2: 0,
                data3: 0,
                data4: [0; 8],
            },
        };
        let mut handle: Handle = null_mut();
        // SAFETY: both pointers are valid for the call and the structure
        // carries its own size.
        let result = unsafe { init(&mut arguments, &mut handle) };
        if result != RESULT_SUCCESS {
            return Err(format!("ctlInit failed with 0x{result:08X}"));
        }
        Ok(Self {
            handle,
            enumerate_devices,
            enumerate_outputs,
            i2c_access,
            _library: library,
        })
    }

    /// Calls one of the two enumeration functions the way they want it: once
    /// for the count, once for the handles.
    fn enumerate(function: Enumerate, parent: Handle) -> Vec<Handle> {
        let mut count = 0u32;
        // SAFETY: a null array with a zero count asks for the count only.
        if unsafe { function(parent, &mut count, null_mut()) } != RESULT_SUCCESS {
            return Vec::new();
        }
        let mut handles = vec![null_mut(); count.min(MAX_HANDLES) as usize];
        let mut count = handles.len() as u32;
        // SAFETY: the array has room for `count` handles.
        if unsafe { function(parent, &mut count, handles.as_mut_ptr()) } != RESULT_SUCCESS {
            return Vec::new();
        }
        handles.truncate(count as usize);
        handles
    }

    fn outputs(&self) -> Vec<Handle> {
        Self::enumerate(self.enumerate_devices, self.handle)
            .into_iter()
            .flat_map(|adapter| Self::enumerate(self.enumerate_outputs, adapter))
            .collect()
    }

    fn access(&self, output: Handle, arguments: &mut I2cArgs) -> u32 {
        // SAFETY: `output` came from this library and `arguments` is a fully
        // initialised structure that carries its own size.
        unsafe { (self.i2c_access)(output, arguments) }
    }

    /// Reads the first block of the EDID of whatever is attached to an output.
    fn edid(&self, output: Handle) -> Option<[u8; EDID_BLOCK]> {
        let mut arguments = I2cArgs {
            size: size_of::<I2cArgs>() as u32,
            version: 0,
            data_size: EDID_BLOCK as u32,
            address: EDID_ADDRESS,
            operation: OPERATION_READ,
            // The explicit index makes the read start at byte 0 instead of
            // wherever the previous read left off.
            offset: 0,
            flags: FLAG_1BYTE_INDEX,
            rad: 0,
            data: [0; MAX_DATA],
        };
        (self.access(output, &mut arguments) == RESULT_SUCCESS).then_some(arguments.data)
    }
}

/// The library, loaded and initialised on first use.
fn api() -> Result<&'static Mutex<Api>, String> {
    static API: OnceLock<Result<Mutex<Api>, String>> = OnceLock::new();
    API.get_or_init(|| Api::load().map(Mutex::new))
        .as_ref()
        .map_err(Clone::clone)
}

/// A display output of an Intel adapter with a particular monitor on it.
#[derive(Debug)]
pub struct Output {
    handle: Handle,
    /// Position among the outputs, for diagnostics.
    index: usize,
}

/// Whether two EDID blocks describe the same monitor: same maker, product,
/// serial number and date of manufacture.
///
/// The rest of the block is left out on purpose. A monitor changes it when
/// it changes what it offers, as the LG does for picture by picture, where
/// it describes a screen of half the width; and over USB-C Windows keeps the
/// block it read when the cable was plugged in.
fn same_monitor(one: &[u8], other: &[u8]) -> bool {
    const IDENTITY: std::ops::Range<usize> = 8..18;
    match (one.get(IDENTITY), other.get(IDENTITY)) {
        (Some(one), Some(other)) => one == other,
        _ => false,
    }
}

impl Output {
    /// Finds the output with the monitor that this EDID, as Windows has it,
    /// belongs to.
    pub fn find(edid: &[u8]) -> Result<Self, String> {
        let wanted = edid
            .get(..EDID_BLOCK)
            .ok_or("the EDID of the monitor is incomplete")?;
        let api = api()?
            .lock()
            .map_err(|_| "the library is unusable after a panic")?;
        let outputs = api.outputs();
        outputs
            .iter()
            .position(|&output| {
                api.edid(output)
                    .is_some_and(|found| same_monitor(&found, wanted))
            })
            .map(|index| Self {
                handle: outputs[index],
                index,
            })
            .ok_or_else(|| format!("the monitor is on none of the {} outputs", outputs.len()))
    }

    pub fn write(&self, address: u8, data: &[u8]) -> Result<(), DdcError> {
        if data.len() > MAX_DATA {
            return Err(DdcError::new("too much data for one I2C write"));
        }
        let api = api().map_err(DdcError::new)?;
        let api = api
            .lock()
            .map_err(|_| DdcError::new("the library is unusable after a panic"))?;

        let mut arguments = I2cArgs {
            size: size_of::<I2cArgs>() as u32,
            version: 0,
            data_size: data.len() as u32,
            address: u32::from(address),
            operation: OPERATION_WRITE,
            // No index: the bytes go out exactly as given. With an index the
            // driver splits the write, and a monitor then sees two broken
            // DDC messages instead of one.
            offset: 0,
            flags: 0,
            rad: 0,
            data: [0; MAX_DATA],
        };
        arguments.data[..data.len()].copy_from_slice(data);

        match api.access(self.handle, &mut arguments) {
            RESULT_SUCCESS => Ok(()),
            RESULT_INSUFFICIENT_PERMISSIONS => Err(DdcError::of_kind(
                DdcErrorKind::NeedsElevation,
                "the Intel graphics driver lets only administrators write to the monitor's bus",
            )),
            result => Err(DdcError::new(format!(
                "ctlI2CAccess failed with 0x{result:08X}"
            ))),
        }
    }

    pub fn describe(&self) -> String {
        format!("Intel graphics, output {}", self.index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The start of an EDID block: header, maker, product, serial number,
    /// week and year, version, and the first of the bytes that describe the
    /// screen.
    fn block(product: [u8; 2], serial: [u8; 4], width_cm: u8) -> Vec<u8> {
        let mut block = vec![0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00];
        block.extend([0x1E, 0x6D]);
        block.extend(product);
        block.extend(serial);
        block.extend([0x01, 0x22, 0x01, 0x04, 0xB5, width_cm, 0x25, 0x78]);
        block.resize(EDID_BLOCK, 0);
        block
    }

    #[test]
    fn monitor_is_recognised_when_it_describes_another_screen() {
        // Picture by picture: the same monitor says it is half as wide.
        let whole = block([0xD4, 0x77], [1, 2, 3, 4], 0x58);
        let half = block([0xD4, 0x77], [1, 2, 3, 4], 0x2C);
        assert_ne!(whole, half);
        assert!(same_monitor(&whole, &half));
    }

    #[test]
    fn other_monitors_are_told_apart() {
        let monitor = block([0xD4, 0x77], [1, 2, 3, 4], 0x58);
        // A second one of the same model, and the same one on another input.
        assert!(!same_monitor(
            &monitor,
            &block([0xD4, 0x77], [9, 2, 3, 4], 0x58)
        ));
        assert!(!same_monitor(
            &monitor,
            &block([0xD2, 0x77], [1, 2, 3, 4], 0x58)
        ));
    }

    #[test]
    fn incomplete_blocks_match_nothing() {
        let monitor = block([0xD4, 0x77], [1, 2, 3, 4], 0x58);
        assert!(!same_monitor(&monitor, &monitor[..10]));
        assert!(!same_monitor(&[], &[]));
    }
}
