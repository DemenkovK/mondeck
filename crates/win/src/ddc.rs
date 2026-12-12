//! DDC/CI through the Windows Monitor Configuration API (dxva2.dll).

use std::ptr::{null, null_mut};
use std::time::Duration;

use mondeck_core::ddc::{DISPLAY_ADDRESS, Ddc, DdcError, set_vcp_message};
use mondeck_core::edid::{DevicePath, Edid};
use mondeck_core::engine::Backend;
use mondeck_core::monitor::MonitorInfo;
use mondeck_core::resolution::Resolution;
use mondeck_core::vcp::VcpValue;
use windows_sys::Win32::Devices::Display::{
    CapabilitiesRequestAndCapabilitiesReply, DestroyPhysicalMonitor, GetCapabilitiesStringLength,
    GetNumberOfPhysicalMonitorsFromHMONITOR, GetPhysicalMonitorsFromHMONITOR,
    GetVCPFeatureAndVCPFeatureReply, PHYSICAL_MONITOR, SetVCPFeature,
};
use windows_sys::Win32::Foundation::{HANDLE, LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    DISPLAY_DEVICE_ACTIVE, DISPLAY_DEVICEW, EnumDisplayDevicesW, EnumDisplayMonitors,
    GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EDD_GET_DEVICE_INTERFACE_NAME, MONITORINFOF_PRIMARY,
};
use windows_sys::core::BOOL;
use winreg::RegKey;
use winreg::enums::HKEY_LOCAL_MACHINE;

use crate::display_mode;
use crate::i2c::Bus;
use crate::util::{from_wide, last_error};

/// Longest capabilities string accepted from a monitor.
const MAX_CAPABILITIES_LEN: u32 = 64 * 1024;
/// Upper bound on the monitors attached to one display output.
const MAX_TARGETS: u32 = 16;

/// How long a monitor needs after a write before it takes the next message.
const AFTER_WRITE: Duration = Duration::from_millis(50);

/// A physical monitor. Its handle is destroyed when this is dropped.
#[derive(Debug)]
pub struct WinDdc {
    handle: HANDLE,
    /// Name of the display output, e.g. `\\.\DISPLAY1`.
    output: String,
    /// The monitor's EDID as Windows recorded it.
    edid: Option<Vec<u8>>,
    /// Raw access to the monitor's I2C bus, looked for when first needed.
    bus: Option<Bus>,
}

impl WinDdc {
    fn bus(&mut self) -> Result<&Bus, DdcError> {
        let bus = match self.bus.take() {
            Some(bus) => bus,
            None => Bus::find(&self.output, self.edid.as_deref())?,
        };
        Ok(self.bus.insert(bus))
    }

    /// Says how the monitor's I2C bus is reached for commands that the
    /// Windows DDC interface cannot send, or why it is not.
    pub fn raw_bus(&mut self) -> Result<String, DdcError> {
        self.bus().map(Bus::describe)
    }
}

impl Drop for WinDdc {
    fn drop(&mut self) {
        // SAFETY: the handle came from GetPhysicalMonitorsFromHMONITOR, is
        // owned by this value and is destroyed exactly once.
        unsafe { DestroyPhysicalMonitor(self.handle) };
    }
}

fn failure(operation: &str) -> DdcError {
    DdcError::new(format!("{operation} failed (error 0x{:08X})", last_error()))
}

impl Ddc for WinDdc {
    fn capabilities(&mut self) -> Result<String, DdcError> {
        let mut length = 0u32;
        // SAFETY: the handle is valid and `length` is a valid out pointer.
        if unsafe { GetCapabilitiesStringLength(self.handle, &mut length) } == 0 {
            return Err(failure("GetCapabilitiesStringLength"));
        }
        if length == 0 || length > MAX_CAPABILITIES_LEN {
            return Err(DdcError::new(format!(
                "capabilities string of {length} bytes"
            )));
        }

        let mut buffer = vec![0u8; length as usize];
        // SAFETY: `buffer` is writable for `length` bytes, the size the API
        // was told.
        let ok = unsafe {
            CapabilitiesRequestAndCapabilitiesReply(self.handle, buffer.as_mut_ptr(), length)
        };
        if ok == 0 {
            return Err(failure("CapabilitiesRequestAndCapabilitiesReply"));
        }
        let end = buffer
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(buffer.len());
        Ok(String::from_utf8_lossy(&buffer[..end]).into_owned())
    }

    fn get_vcp(&mut self, code: u8) -> Result<VcpValue, DdcError> {
        let (mut current, mut maximum) = (0u32, 0u32);
        // SAFETY: the handle is valid, the code type pointer may be null and
        // the two value pointers are valid out pointers.
        let ok = unsafe {
            GetVCPFeatureAndVCPFeatureReply(
                self.handle,
                code,
                null_mut(),
                &mut current,
                &mut maximum,
            )
        };
        if ok == 0 {
            return Err(failure("GetVCPFeatureAndVCPFeatureReply"));
        }
        // VCP values are 16 bits wide; the API merely returns them in a DWORD.
        Ok(VcpValue::new(
            (current & 0xFFFF) as u16,
            (maximum & 0xFFFF) as u16,
        ))
    }

    fn set_vcp(&mut self, code: u8, value: u16) -> Result<(), DdcError> {
        // SAFETY: the handle is valid.
        if unsafe { SetVCPFeature(self.handle, code, u32::from(value)) } == 0 {
            return Err(failure("SetVCPFeature"));
        }
        Ok(())
    }

    fn set_vcp_from(&mut self, source: u8, code: u8, value: u16) -> Result<(), DdcError> {
        let message = set_vcp_message(source, code, value);
        self.bus()?.write(DISPLAY_ADDRESS, &message)?;
        std::thread::sleep(AFTER_WRITE);
        Ok(())
    }

    fn set_resolution(&mut self, resolution: Resolution) -> Result<bool, DdcError> {
        display_mode::set_resolution(&self.output, resolution)
            .map_err(|error| DdcError::new(error.to_string()))
    }
}

/// The monitors of the Windows desktop.
#[derive(Debug, Default)]
pub struct WinBackend;

impl Backend for WinBackend {
    type Device = WinDdc;

    fn enumerate(&mut self) -> Vec<(MonitorInfo, WinDdc)> {
        enumerate()
    }
}

/// Lists the physical monitors that are part of the desktop, including ones
/// that do not answer over DDC/CI.
pub fn enumerate() -> Vec<(MonitorInfo, WinDdc)> {
    let mut monitors = Vec::new();
    for hmonitor in desktop_monitors() {
        let Some(output) = Output::of(hmonitor) else {
            continue;
        };
        let targets = output.active_targets();
        let output_name = from_wide(&output.device);
        let physical = physical_monitors(hmonitor, &output_name);
        for (index, (mut device, description)) in physical.into_iter().enumerate() {
            let mut info = MonitorInfo {
                key: format!("{}#{index}", output_name.to_ascii_lowercase()),
                description,
                primary: output.primary,
                ..MonitorInfo::default()
            };
            // The targets of an output and its physical monitors are listed
            // in the same order.
            if let Some(path) = targets.get(index) {
                info.key = path.to_ascii_lowercase();
                if let Some(path) = DevicePath::parse(path) {
                    device.edid = read_edid(&path);
                    if let Some(Ok(edid)) = device.edid.as_deref().map(Edid::parse) {
                        info.name = edid.name;
                        info.serial = edid.serial_text;
                    }
                    info.hardware_id = Some(path.hardware_id);
                }
            }
            monitors.push((info, device));
        }
    }
    monitors
}

fn desktop_monitors() -> Vec<HMONITOR> {
    unsafe extern "system" fn collect(
        monitor: HMONITOR,
        _context: HDC,
        _area: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        // SAFETY: `data` is the pointer to the vector passed to
        // EnumDisplayMonitors below, which is alive and not otherwise
        // borrowed while the enumeration runs.
        let monitors = unsafe { &mut *(data as *mut Vec<HMONITOR>) };
        monitors.push(monitor);
        1
    }

    let mut monitors: Vec<HMONITOR> = Vec::new();
    // SAFETY: the callback runs only during this call and receives a pointer
    // to `monitors`, which outlives the call.
    unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(collect),
            &raw mut monitors as LPARAM,
        )
    };
    monitors
}

/// A display output of the graphics adapter, e.g. `\\.\DISPLAY1`.
struct Output {
    device: [u16; 32],
    primary: bool,
}

impl Output {
    fn of(hmonitor: HMONITOR) -> Option<Self> {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: MONITORINFOEXW begins with a MONITORINFO, and cbSize tells
        // the API that the extended structure was passed.
        if unsafe { GetMonitorInfoW(hmonitor, (&raw mut info).cast()) } == 0 {
            return None;
        }
        Some(Self {
            device: info.szDevice,
            primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
        })
    }

    /// Device interface paths of the monitors that are active on this output.
    fn active_targets(&self) -> Vec<String> {
        let mut targets = Vec::new();
        for index in 0..MAX_TARGETS {
            let mut display = DISPLAY_DEVICEW {
                cb: size_of::<DISPLAY_DEVICEW>() as u32,
                ..DISPLAY_DEVICEW::default()
            };
            // SAFETY: `device` is NUL-terminated, as filled in by
            // GetMonitorInfoW, and `display` is a valid out structure with
            // its size set.
            let found = unsafe {
                EnumDisplayDevicesW(
                    self.device.as_ptr(),
                    index,
                    &mut display,
                    EDD_GET_DEVICE_INTERFACE_NAME,
                )
            };
            if found == 0 {
                break;
            }
            if display.StateFlags & DISPLAY_DEVICE_ACTIVE != 0 {
                targets.push(from_wide(&display.DeviceID));
            }
        }
        targets
    }
}

fn physical_monitors(hmonitor: HMONITOR, output: &str) -> Vec<(WinDdc, String)> {
    let mut count = 0u32;
    // SAFETY: `count` is a valid out pointer.
    if unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(hmonitor, &mut count) } == 0 || count == 0 {
        return Vec::new();
    }
    let mut buffer = vec![PHYSICAL_MONITOR::default(); count as usize];
    // SAFETY: `buffer` has room for the `count` elements the API was told.
    if unsafe { GetPhysicalMonitorsFromHMONITOR(hmonitor, count, buffer.as_mut_ptr()) } == 0 {
        return Vec::new();
    }
    buffer
        .into_iter()
        .map(|monitor| {
            // The structure is packed: copy the fields out instead of
            // borrowing them.
            let handle = monitor.hPhysicalMonitor;
            let description = monitor.szPhysicalMonitorDescription;
            let device = WinDdc {
                handle,
                output: output.to_owned(),
                edid: None,
                bus: None,
            };
            (device, from_wide(&description))
        })
        .collect()
}

/// Windows keeps the EDID of every monitor it has seen in the registry.
fn read_edid(path: &DevicePath) -> Option<Vec<u8>> {
    let key = format!(
        r"SYSTEM\CurrentControlSet\Enum\DISPLAY\{}\{}\Device Parameters",
        path.hardware_id, path.instance
    );
    let key = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(key).ok()?;
    let value = key.get_raw_value("EDID").ok()?;
    Some(value.bytes.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build machines have no DDC/CI monitor, so this only checks that the
    /// enumeration runs and produces usable identities.
    #[test]
    fn enumeration_yields_distinct_keys() {
        let monitors = enumerate();
        let mut keys: Vec<&str> = monitors.iter().map(|(info, _)| info.key.as_str()).collect();
        assert!(keys.iter().all(|key| !key.is_empty()));
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), monitors.len());
    }
}
