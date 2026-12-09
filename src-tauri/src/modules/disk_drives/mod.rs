// Physical disk drives: read-only enumeration via WMI.
//
// Path: IWbemLocator::ConnectServer("ROOT\CIMV2") -> IWbemServices::ExecQuery
// (WQL over Win32_DiskDrive) -> IEnumWbemClassObject::Next -> read
// Model / InterfaceType / SerialNumber / Status. Logical volumes are covered
// by the disk_volumes module; this one surfaces the underlying physical disks.
// Only properties are surfaced; no disk is partitioned, formatted or touched.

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

/// One physical disk drive surfaced to the UI.
#[derive(Debug, Clone, Serialize)]
pub struct DiskDrive {
    /// Drive model / product name.
    pub model: String,
    /// Bus / interface type, e.g. `IDE`, `SCSI`; empty when unavailable.
    pub interface: String,
    /// Drive serial number; empty when unavailable.
    pub serial: String,
    /// Drive status, e.g. `OK`; empty when unavailable.
    pub status: String,
}

#[derive(Debug, Error)]
pub enum DriveError {
    #[error("COM initialize failed: {0}")]
    Com(String),
    #[error("WMI connect/query failed: {0}")]
    Wmi(String),
}

/// RAII COM apartment initializer for the calling thread (mirrors installed_updates).
struct ComGuard;

impl ComGuard {
    fn init() -> Result<Self, DriveError> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        hr.ok().map_err(|e| DriveError::Com(e.message()))?;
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

/// Connect to the local CIMV2 namespace and enumerate physical disk drives.
pub fn query() -> Result<Vec<DiskDrive>, DriveError> {
    let _guard = ComGuard::init()?;

    let locator: IWbemLocator = unsafe { CoCreateInstance(&WbemLocator, None, CLSCTX_ALL) }
        .map_err(|e| DriveError::Com(e.message()))?;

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
    .map_err(|e| DriveError::Wmi(e.message()))?;

    let wql = BSTR::from("WQL");
    let query = BSTR::from(
        "SELECT Model, InterfaceType, SerialNumber, Status FROM Win32_DiskDrive",
    );
    let flags = WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY;

    let enumerator: IEnumWbemClassObject = unsafe {
        services.ExecQuery(&wql, &query, flags, None)
    }
    .map_err(|e| DriveError::Wmi(e.message()))?;

    let mut out: Vec<DiskDrive> = Vec::new();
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
            let model = unsafe { read_property(obj, "Model") };
            if model.is_empty() {
                continue;
            }
            let interface = unsafe { read_property(obj, "InterfaceType") };
            let serial = unsafe { read_property(obj, "SerialNumber") };
            let status = unsafe { read_property(obj, "Status") };

            out.push(DiskDrive {
                model,
                interface,
                serial,
                status,
            });
        }

        batch.iter_mut().for_each(|slot| *slot = None);
    }

    out.sort_by(|a, b| a.model.to_lowercase().cmp(&b.model.to_lowercase()));
    Ok(out)
}
