// Power schemes: read-only enumeration of registered power plans via PowrProf.
//
// Path: PowerGetActiveScheme (active GUID) -> PowerEnumerate(ACCESS_SCHEME) for
// every registered scheme -> PowerReadFriendlyName for the display label.
// Schemes are never activated, created, deleted or modified here.

use serde::Serialize;
use windows::core::GUID;
use windows::Win32::Foundation::{ERROR_SUCCESS, HLOCAL, LocalFree};
use windows::Win32::System::Power::{
    PowerEnumerate, PowerGetActiveScheme, PowerReadFriendlyName, ACCESS_SCHEME,
};

/// One registered power plan surfaced to the frontend.
#[derive(Debug, Clone, Serialize)]
pub struct PowerScheme {
    /// Uppercase GUID, e.g. `381B4222-F694-41F0-9685-FF5BB260DF2E`.
    pub guid: String,
    /// Localized friendly name (falls back to the GUID when unavailable).
    pub name: String,
    /// Whether this plan is the currently active scheme.
    pub active: bool,
}

fn guid_text(g: &GUID) -> String {
    format!(
        "{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
        g.data1,
        g.data2,
        g.data3,
        g.data4[0],
        g.data4[1],
        g.data4[2],
        g.data4[3],
        g.data4[4],
        g.data4[5],
        g.data4[6],
        g.data4[7],
    )
}

/// Read the localized friendly name for one scheme GUID; empty on failure.
fn friendly_name(guid: &GUID) -> String {
    unsafe {
        let mut size: u32 = 0;
        let _ = PowerReadFriendlyName(None, Some(guid), None, None, None, &mut size);
        if size == 0 {
            return String::new();
        }
        let chars = (size / 2) as usize;
        let mut buf = vec![0u16; chars];
        let err = PowerReadFriendlyName(
            None,
            Some(guid),
            None,
            None,
            Some(buf.as_mut_ptr() as *mut u8),
            &mut size,
        );
        if err != ERROR_SUCCESS {
            return String::new();
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end])
    }
}

/// Enumerate registered power plans and mark the active one.
pub fn query() -> Vec<PowerScheme> {
    // Active scheme GUID; the returned buffer is LocalFree'd below.
    let mut active_ptr: *mut GUID = std::ptr::null_mut();
    let err = unsafe { PowerGetActiveScheme(None, &mut active_ptr) };
    let active: Option<GUID> = if err == ERROR_SUCCESS && !active_ptr.is_null() {
        let guid = unsafe { &*active_ptr };
        let copied = *guid;
        unsafe { LocalFree(Some(HLOCAL(active_ptr as *mut std::ffi::c_void))) };
        Some(copied)
    } else {
        None
    };

    let mut out: Vec<PowerScheme> = Vec::new();
    let mut index: u32 = 0;

    loop {
        // First pass: query the required buffer size (GUID = 16 bytes).
        let mut size: u32 = 0;
        let err = unsafe {
            PowerEnumerate(None, None, None, ACCESS_SCHEME, index, None, &mut size)
        };
        if err != ERROR_SUCCESS {
            break;
        }

        let mut buf = vec![0u8; size as usize];
        let err = unsafe {
            PowerEnumerate(
                None,
                None,
                None,
                ACCESS_SCHEME,
                index,
                Some(buf.as_mut_ptr()),
                &mut size,
            )
        };
        if err != ERROR_SUCCESS {
            break;
        }

        let guid = unsafe { &*(buf.as_ptr() as *const GUID) };
        let name = {
            let raw = friendly_name(guid);
            if raw.trim().is_empty() {
                guid_text(guid)
            } else {
                raw
            }
        };
        let is_active = active.map(|a| a == *guid).unwrap_or(false);

        out.push(PowerScheme {
            guid: guid_text(guid),
            name,
            active: is_active,
        });
        index += 1;
    }

    out.sort_by(|a, b| {
        b.active
            .cmp(&a.active)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}
