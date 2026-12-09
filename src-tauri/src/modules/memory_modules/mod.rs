// Physical memory modules: read-only enumeration via WMI.
//
// Path: IWbemLocator::ConnectServer("ROOT\CIMV2") -> IWbemServices::ExecQuery
// (WQL over Win32_PhysicalMemory) -> IEnumWbemClassObject::Next -> read
// Manufacturer / PartNumber / SerialNumber / DeviceLocator. Total physical
// memory is covered by the system_info module; this one surfaces the per-stick
// detail. Only properties are surfaced; no memory is configured or modified.

use serde::Serialize;
use thiserror::Error;
use windows::core::{BSTR, PCWSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::Variant::{VariantClear, VARIANT, VT_BSTR};
use windows::Win32::System::Wmi::{
    IEnumWbemClassObject, IWbemLocator, IWbemServices, WBEM_FLAG_FORWARD_ONLY,
    WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_INFINITE, WbemLocator,
};

/// One installed memory stick surfaced to the UI.
#[derive(Debug, Clone, Serialize)]
pub struct MemoryModule {
    /// Module manufacturer code; empty when unavailable.
    pub manufacturer: String,
    /// Part number / model; empty when unavailable.
    pub part_number: String,
    /// Module serial number; empty when unavailable.
    pub serial: String,
    /// Slot locator, e.g. `ChannelA-DIMM0`; empty when unavailable.
    pub slot: String,
}

#[derive(Debug, Error)]
pub enum ModuleError {
    #[error("COM initialize failed: {0}")]
    Com(String),
    #[error("WMI connect/query failed: {0}")]
    Wmi(String),
}

/// RAII COM apartment initializer for the calling thread (mirrors installed_updates).
struct ComGuard;

impl ComGuard {
    fn init() -> Result<Self, ModuleError> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        hr.ok().map_err(|e| ModuleError::Com(e.message()))?;
        Ok(Self)
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0u16]).collect()
}

/// Read a VT_BSTR property from a WMI object; empty for any other type.
unsafe fn variant_string(v: &VARIANT) -> String {
    let inner = &*v.Anonymous.Anonymous;
    if inner.vt != VT_BSTR {
        return String::new();
    }
    let b = &*inner.Anonymous.bstrVal;
    String::from_utf16_lossy(b)
}

/// Read one named BSTR property; clears the local VARIANT before returning.
unsafe fn read_property(obj: &windows::Win32::System::Wmi::IWbemClassObject, name: &str) -> String {
    let mut var = VARIANT::default();
    let name_w = wide(name);
    let hr = obj.Get(
        PCWSTR::from_raw(name_w.as_ptr()),
        0,
        &mut var,
        None,
        None,
    );
    if hr.is_err() {
        return String::new();
    }
    let value = variant_string(&var);
    let _ = VariantClear(&mut var);
    value
}

/// Connect to the local CIMV2 namespace and enumerate memory sticks.
pub fn query() -> Result<Vec<MemoryModule>, ModuleError> {
    let _guard = ComGuard::init()?;

    let locator: IWbemLocator = unsafe { CoCreateInstance(&WbemLocator, None, CLSCTX_ALL) }
        .map_err(|e| ModuleError::Com(e.message()))?;

    let namespace = BSTR::from("ROOT\\CIMV2");
    let empty = BSTR::new();
    let services: IWbemServices = unsafe {
        locator.ConnectServer(
            &namespace,
            &empty,
            &empty,
            &empty,
            0,
            &empty,
            None,
        )
    }
    .map_err(|e| ModuleError::Wmi(e.message()))?;

    let wql = BSTR::from("WQL");
    let query = BSTR::from(
        "SELECT Manufacturer, PartNumber, SerialNumber, DeviceLocator FROM Win32_PhysicalMemory",
    );
    let flags = WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY;

    let enumerator: IEnumWbemClassObject = unsafe {
        services.ExecQuery(&wql, &query, flags, None)
    }
    .map_err(|e| ModuleError::Wmi(e.message()))?;

    let mut out: Vec<MemoryModule> = Vec::new();
    let mut batch = [const { None }; 8];

    loop {
        let mut returned: u32 = 0;
        let hr = unsafe { enumerator.Next(WBEM_INFINITE, &mut batch, &mut returned) };
        // WBEM_S_NO_ERROR (0) carries objects; WBEM_S_FALSE (1) means end of list.
        if hr.0 != 0 {
            break;
        }
        if returned == 0 {
            break;
        }

        for i in 0..returned as usize {
            let Some(obj) = &batch[i] else { continue };
            let manufacturer = unsafe { read_property(obj, "Manufacturer") };
            let part_number = unsafe { read_property(obj, "PartNumber") };
            let serial = unsafe { read_property(obj, "SerialNumber") };
            let slot = unsafe { read_property(obj, "DeviceLocator") };
            if manufacturer.is_empty() && part_number.is_empty() && serial.is_empty() {
                continue;
            }

            out.push(MemoryModule {
                manufacturer,
                part_number,
                serial,
                slot,
            });
        }

        batch.iter_mut().for_each(|slot| *slot = None);
    }

    out.sort_by(|a, b| a.slot.to_lowercase().cmp(&b.slot.to_lowercase()));
    Ok(out)
}
