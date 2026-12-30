// Network shares: read-only enumeration via WMI.
//
// Query goes through the shared helper in `modules::wmi` (COM security blanket +
// enumerator loop live there). WQL over Win32_Share -> read Name / Path /
// Description / Status. The numeric share type is not surfaced this round. Only
// properties are surfaced; no share is created, modified or removed.

use super::wmi::{self, WmiError};
use serde::Serialize;
use thiserror::Error;

/// One network share surfaced to the UI.
#[derive(Debug, Clone, Serialize)]
pub struct NetworkShare {
    /// Share name, e.g. `C$` or `Data1`.
    pub name: String,
    /// Local path the share maps to; empty for IPC shares.
    pub path: String,
    /// Share description / comment; empty when unavailable.
    pub description: String,
    /// Share status, e.g. `OK`; empty when unavailable.
    pub status: String,
}

#[derive(Debug, Error)]
pub enum ShareError {
    #[error("COM initialize failed: {0}")]
    Com(String),
    #[error("WMI connect/query failed: {0}")]
    Wmi(String),
}

impl From<WmiError> for ShareError {
    fn from(e: WmiError) -> Self {
        match e {
            WmiError::Com(m) => ShareError::Com(m),
            WmiError::Wmi(m) => ShareError::Wmi(m),
        }
    }
}

/// Enumerate local network shares via WMI (`Win32_Share`).
pub fn query() -> Result<Vec<NetworkShare>, ShareError> {
    let rows = wmi::query("SELECT Name, Path, Description, Status FROM Win32_Share")?;

    let mut out: Vec<NetworkShare> = Vec::new();
    for obj in rows.iter() {
        let name = unsafe { wmi::read_property(obj, "Name") };
        if name.is_empty() {
            continue;
        }
        let path = unsafe { wmi::read_property(obj, "Path") };
        let description = unsafe { wmi::read_property(obj, "Description") };
        let status = unsafe { wmi::read_property(obj, "Status") };

        out.push(NetworkShare {
            name,
            path,
            description,
            status,
        });
    }

    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(out)
}
