// Installed updates (hotfixes): read-only enumeration via WMI.
//
// Query goes through the shared helper in `modules::wmi` (COM security blanket +
// enumerator loop live there). WQL over Win32_QuickFixEngineering -> read
// HotFixID / Description / InstalledOn / InstalledBy. Only properties are
// surfaced; no update is installed, removed, hidden or otherwise modified.

use super::wmi::{self, WmiError};
use serde::Serialize;
use thiserror::Error;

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

impl From<WmiError> for UpdateError {
    fn from(e: WmiError) -> Self {
        match e {
            WmiError::Com(m) => UpdateError::Com(m),
            WmiError::Wmi(m) => UpdateError::Wmi(m),
        }
    }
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

/// Enumerate installed hotfixes via WMI (`Win32_QuickFixEngineering`).
pub fn query() -> Result<Vec<InstalledUpdate>, UpdateError> {
    let rows = wmi::query(
        "SELECT HotFixID, Description, InstalledOn, InstalledBy FROM Win32_QuickFixEngineering",
    )?;

    let mut out: Vec<InstalledUpdate> = Vec::new();
    for obj in rows.iter() {
        let hotfix_id = unsafe { wmi::read_property(obj, "HotFixID") };
        if hotfix_id.is_empty() {
            continue;
        }
        let description = unsafe { wmi::read_property(obj, "Description") };
        let installed_on = unsafe { wmi::read_property(obj, "InstalledOn") };
        let installed_by = unsafe { wmi::read_property(obj, "InstalledBy") };

        out.push(InstalledUpdate {
            hotfix_id,
            description,
            installed_on: format_date(&installed_on),
            installed_by,
        });
    }

    out.sort_by(|a, b| {
        b.installed_on
            .cmp(&a.installed_on)
            .then_with(|| a.hotfix_id.to_lowercase().cmp(&b.hotfix_id.to_lowercase()))
    });
    Ok(out)
}
