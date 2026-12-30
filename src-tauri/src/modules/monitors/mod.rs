// Desktop monitors: read-only enumeration via WMI.
//
// Query goes through the shared helper in `modules::wmi` (COM security blanket +
// enumerator loop live there). WQL over Win32_DesktopMonitor -> read Name /
// MonitorManufacturer / MonitorType. The attached display adapters are covered
// by the graphics_adapters module. Only properties are surfaced; no display
// setting is changed.

use super::wmi::{self, WmiError};
use serde::Serialize;
use thiserror::Error;

/// One attached monitor surfaced to the UI.
#[derive(Debug, Clone, Serialize)]
pub struct Monitor {
    /// Monitor name / description.
    pub name: String,
    /// Manufacturer label; empty or a generic placeholder when unavailable.
    pub manufacturer: String,
    /// Monitor type description; empty when unavailable.
    pub kind: String,
}

#[derive(Debug, Error)]
pub enum MonitorError {
    #[error("COM initialize failed: {0}")]
    Com(String),
    #[error("WMI connect/query failed: {0}")]
    Wmi(String),
}

impl From<WmiError> for MonitorError {
    fn from(e: WmiError) -> Self {
        match e {
            WmiError::Com(m) => MonitorError::Com(m),
            WmiError::Wmi(m) => MonitorError::Wmi(m),
        }
    }
}

/// Enumerate attached monitors via WMI (`Win32_DesktopMonitor`).
pub fn query() -> Result<Vec<Monitor>, MonitorError> {
    let rows = wmi::query(
        "SELECT Name, MonitorManufacturer, MonitorType FROM Win32_DesktopMonitor",
    )?;

    let mut out: Vec<Monitor> = Vec::new();
    for obj in rows.iter() {
        let name = unsafe { wmi::read_property(obj, "Name") };
        if name.is_empty() {
            continue;
        }
        let manufacturer = unsafe { wmi::read_property(obj, "MonitorManufacturer") };
        let kind = unsafe { wmi::read_property(obj, "MonitorType") };

        out.push(Monitor {
            name,
            manufacturer,
            kind,
        });
    }

    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(out)
}
