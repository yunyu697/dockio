use serde::Serialize;
use thiserror::Error;
use windows::core::PCWSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::{
    SHQUERYRBINFO, SHQueryRecycleBinW, SHEmptyRecycleBinW, SHERB_NOCONFIRMATION,
    SHERB_NOPROGRESSUI, SHERB_NOSOUND,
};

/// Recycle Bin totals across all drives.
#[derive(Debug, Clone, Serialize)]
pub struct RecycleBinInfo {
    pub size_bytes: i64,
    pub item_count: i64,
}

#[derive(Debug, Error)]
pub enum RecycleBinError {
    #[error("Win32 call failed: {0}")]
    Win32(String),
}

fn check(hr: windows::core::Result<()>) -> Result<(), RecycleBinError> {
    hr.map_err(|e| RecycleBinError::Win32(e.message()))
}

/// Query total size and item count of the Recycle Bin (all drives).
pub fn query() -> Result<RecycleBinInfo, RecycleBinError> {
    let mut info = SHQUERYRBINFO {
        cbSize: size_of::<SHQUERYRBINFO>() as u32,
        i64Size: 0,
        i64NumItems: 0,
    };

    // Null root path aggregates every drive.
    check(unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut info) })?;

    Ok(RecycleBinInfo {
        size_bytes: info.i64Size,
        item_count: info.i64NumItems,
    })
}

/// Empty the Recycle Bin silently. Returns the snapshot taken before cleanup.
pub fn empty() -> Result<RecycleBinInfo, RecycleBinError> {
    let before = query()?;

    let flags: u32 = SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND;
    check(unsafe { SHEmptyRecycleBinW(Some(HWND::default()), PCWSTR::null(), flags) })?;

    Ok(before)
}
