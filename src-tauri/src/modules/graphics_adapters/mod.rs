// Graphics adapters: read-only enumeration via WMI.
//
// Query goes through the shared helper in `modules::wmi` (COM security blanket +
// enumerator loop live there). WQL over Win32_VideoController -> read Name /
// DriverVersion / VideoProcessor / VideoModeDescription / Status. Only
// properties are surfaced; no driver is installed, updated or removed.

use super::wmi::{self, WmiError};
use serde::Serialize;
use thiserror::Error;

/// One display adapter surfaced to the UI.
#[derive(Debug, Clone, Serialize)]
pub struct GraphicsAdapter {
    /// Adapter / product name.
    pub name: String,
    /// Driver version string; empty when unavailable.
    pub driver_version: String,
    /// GPU processor description; empty when unavailable.
    pub processor: String,
    /// Video mode description (resolution / color depth); empty when inactive.
    pub mode: String,
    /// Adapter status, e.g. `OK`; empty when unavailable.
    pub status: String,
}

#[derive(Debug, Error)]
pub enum AdapterError {
    #[error("COM initialize failed: {0}")]
    Com(String),
    #[error("WMI connect/query failed: {0}")]
    Wmi(String),
}

impl From<WmiError> for AdapterError {
    fn from(e: WmiError) -> Self {
        match e {
            WmiError::Com(m) => AdapterError::Com(m),
            WmiError::Wmi(m) => AdapterError::Wmi(m),
        }
    }
}

/// Enumerate display adapters via WMI (`Win32_VideoController`).
pub fn query() -> Result<Vec<GraphicsAdapter>, AdapterError> {
    let rows = wmi::query(
        "SELECT Name, DriverVersion, VideoProcessor, VideoModeDescription, Status FROM Win32_VideoController",
    )?;

    let mut out: Vec<GraphicsAdapter> = Vec::new();
    for obj in rows.iter() {
        let name = unsafe { wmi::read_property(obj, "Name") };
        if name.is_empty() {
            continue;
        }
        let driver_version = unsafe { wmi::read_property(obj, "DriverVersion") };
        let processor = unsafe { wmi::read_property(obj, "VideoProcessor") };
        let mode = unsafe { wmi::read_property(obj, "VideoModeDescription") };
        let status = unsafe { wmi::read_property(obj, "Status") };

        out.push(GraphicsAdapter {
            name,
            driver_version,
            processor,
            mode,
            status,
        });
    }

    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(out)
}
