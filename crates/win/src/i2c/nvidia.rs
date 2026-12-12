//! I2C through NVIDIA's NVAPI (`nvapi64.dll`).
//!
//! The library exports a single function that hands out the others by a
//! numeric id. Ids, structures and signatures follow `nvapi.h` and
//! `nvapi_interface.h` from NVIDIA's public NVAPI headers.

use std::ffi::{c_char, c_void};
use std::ptr::null_mut;
use std::sync::{Mutex, OnceLock};

use mondeck_core::ddc::DdcError;

use super::loader::Library;

type Status = i32;
type Handle = *mut c_void;

const STATUS_OK: Status = 0;
const STATUS_END_ENUMERATION: Status = -7;

const SHORT_STRING: usize = 64;
const MAX_PHYSICAL_GPUS: usize = 64;
/// More displays than any machine has; bounds the enumeration.
const MAX_DISPLAYS: u32 = 64;

const ID_INITIALIZE: u32 = 0x0150_E828;
const ID_GET_ERROR_MESSAGE: u32 = 0x6C2D_048C;
const ID_ENUM_DISPLAY_HANDLE: u32 = 0x9ABD_D40D;
const ID_GET_DISPLAY_NAME: u32 = 0x22A7_8B05;
const ID_GET_DISPLAY_OUTPUT_ID: u32 = 0xD995_937E;
const ID_GET_PHYSICAL_GPUS_FROM_DISPLAY: u32 = 0x34EF_9506;
const ID_I2C_WRITE: u32 = 0xE812_EB07;

/// `NVAPI_I2C_SPEED_DEPRECATED`: what the old speed field must hold.
const SPEED_DEPRECATED: u32 = 0xFFFF;
/// `NVAPI_I2C_SPEED_DEFAULT` and `NVAPI_I2C_SPEED_100KHZ`.
const SPEEDS: [i32; 2] = [0, 4];

/// `NV_I2C_INFO_V3`
#[repr(C)]
struct I2cInfo {
    version: u32,
    display_mask: u32,
    is_ddc_port: u8,
    device_address: u8,
    register_address: *mut u8,
    register_address_size: u32,
    data: *mut u8,
    size: u32,
    speed: u32,
    speed_khz: i32,
    port_id: u8,
    is_port_id_set: u32,
}

const _: () = assert!(size_of::<I2cInfo>() == 64);
/// `MAKE_NVAPI_VERSION(NV_I2C_INFO_V3, 3)`
const I2C_INFO_VERSION: u32 = size_of::<I2cInfo>() as u32 | (3 << 16);

type QueryInterface = unsafe extern "C" fn(u32) -> *const c_void;
type Initialize = unsafe extern "C" fn() -> Status;
type GetErrorMessage = unsafe extern "C" fn(Status, *mut c_char) -> Status;
type EnumDisplayHandle = unsafe extern "C" fn(u32, *mut Handle) -> Status;
type GetDisplayName = unsafe extern "C" fn(Handle, *mut c_char) -> Status;
type GetDisplayOutputId = unsafe extern "C" fn(Handle, *mut u32) -> Status;
type GetPhysicalGpusFromDisplay = unsafe extern "C" fn(Handle, *mut Handle, *mut u32) -> Status;
type I2cWrite = unsafe extern "C" fn(Handle, *mut I2cInfo) -> Status;

struct Api {
    get_error_message: GetErrorMessage,
    enum_display_handle: EnumDisplayHandle,
    get_display_name: GetDisplayName,
    get_display_output_id: GetDisplayOutputId,
    get_physical_gpus_from_display: GetPhysicalGpusFromDisplay,
    i2c_write: I2cWrite,
    // Keeps the functions above valid.
    _library: Library,
}

// SAFETY: the functions may be called from any thread, and every use goes
// through the mutex returned by `api`.
unsafe impl Send for Api {}

impl Api {
    fn load() -> Result<Self, String> {
        let library = Library::open("nvapi64.dll")
            .ok_or_else(|| "nvapi64.dll is not installed".to_owned())?;
        // SAFETY: the signature is the one NVAPI documents for this export.
        let query: QueryInterface = unsafe { library.function(c"nvapi_QueryInterface") }
            .ok_or("nvapi64.dll lacks nvapi_QueryInterface")?;

        /// Asks the library for one of its functions.
        ///
        /// # Safety
        ///
        /// `F` must be the function pointer type of the function with that id.
        unsafe fn function<F: Copy>(query: QueryInterface, id: u32) -> Result<F, String> {
            const {
                assert!(size_of::<F>() == size_of::<*const c_void>());
            }
            // SAFETY: the query function accepts any id and returns null for
            // the ones it does not know.
            let address = unsafe { query(id) };
            if address.is_null() {
                return Err(format!("NVAPI has no function 0x{id:08X}"));
            }
            // SAFETY: a non-null result is the address of the function, and
            // the caller vouches for its type.
            Ok(unsafe { std::mem::transmute_copy(&address) })
        }

        // SAFETY: each type is the signature nvapi.h gives for that id.
        let (initialize, api) = unsafe {
            (
                function::<Initialize>(query, ID_INITIALIZE)?,
                Self {
                    get_error_message: function(query, ID_GET_ERROR_MESSAGE)?,
                    enum_display_handle: function(query, ID_ENUM_DISPLAY_HANDLE)?,
                    get_display_name: function(query, ID_GET_DISPLAY_NAME)?,
                    get_display_output_id: function(query, ID_GET_DISPLAY_OUTPUT_ID)?,
                    get_physical_gpus_from_display: function(
                        query,
                        ID_GET_PHYSICAL_GPUS_FROM_DISPLAY,
                    )?,
                    i2c_write: function(query, ID_I2C_WRITE)?,
                    _library: library,
                },
            )
        };
        // SAFETY: the function takes no arguments.
        let status = unsafe { initialize() };
        if status != STATUS_OK {
            return Err(format!("NvAPI_Initialize failed: {}", api.explain(status)));
        }
        Ok(api)
    }

    /// A status with the text NVAPI has for it.
    fn explain(&self, status: Status) -> String {
        let mut text = [0 as c_char; SHORT_STRING];
        // SAFETY: the buffer has the size of an NvAPI_ShortString.
        unsafe { (self.get_error_message)(status, text.as_mut_ptr()) };
        format!("{status} ({})", short_string(&text))
    }
}

/// Text of an `NvAPI_ShortString`, which is NUL-terminated unless full.
fn short_string(text: &[c_char; SHORT_STRING]) -> String {
    let bytes: Vec<u8> = text
        .iter()
        .map(|&c| c as u8)
        .take_while(|&byte| byte != 0)
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The library, loaded and initialised on first use.
fn api() -> Result<&'static Mutex<Api>, String> {
    static API: OnceLock<Result<Mutex<Api>, String>> = OnceLock::new();
    API.get_or_init(|| Api::load().map(Mutex::new))
        .as_ref()
        .map_err(Clone::clone)
}

/// A display output of an NVIDIA adapter.
#[derive(Debug)]
pub struct Output {
    gpu: Handle,
    output_id: u32,
}

impl Output {
    /// Finds the output behind a Windows display name such as `\\.\DISPLAY1`.
    pub fn find(display: &str) -> Result<Self, String> {
        let api = api()?
            .lock()
            .map_err(|_| "the library is unusable after a panic")?;

        for index in 0..MAX_DISPLAYS {
            let mut handle: Handle = null_mut();
            // SAFETY: `handle` is a valid out pointer.
            match unsafe { (api.enum_display_handle)(index, &mut handle) } {
                STATUS_OK => {}
                STATUS_END_ENUMERATION => break,
                status => {
                    return Err(format!(
                        "display enumeration failed: {}",
                        api.explain(status)
                    ));
                }
            }

            let mut name = [0 as c_char; SHORT_STRING];
            // SAFETY: the buffer has the size of an NvAPI_ShortString.
            if unsafe { (api.get_display_name)(handle, name.as_mut_ptr()) } != STATUS_OK
                || !short_string(&name).eq_ignore_ascii_case(display)
            {
                continue;
            }

            let mut output_id = 0u32;
            // SAFETY: `output_id` is a valid out pointer.
            let status = unsafe { (api.get_display_output_id)(handle, &mut output_id) };
            if status != STATUS_OK {
                return Err(format!(
                    "no output id for {display}: {}",
                    api.explain(status)
                ));
            }

            let mut gpus: [Handle; MAX_PHYSICAL_GPUS] = [null_mut(); MAX_PHYSICAL_GPUS];
            let mut count = 0u32;
            // SAFETY: the array has the size NVAPI expects, `count` is a
            // valid out pointer.
            let status = unsafe {
                (api.get_physical_gpus_from_display)(handle, gpus.as_mut_ptr(), &mut count)
            };
            if status != STATUS_OK || count == 0 {
                return Err(format!("no GPU for {display}: {}", api.explain(status)));
            }
            return Ok(Self {
                gpu: gpus[0],
                output_id,
            });
        }
        Err(format!("{display} is not driven by an NVIDIA adapter"))
    }

    pub fn write(&self, address: u8, data: &[u8]) -> Result<(), DdcError> {
        let api = api().map_err(DdcError::new)?;
        let api = api
            .lock()
            .map_err(|_| DdcError::new("the library is unusable after a panic"))?;

        // The API takes a mutable pointer but only reads from it.
        let mut bytes = data.to_vec();
        let mut last = STATUS_OK;
        for speed_khz in SPEEDS {
            let mut info = I2cInfo {
                version: I2C_INFO_VERSION,
                display_mask: self.output_id,
                is_ddc_port: 1,
                device_address: address,
                // No register address: the bytes go out exactly as given.
                register_address: null_mut(),
                register_address_size: 0,
                data: bytes.as_mut_ptr(),
                size: bytes.len() as u32,
                speed: SPEED_DEPRECATED,
                speed_khz,
                port_id: 0,
                is_port_id_set: 0,
            };
            // SAFETY: the structure is fully initialised, carries its version
            // and size, and points to `bytes`, which outlives the call.
            last = unsafe { (api.i2c_write)(self.gpu, &mut info) };
            if last == STATUS_OK {
                return Ok(());
            }
            log::debug!(
                "NvAPI_I2CWrite at speed setting {speed_khz}: {}",
                api.explain(last)
            );
        }
        Err(DdcError::new(format!(
            "NvAPI_I2CWrite failed: {}",
            api.explain(last)
        )))
    }

    pub fn describe(&self) -> String {
        format!("NVIDIA graphics, output id 0x{:X}", self.output_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_strings_end_at_the_first_nul() {
        let mut text = [0 as c_char; SHORT_STRING];
        for (slot, byte) in text.iter_mut().zip(br"\\.\DISPLAY1") {
            *slot = *byte as c_char;
        }
        assert_eq!(short_string(&text), r"\\.\DISPLAY1");
        assert_eq!(short_string(&[0; SHORT_STRING]), "");
        assert_eq!(
            short_string(&[b'x' as c_char; SHORT_STRING]).len(),
            SHORT_STRING
        );
    }

    #[test]
    fn structure_version_carries_size_and_revision() {
        assert_eq!(I2C_INFO_VERSION, 0x0003_0040);
    }

    /// Runs on machines with and without an NVIDIA driver: either way the
    /// lookup must end in an answer, not in a crash.
    #[test]
    fn unknown_display_is_reported() {
        assert!(Output::find(r"\\.\DISPLAY-NONE").is_err());
    }
}
