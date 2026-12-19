// Power schemes: enumeration of registered power plans via PowrProf, plus the
// one write path that switches the active plan.
//
// Read path: PowerGetActiveScheme (active GUID) -> PowerEnumerate(ACCESS_SCHEME)
// for every registered scheme -> PowerReadFriendlyName for the display label.
//
// Write path: `activate` parses the GUID the row carried, calls
// PowerSetActiveScheme, then re-reads the active GUID instead of trusting the
// return code alone — a policy-locked machine can accept the call and keep the
// old plan, and the receipt must say which plan is actually active.

use serde::Serialize;
use windows::core::GUID;
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, HLOCAL,
    LocalFree,
};
use windows::Win32::System::Power::{
    PowerEnumerate, PowerGetActiveScheme, PowerReadFriendlyName, PowerSetActiveScheme, ACCESS_SCHEME,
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
        // PowerEnumerate reports the size together with ERROR_MORE_DATA (234) on
        // this pass, never ERROR_SUCCESS, so only that pair may continue.
        let mut size: u32 = 0;
        let err = unsafe {
            PowerEnumerate(None, None, None, ACCESS_SCHEME, index, None, &mut size)
        };
        if err == ERROR_NO_MORE_ITEMS || size == 0 {
            break;
        }
        if err != ERROR_SUCCESS && err != ERROR_MORE_DATA {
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

/// What the caller got for its click: which plan was active before, and which
/// plan the machine reports as active afterwards.
#[derive(Debug, Clone, Serialize)]
pub struct ActivateOutcome {
    /// GUID of the plan the user picked.
    pub guid: String,
    /// Friendly name of the picked plan (GUID when Windows has no label).
    pub name: String,
    /// GUID that was active before the switch.
    pub active_before: String,
    /// GUID the machine reports as active after the switch.
    pub active_after: String,
    /// True only when `active_after` is the plan that was asked for.
    pub applied: bool,
}

/// Parse `XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX` (case-insensitive).
pub(crate) fn parse_guid(text: &str) -> Result<GUID, String> {
    let t = text.trim();
    let bad = || format!("电源方案标识不是合法的 GUID：{t}");
    let groups: Vec<&str> = t.split('-').collect();
    if groups.len() != 5
        || groups[0].len() != 8
        || groups[1].len() != 4
        || groups[2].len() != 4
        || groups[3].len() != 4
        || groups[4].len() != 12
    {
        return Err(bad());
    }
    let hex = |s: &str| u32::from_str_radix(s, 16).map_err(|_| bad());
    let data1 = hex(groups[0])?;
    let data2 = hex(groups[1])? as u16;
    let data3 = hex(groups[2])? as u16;
    let mut data4 = [0u8; 8];
    let tail: String = format!("{}{}", groups[3], groups[4]);
    for i in 0..8 {
        data4[i] = u8::from_str_radix(&tail[i * 2..i * 2 + 2], 16).map_err(|_| bad())?;
    }
    Ok(GUID {
        data1,
        data2,
        data3,
        data4,
    })
}

fn active_guid() -> Option<String> {
    let mut ptr: *mut GUID = std::ptr::null_mut();
    let err = unsafe { PowerGetActiveScheme(None, &mut ptr) };
    if err != ERROR_SUCCESS || ptr.is_null() {
        return None;
    }
    let copied = unsafe { *(ptr as *const GUID) };
    unsafe { LocalFree(Some(HLOCAL(ptr as *mut std::ffi::c_void))) };
    Some(guid_text(&copied))
}

/// Switch the active power plan to `guid_text`, then report what Windows says
/// is active now.
///
/// Refusals are specific on purpose: `ERROR_ACCESS_DENIED` means the machine
/// needs an elevated Dockio, and a successful call with an unchanged active
/// GUID means a policy is holding the plan — both are different problems for
/// the user, so they get different sentences.
pub fn activate(guid_text_in: &str) -> Result<ActivateOutcome, String> {
    let guid = parse_guid(guid_text_in)?;
    let wanted = guid_text(&guid);

    let plans = query();
    let plan = plans.iter().find(|p| p.guid.eq_ignore_ascii_case(&wanted));
    let name = plan
        .map(|p| p.name.clone())
        .unwrap_or_else(|| wanted.clone());

    if plan.map(|p| p.active).unwrap_or(false) {
        return Err(format!("{name} 已经是当前活动方案，不需要再切换"));
    }

    let before = active_guid().unwrap_or_default();

    let err = unsafe { PowerSetActiveScheme(None, Some(&guid as *const GUID)) };
    if err == ERROR_ACCESS_DENIED {
        return Err(
            "权限不足：切换电源方案需要以管理员身份运行 Dockio（系统策略也可能拒绝）".into(),
        );
    }
    if err != ERROR_SUCCESS {
        return Err(format!("切换电源方案失败：Windows 返回错误码 {}", err.0));
    }

    // Trust the readback, not the return code.
    let after = active_guid().unwrap_or_default();
    let applied = after.eq_ignore_ascii_case(&wanted);

    Ok(ActivateOutcome {
        guid: wanted,
        name,
        active_before: before,
        active_after: after,
        applied,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_balanced_guid() {
        let g = parse_guid("381B4222-F694-41F0-9685-FF5BB260DF2E").expect("guid");
        assert_eq!(guid_text(&g), "381B4222-F694-41F0-9685-FF5BB260DF2E");
    }

    #[test]
    fn rejects_malformed_guids() {
        for bad in [
            "",
            "381B4222",
            "381B4222-F694-41F0-9685",
            "381B4222-F694-41F0-9685-FF5BB260DF2",
            "ZZZZZZZZ-F694-41F0-9685-FF5BB260DF2E",
        ] {
            assert!(parse_guid(bad).is_err(), "{bad} must not parse");
        }
    }

    #[test]
    fn refuses_the_plan_that_is_already_active() {
        let plans = query();
        let active = plans.iter().find(|p| p.active);
        if let Some(plan) = active {
            let err = activate(&plan.guid).unwrap_err();
            assert!(err.contains("已经是当前活动方案"), "{err}");
        }
    }

    /// Real switch, then restore. Ignored by default: it changes the plan the
    /// machine is running on for a moment, which no other test should do.
    #[ignore]
    #[test]
    fn switches_to_another_plan_and_restores() {
        let plans = query();
        let before = plans.iter().find(|p| p.active).map(|p| p.guid.clone());
        let before = before.expect("an active plan");
        let other = plans
            .iter()
            .find(|p| !p.active)
            .map(|p| p.guid.clone())
            .expect("a second plan to switch to");

        let out = activate(&other).expect("activate");
        println!(
            "activated {} before={} after={} applied={}",
            out.name, out.active_before, out.active_after, out.applied
        );
        assert!(out.applied, "readback must show the new plan");
        assert_eq!(out.active_before, before);

        let back = activate(&before).expect("restore");
        assert!(back.applied);
        assert_eq!(back.active_after, before);
    }
}
