// Windows service enumeration (read-only).
//
// Opens the Service Control Manager with enumerate-only access, lists every
// Win32 service and its current state, then best-effort opens each service
// with query-config access to read its start type and binary path. Services
// that cannot be opened (protected / access denied) still appear with an
// unknown start type and empty path. This module never starts, stops,
// disables or deletes a service.

use serde::Serialize;
use windows::core::PWSTR;
use windows::Win32::System::Services::{
    CloseServiceHandle, EnumServicesStatusW, OpenSCManagerW, OpenServiceW,
    QueryServiceConfigW, ENUM_SERVICE_STATUSW, QUERY_SERVICE_CONFIGW,
    SC_MANAGER_ENUMERATE_SERVICE, SERVICE_CONTINUE_PENDING, SERVICE_PAUSED,
    SERVICE_PAUSE_PENDING, SERVICE_QUERY_CONFIG, SERVICE_RUNNING, SERVICE_START_PENDING,
    SERVICE_STATE_ALL, SERVICE_STOPPED, SERVICE_STOP_PENDING, SERVICE_WIN32,
};

/// One registered Windows service surfaced to the UI.
#[derive(Debug, Clone, Serialize)]
pub struct ServiceInfo {
    /// Internal service name (registry key under Services).
    pub name: String,
    /// Human-readable display name.
    pub display_name: String,
    /// `running` | `stopped` | `pending` | `paused` | `unknown`.
    pub state: String,
    /// `boot` | `system` | `auto` | `demand` | `disabled` | `unknown`.
    pub start_type: String,
    /// Configured binary path; empty when it could not be read.
    pub binary_path: String,
}

unsafe fn pwstr_to_string(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while *p.0.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p.0, len))
}

fn state_label(state: windows::Win32::System::Services::SERVICE_STATUS_CURRENT_STATE) -> &'static str {
    if state == SERVICE_RUNNING {
        "running"
    } else if state == SERVICE_STOPPED {
        "stopped"
    } else if state == SERVICE_PAUSED {
        "paused"
    } else if state == SERVICE_START_PENDING
        || state == SERVICE_STOP_PENDING
        || state == SERVICE_CONTINUE_PENDING
        || state == SERVICE_PAUSE_PENDING
    {
        "pending"
    } else {
        "unknown"
    }
}

fn start_type_label(code: u32) -> &'static str {
    match code {
        0 => "boot",
        1 => "system",
        2 => "auto",
        3 => "demand",
        4 => "disabled",
        _ => "unknown",
    }
}

/// List all registered Win32 services with their state and config.
pub fn query() -> Result<Vec<ServiceInfo>, String> {
    unsafe {
        let scm = OpenSCManagerW(None, None, SC_MANAGER_ENUMERATE_SERVICE)
            .map_err(|e| e.message())?;

        // First pass: ask how much buffer the enumeration needs.
        let mut bytes_needed: u32 = 0;
        let mut returned: u32 = 0;
        let mut resume: u32 = 0;
        EnumServicesStatusW(
            scm,
            SERVICE_WIN32,
            SERVICE_STATE_ALL,
            None,
            0,
            &mut bytes_needed,
            &mut returned,
            Some(&mut resume),
        )
        .map_err(|e| e.message())?;

        // Second pass: allocate the requested buffer and enumerate for real.
        let mut buf = vec![0u8; bytes_needed as usize];
        EnumServicesStatusW(
            scm,
            SERVICE_WIN32,
            SERVICE_STATE_ALL,
            Some(buf.as_mut_ptr() as *mut ENUM_SERVICE_STATUSW),
            bytes_needed,
            &mut bytes_needed,
            &mut returned,
            Some(&mut resume),
        )
        .map_err(|e| e.message())?;

        let entries = std::slice::from_raw_parts(
            buf.as_ptr() as *const ENUM_SERVICE_STATUSW,
            returned as usize,
        );

        let mut out = Vec::with_capacity(returned as usize);
        for entry in entries {
            let name = pwstr_to_string(entry.lpServiceName);
            let display_name = pwstr_to_string(entry.lpDisplayName);
            let state = state_label(entry.ServiceStatus.dwCurrentState);

            let mut start_type = "unknown".to_string();
            let mut binary_path = String::new();

            let name_wide: Vec<u16> = name.encode_utf16().chain([0u16]).collect();
            if let Ok(svc) = OpenServiceW(
                scm,
                windows::core::PCWSTR::from_raw(name_wide.as_ptr()),
                SERVICE_QUERY_CONFIG,
            ) {
                let mut config = QUERY_SERVICE_CONFIGW::default();
                let mut needed: u32 = 0;
                if QueryServiceConfigW(svc, Some(&mut config), size_of::<QUERY_SERVICE_CONFIGW>() as u32, &mut needed).is_ok()
                {
                    start_type = start_type_label(config.dwStartType.0).to_string();
                    binary_path = pwstr_to_string(config.lpBinaryPathName);
                }
                let _ = CloseServiceHandle(svc);
            }

            out.push(ServiceInfo {
                name,
                display_name,
                state: state.to_string(),
                start_type,
                binary_path,
            });
        }

        let _ = CloseServiceHandle(scm);

        out.sort_by(|a, b| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()));
        Ok(out)
    }
}
