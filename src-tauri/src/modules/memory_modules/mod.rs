// Physical memory modules: read-only enumeration via WMI.
//
// Query goes through the shared helper in `modules::wmi` (COM security blanket +
// enumerator loop live there). WQL over Win32_PhysicalMemory -> read
// Manufacturer / PartNumber / SerialNumber / DeviceLocator. Total physical
// memory is covered by the system_info module; this one surfaces the per-stick
// detail. Only properties are surfaced; no memory is configured or modified.

use super::wmi::{self, WmiError};
use serde::Serialize;
use thiserror::Error;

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

impl From<WmiError> for ModuleError {
    fn from(e: WmiError) -> Self {
        match e {
            WmiError::Com(m) => ModuleError::Com(m),
            WmiError::Wmi(m) => ModuleError::Wmi(m),
        }
    }
}

/// Enumerate physical memory modules via WMI (`Win32_PhysicalMemory`).
pub fn query() -> Result<Vec<MemoryModule>, ModuleError> {
    let rows = wmi::query(
        "SELECT Manufacturer, PartNumber, SerialNumber, DeviceLocator FROM Win32_PhysicalMemory",
    )?;

    let mut out: Vec<MemoryModule> = Vec::new();
    for obj in rows.iter() {
        let manufacturer = unsafe { wmi::read_property(obj, "Manufacturer") };
        let part_number = unsafe { wmi::read_property(obj, "PartNumber") };
        let serial = unsafe { wmi::read_property(obj, "SerialNumber") };
        let slot = unsafe { wmi::read_property(obj, "DeviceLocator") };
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

    out.sort_by(|a, b| a.slot.to_lowercase().cmp(&b.slot.to_lowercase()));
    Ok(out)
}
