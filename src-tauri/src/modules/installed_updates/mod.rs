// Installed updates (hotfixes): read-only enumeration via WMI.
//
// Path: IWbemLocator::ConnectServer("ROOT\CIMV2") -> IWbemServices::ExecQuery
// (WQL over Win32_QuickFixEngineering) -> IEnumWbemClassObject::Next -> read
// HotFixID / Description / InstalledOn / InstalledBy. Only properties are
// surfaced; no update is installed, removed, hidden or otherwise modified.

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

/// One installed hotfix / quick-fix engineering entry surfaced to the UI.
#[derive(Debug, Clone, Serialize)]
pub struct InstalledUpdate {
    /// Hotfix identifier, e.g. `KB5127694`.
    pub hotfix_id: String,
    /// Update category, e.g. `Update`, `Security Update`.
    pub description: String,
    /// Install date formatted `yyyy-MM-dd`; empty when unavailable.
    pub installed_on: String,
    /// Installing account; empty when unavailable.
    pub installed_by: String,
}

#[derive(Debug, Error)]
pub enum UpdateError {
    #[error("COM initialize failed: {0}")]
    Com(String),
    #[error("WMI connect/query failed: {0}")]
    Wmi(String),
}

/// RAII COM apartment initializer for the calling thread (mirrors scheduled_tasks).
struct ComGuard;

impl ComGuard {
    fn init() -> Result<Self, UpdateError> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        hr.ok().map_err(|e| UpdateError::Com(e.message()))?;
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
/// The returned VARIANT is cleared by the caller after this read.
unsafe fn variant_string(v: &VARIANT) -> String {
    let inner = &*v.Anonymous.Anonymous;
    if inner.vt != VT_BSTR {
        return String::new();
    }
    let b = &*inner.Anonymous.bstrVal;
    String::from_utf16_lossy(b)
}

/// Convert a CIM datetime (`yyyyMMddHHmmss.xxxxxx+TZ`) to `yyyy-MM-dd`.
/// Falls back to the raw string when the leading digits are absent.
fn format_date(raw: &str) -> String {
    if raw.len() >= 8 && raw[0..8].chars().all(|c| c.is_ascii_digit()) {
        format!("{}-{}-{}", &raw[0..4], &raw[4..6], &raw[6..8])
    } else {
        raw.to_string()
    }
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

/// Connect to the local CIMV2 namespace and enumerate installed hotfixes.
pub fn query() -> Result<Vec<InstalledUpdate>, UpdateError> {
    let _guard = ComGuard::init()?;

    let locator: IWbemLocator = unsafe { CoCreateInstance(&WbemLocator, None, CLSCTX_ALL) }
        .map_err(|e| UpdateError::Com(e.message()))?;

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
    .map_err(|e| UpdateError::Wmi(e.message()))?;

    let wql = BSTR::from("WQL");
    let query = BSTR::from(
        "SELECT HotFixID, Description, InstalledOn, InstalledBy FROM Win32_QuickFixEngineering",
    );
    let flags = WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY;

    let enumerator: IEnumWbemClassObject = unsafe {
        services.ExecQuery(&wql, &query, flags, None)
    }
    .map_err(|e| UpdateError::Wmi(e.message()))?;

    let mut out: Vec<InstalledUpdate> = Vec::new();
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
            let hotfix_id = unsafe { read_property(obj, "HotFixID") };
            if hotfix_id.is_empty() {
                continue;
            }
            let description = unsafe { read_property(obj, "Description") };
            let installed_on = unsafe { read_property(obj, "InstalledOn") };
            let installed_by = unsafe { read_property(obj, "InstalledBy") };

            out.push(InstalledUpdate {
                hotfix_id,
                description,
                installed_on: format_date(&installed_on),
                installed_by,
            });
        }

        batch.iter_mut().for_each(|slot| *slot = None);
    }

    out.sort_by(|a, b| b.installed_on.cmp(&a.installed_on).then_with(|| {
        a.hotfix_id.to_lowercase().cmp(&b.hotfix_id.to_lowercase())
    }));
    Ok(out)
}
