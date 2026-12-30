// Physical disk drives: read-only enumeration via WMI.
//
// Query goes through the shared helper in `modules::wmi` (COM security blanket +
// enumerator loop live there). WQL over Win32_DiskDrive -> read Model /
// InterfaceType / SerialNumber / Status. Logical volumes are covered by the
// disk_volumes module; this one surfaces the underlying physical disks. Only
// properties are surfaced; no disk is partitioned, formatted or touched.

use super::wmi::{self, WmiError};
use serde::Serialize;
use thiserror::Error;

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

impl From<WmiError> for DriveError {
    fn from(e: WmiError) -> Self {
        match e {
            WmiError::Com(m) => DriveError::Com(m),
            WmiError::Wmi(m) => DriveError::Wmi(m),
        }
    }
}

/// Enumerate physical disk drives via WMI (`Win32_DiskDrive`).
pub fn query() -> Result<Vec<DiskDrive>, DriveError> {
    let rows = wmi::query("SELECT Model, InterfaceType, SerialNumber, Status FROM Win32_DiskDrive")?;

    let mut out: Vec<DiskDrive> = Vec::new();
    for obj in rows.iter() {
        let model = unsafe { wmi::read_property(obj, "Model") };
        if model.is_empty() {
            continue;
        }
        let interface = unsafe { wmi::read_property(obj, "InterfaceType") };
        let serial = unsafe { wmi::read_property(obj, "SerialNumber") };
        let status = unsafe { wmi::read_property(obj, "Status") };

        out.push(DiskDrive {
            model,
            interface,
            serial,
            status,
        });
    }

    out.sort_by(|a, b| a.model.to_lowercase().cmp(&b.model.to_lowercase()));
    Ok(out)
}
