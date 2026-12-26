// Windows services: enumeration, plus starting and stopping one.
//
// Listing opens the Service Control Manager with enumerate-only access, then
// best-effort opens each service with query-config access to read its start
// type and binary path. Services that cannot be opened (protected / access
// denied) still appear with an unknown start type and empty path.
//
// Start / stop is a middle-weight write: the user asked for it, so it is not
// refused on principle, but the outcome is the re-read state, never the return
// code. Stopping is asynchronous even when the call succeeds, so the caller gets
// what the service actually is afterwards and how long the wait took. Only a
// short list of services whose stop takes the machine down is refused outright;
// everything else is the user's call, with the consequence written in the
// confirmation rather than a hidden lock.

use serde::Serialize;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::System::Services::{
    CloseServiceHandle, ControlService, EnumServicesStatusW, OpenSCManagerW, OpenServiceW,
    QueryServiceConfigW, QueryServiceStatusEx, StartServiceW, ENUM_SERVICE_STATUSW,
    QUERY_SERVICE_CONFIGW, SC_MANAGER_CONNECT, SC_MANAGER_ENUMERATE_SERVICE, SC_STATUS_PROCESS_INFO,
    SERVICE_CONTINUE_PENDING, SERVICE_CONTROL_STOP, SERVICE_PAUSED,
    SERVICE_PAUSE_PENDING, SERVICE_QUERY_CONFIG, SERVICE_QUERY_STATUS, SERVICE_RUNNING,
    SERVICE_START, SERVICE_START_PENDING, SERVICE_STATE_ALL, SERVICE_STATUS, SERVICE_STATUS_PROCESS,
    SERVICE_STOP, SERVICE_STOPPED, SERVICE_STOP_PENDING, SERVICE_WIN32,
};

/// Services whose stop takes the session or the machine down and cannot be
/// brought back from this window. Refused in one place, so the button and the
/// backend can never disagree about which rows are protected.
pub const CRITICAL: &[&str] = &[
    "rpcss",
    "dcomlaunch",
    "rpceptmapper",
    "power",
    "plugplay",
    "profsvc",
    "systemeventsbroker",
    "brokerinfrastructure",
    "lsm",
    "samss",
    "gpsvc",
];

/// Whether `name` (internal service name) is on the no-stop list.
pub fn is_critical(name: &str) -> bool {
    let lower = name.to_lowercase();
    CRITICAL.iter().any(|c| c.to_lowercase() == lower)
}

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
    /// Whether this row refuses stop outright (`CRITICAL`). The list lives in
    /// this module so the UI badge and the backend guard read the same source.
    pub critical: bool,
    /// 这条服务的可执行文件名（小写，如 `winmgmt.exe`），由 `binary_path` 按
    /// 开机账同一套规则归一。体检页要按镜像名把慢应用指到服务行上，前端不重写
    /// 解析——两侧各写一遍必漂移。
    pub image: Option<String>,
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

        // Ask how much buffer the enumeration needs, then loop until the SCM has
        // nothing left. Two passes are not enough on a machine with many services:
        // the second call can still answer `ERROR_MORE_DATA` (234) when the first
        // pass under-estimated or a service appeared in between, and treating that
        // as a failure made the whole list read "有更多数据可用" instead of services.
        let mut bytes_needed: u32 = 0;
        let mut returned: u32 = 0;
        let mut resume: u32 = 0;
        let _ = EnumServicesStatusW(
            scm,
            SERVICE_WIN32,
            SERVICE_STATE_ALL,
            None,
            0,
            &mut bytes_needed,
            &mut returned,
            Some(&mut resume),
        );
        resume = 0;
        let mut capacity = bytes_needed.max(64 * 1024);

        let mut out: Vec<ServiceInfo> = Vec::new();
        loop {
            let mut buf = vec![0u8; capacity as usize];
            let mut produced: u32 = 0;
            let mut count: u32 = 0;
            let call = EnumServicesStatusW(
                scm,
                SERVICE_WIN32,
                SERVICE_STATE_ALL,
                Some(buf.as_mut_ptr() as *mut ENUM_SERVICE_STATUSW),
                capacity,
                &mut produced,
                &mut count,
                Some(&mut resume),
            );

            // On MORE_DATA the entries in the buffer are still valid, so parse
            // them and come back for the rest with a bigger buffer.
            let more = match call {
                Ok(()) => false,
                Err(e) if win32_code(&e) == 234 => true,
                Err(e) => {
                    let _ = CloseServiceHandle(scm);
                    return Err(e.message());
                }
            };

            let entries = std::slice::from_raw_parts(
                buf.as_ptr() as *const ENUM_SERVICE_STATUSW,
                count as usize,
            );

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

                // 镜像名先算好再 move：体检页靠它把慢应用指到这一行。
                let image = crate::modules::boot_perf::image_of(&binary_path);

                out.push(ServiceInfo {
                    name: name.clone(),
                    display_name,
                    state: state.to_string(),
                    start_type,
                    binary_path,
                    critical: is_critical(&name),
                    image,
                });
            }

            if more {
                capacity = produced.max(capacity.saturating_mul(2));
                continue;
            }
            if resume == 0 {
                break;
            }
        }

        let _ = CloseServiceHandle(scm);

        out.sort_by(|a, b| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()));
        Ok(out)
    }
}

/// What a start / stop left behind.
#[derive(Debug, Clone, Serialize)]
pub struct ServiceStateOutcome {
    /// Internal service name.
    pub name: String,
    /// Display name, so the receipt names the same row the user clicked.
    pub display_name: String,
    /// `start` or `stop`.
    pub action: String,
    /// State word before the call (`running` / `stopped` / `pending` / …).
    pub state_before: String,
    /// State word read back after the wait budget.
    pub state_after: String,
    /// True only when the re-read shows the state the caller asked for.
    pub applied: bool,
    /// How long the wait actually took, in milliseconds.
    pub waited_ms: u64,
}

/// Why a start / stop did not happen or did not land. `code` is what the UI
/// translates; `detail` is Windows' own words and may be empty.
#[derive(Debug, Clone, Serialize)]
pub struct ServiceFailure {
    pub code: String,
    pub detail: String,
}

impl ServiceFailure {
    fn new(code: &str, detail: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            detail: detail.into(),
        }
    }
}

/// So `run_blocking` can hand back a join failure without every command needing
/// its own wrapper.
impl From<String> for ServiceFailure {
    fn from(detail: String) -> Self {
        Self::new("failed", detail)
    }
}

/// Win32 error number of a `windows::core::Error`.
fn win32_code(e: &windows::core::Error) -> u32 {
    (e.code().0 as u32) & 0xFFFF
}

fn see(code: &str, detail: impl Into<String>) -> ServiceFailure {
    ServiceFailure::new(code, detail)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0u16]).collect()
}

/// State word for one open service handle, read straight from the SCM.
fn read_state(svc: windows::Win32::System::Services::SC_HANDLE) -> Option<String> {
    let mut status = SERVICE_STATUS_PROCESS::default();
    let buf = unsafe {
        std::slice::from_raw_parts_mut(
            &mut status as *mut SERVICE_STATUS_PROCESS as *mut u8,
            size_of::<SERVICE_STATUS_PROCESS>(),
        )
    };
    let mut needed: u32 = 0;
    let ok = unsafe {
        QueryServiceStatusEx(svc, SC_STATUS_PROCESS_INFO, Some(buf), &mut needed)
    };
    ok.ok().map(|_| state_label(status.dwCurrentState).to_string())
}

/// Start or stop `name`, then read the service back until it settles.
///
/// `want_running = true` starts a stopped service; `false` stops a running one.
/// The outcome carries the state the SCM reports after the wait, so a service
/// that answers "stop pending" forever cannot look like a success.
pub fn set_state(name: &str, want_running: bool) -> Result<ServiceStateOutcome, ServiceFailure> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(see("not_found", ""));
    }

    let row = query()
        .map_err(|e| see("failed", e))?
        .into_iter()
        .find(|s| s.name.eq_ignore_ascii_case(trimmed))
        .ok_or_else(|| see("not_found", ""))?;

    if !want_running && row.critical {
        return Err(see("critical", ""));
    }
    // Boot / system drivers only load at boot: stopping one cannot be undone
    // from this window, so they take the same refusal as the critical list.
    if !want_running && (row.start_type == "boot" || row.start_type == "system") {
        return Err(see("critical", ""));
    }
    if want_running && row.start_type == "disabled" {
        return Err(see("disabled", ""));
    }
    let already = if want_running {
        row.state == "running"
    } else {
        row.state == "stopped"
    };
    if already {
        return Err(see("same_state", ""));
    }

    let name_w = wide(trimmed);
    let scm = unsafe { OpenSCManagerW(None, None, SC_MANAGER_CONNECT) }
        .map_err(|e| see("denied", e.message()))?;

    let access = SERVICE_QUERY_CONFIG | SERVICE_QUERY_STATUS | SERVICE_START | SERVICE_STOP;

    let svc = match unsafe {
        OpenServiceW(
            scm,
            PCWSTR::from_raw(name_w.as_ptr()),
            access,
        )
    } {
        Ok(h) => h,
        Err(e) => {
            let _ = unsafe { CloseServiceHandle(scm) };
            return Err(match win32_code(&e) {
                2 => see("not_found", ""),
                5 => see("denied", e.message()),
                _ => see("failed", e.message()),
            });
        }
    };

    let before = read_state(svc).unwrap_or_else(|| row.state.clone());

    let issued = if want_running {
        unsafe { StartServiceW(svc, None) }.map_err(|e| e)
    } else {
        let mut status = SERVICE_STATUS::default();
        unsafe { ControlService(svc, SERVICE_CONTROL_STOP, &mut status) }.map_err(|e| e)
    };

    if let Err(e) = issued {
        let _ = unsafe { CloseServiceHandle(svc) };
        let _ = unsafe { CloseServiceHandle(scm) };
        return Err(match win32_code(&e) {
            5 => see("denied", e.message()),
            1058 => see("disabled", e.message()), // ERROR_SERVICE_DISABLED
            1052 => see("denied", e.message()),   // ERROR_SERVICE_CANNOT_ACCEPT_CTRL
            1060 => see("not_found", e.message()), // ERROR_SERVICE_DOES_NOT_EXIST
            1061 => see("busy", e.message()),     // ERROR_SERVICE_CANNOT_ACCEPT_CTRL (pending)
            _ => see("failed", e.message()),
        });
    }

    let wanted = if want_running { "running" } else { "stopped" };
    let mut waited = 0u64;
    let mut after = before.clone();
    let mut applied = false;
    while waited <= 8000 {
        after = read_state(svc).unwrap_or_else(|| after.clone());
        if after == wanted {
            applied = true;
            break;
        }
        if waited >= 8000 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
        waited += 250;
    }

    let _ = unsafe { CloseServiceHandle(svc) };
    let _ = unsafe { CloseServiceHandle(scm) };

    Ok(ServiceStateOutcome {
        name: row.name,
        display_name: row.display_name,
        action: if want_running { "start" } else { "stop" }.to_string(),
        state_before: before,
        state_after: after,
        applied,
        waited_ms: waited,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn critical_list_is_lowercase() {
        for name in CRITICAL {
            assert_eq!(*name, name.to_lowercase(), "{name} must be stored lowercase");
        }
    }

    #[test]
    fn critical_lookup_ignores_case() {
        assert!(is_critical("RpcSs"));
        assert!(is_critical("dcomlaunch"));
        assert!(!is_critical("Spooler"));
    }

    #[test]
    fn empty_name_is_refused_before_any_handle() {
        let err = set_state("  ", false).unwrap_err();
        assert_eq!(err.code, "not_found");
    }

    /// Real SCM smoke, run by hand: `cargo test real_scm_smoke -- --ignored --nocapture`.
    ///
    /// Never touches a service it could damage: the guarded row must come back
    /// `critical` before any handle is opened (that works without elevation),
    /// and the harmless row is only *asked* to stop — a non-elevated process gets
    /// `denied`, which is exactly the sentence the UI shows.
    #[test]
    #[ignore]
    fn real_scm_smoke() {
        let rows = query().expect("enumeration failed");
        println!("services: {}", rows.len());
        let guarded = rows.iter().filter(|s| s.critical).count();
        println!("guarded rows: {guarded}");
        assert!(rows.iter().any(|s| s.name.eq_ignore_ascii_case("RpcSs")));

        let refused = set_state("RpcSs", false).unwrap_err();
        println!("RpcSs stop -> {} / {}", refused.code, refused.detail);
        assert_eq!(refused.code, "critical");

        match set_state("W32Time", false) {
            Ok(out) => println!(
                "W32Time stop -> applied={} {} -> {} in {} ms",
                out.applied, out.state_before, out.state_after, out.waited_ms
            ),
            Err(fail) => println!("W32Time stop -> {} / {}", fail.code, fail.detail),
        }
    }
}
