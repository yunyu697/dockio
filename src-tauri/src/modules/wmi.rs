// WMI 公共入口：只读查询本机 `ROOT\CIMV2`。
//
// 七处 WMI 查询（installed_updates / network_shares / monitors / memory_modules /
// disk_drives / graphics_adapters / sensors 的 ACPI 热区）原先各自抄了一份骨架，
// 两处错也一起抄了七遍：
//   1. `ConnectServer` 之后没给 `IWbemServices` 设代理安全毯（CoSetProxyBlanket），
//      枚举时 `Next` 直接回 0x80041003（WBEM_E_ACCESS_DENIED）；
//   2. 循环先判 `hr != 0` 再读这一批，而最后一批 `Next` 回的是 WBEM_S_FALSE（0x1）
//      同时 `returned` 仍有对象——先判就提前 break，错误又被吞成空列表。
// 现在只留这一份：设毯 + 先读结果再判 hr；除 S_OK / WBEM_S_FALSE 外的 HRESULT 一律上抛，
// 不再冒充「本机没有」。

use thiserror::Error;
use windows::core::{BSTR, PCWSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
use windows::Win32::System::Variant::{VariantClear, VARIANT, VT_BSTR};
use windows::Win32::System::Wmi::{
    IEnumWbemClassObject, IWbemClassObject, IWbemLocator, IWbemServices, WBEM_FLAG_FORWARD_ONLY,
    WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_INFINITE, WBEM_S_FALSE, WBEM_S_NO_ERROR, WbemLocator,
};

#[derive(Debug, Error)]
pub enum WmiError {
    #[error("COM initialize failed: {0}")]
    Com(String),
    #[error("WMI connect/query failed: {0}")]
    Wmi(String),
}

/// RAII COM apartment initializer for the calling thread.
struct ComGuard;

impl ComGuard {
    fn init() -> Result<Self, WmiError> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        hr.ok().map_err(|e| WmiError::Com(e.message()))?;
        Ok(Self)
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0u16]).collect()
}

/// Read a VT_BSTR property from a WMI object; empty for any other type.
pub unsafe fn variant_string(v: &VARIANT) -> String {
    let inner = &*v.Anonymous.Anonymous;
    if inner.vt != VT_BSTR {
        return String::new();
    }
    let b = &*inner.Anonymous.bstrVal;
    String::from_utf16_lossy(b)
}

/// Read one named BSTR property; clears the local VARIANT before returning.
pub unsafe fn read_property(obj: &IWbemClassObject, name: &str) -> String {
    let mut var = VARIANT::default();
    let name_w = wide(name);
    let hr = obj.Get(PCWSTR::from_raw(name_w.as_ptr()), 0, &mut var, None, None);
    if hr.is_err() {
        return String::new();
    }
    let value = variant_string(&var);
    let _ = VariantClear(&mut var);
    value
}

/// 一次查询拿到的行，连同维持它们存活的 COM 房间。
///
/// 字段顺序就是析构顺序：`rows` 里的 `IWbemClassObject` 指针必须在 `CoUninitialize`
/// 之前释放；反过来（先反初始化、后放行）在真机上直接 0xC0000005。
pub struct WmiRows {
    rows: Vec<IWbemClassObject>,
    _guard: ComGuard,
}

impl WmiRows {
    pub fn iter(&self) -> std::slice::Iter<'_, IWbemClassObject> {
        self.rows.iter()
    }
}

/// Run a WQL `SELECT` against the local `ROOT\CIMV2` namespace and return every row.
///
/// The rows of a batch are taken out before the HRESULT of `Next` is judged: the final
/// batch comes back as WBEM_S_FALSE with `returned` still non-zero. A failure inside
/// `Next` other than S_OK / WBEM_S_FALSE is surfaced as `WmiError::Wmi` with the
/// HRESULT, never as an empty list.
pub fn query(wql: &str) -> Result<WmiRows, WmiError> {
    let guard = ComGuard::init()?;

    let locator: IWbemLocator = unsafe { CoCreateInstance(&WbemLocator, None, CLSCTX_ALL) }
        .map_err(|e| WmiError::Com(e.message()))?;

    let namespace = BSTR::from("ROOT\\CIMV2");
    let empty = BSTR::new();
    let services: IWbemServices = unsafe {
        locator.ConnectServer(&namespace, &empty, &empty, &empty, 0, &empty, None)
    }
    .map_err(|e| WmiError::Wmi(e.message()))?;

    // Without this the proxy on IWbemServices is anonymous and Next returns
    // WBEM_E_ACCESS_DENIED (0x80041003).
    unsafe {
        CoSetProxyBlanket(
            &services,
            RPC_C_AUTHN_WINNT,
            RPC_C_AUTHZ_NONE,
            PCWSTR::null(),
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        )
    }
    .map_err(|e| {
        WmiError::Wmi(format!(
            "CoSetProxyBlanket 0x{:08X}: {}",
            e.code().0 as u32,
            e.message()
        ))
    })?;

    let language = BSTR::from("WQL");
    let text = BSTR::from(wql);
    let flags = WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY;
    let enumerator: IEnumWbemClassObject =
        unsafe { services.ExecQuery(&language, &text, flags, None) }
            .map_err(|e| WmiError::Wmi(e.message()))?;

    let mut rows: Vec<IWbemClassObject> = Vec::new();
    let mut batch = [const { None }; 16];
    loop {
        let mut returned: u32 = 0;
        let hr = unsafe { enumerator.Next(WBEM_INFINITE, &mut batch, &mut returned) };
        let take = (returned as usize).min(batch.len());
        for slot in batch.iter_mut().take(take) {
            if let Some(obj) = slot.take() {
                rows.push(obj);
            }
        }
        if hr.0 == WBEM_S_FALSE.0 {
            break;
        }
        if hr.0 != WBEM_S_NO_ERROR.0 {
            return Err(WmiError::Wmi(format!(
                "IEnumWbemClassObject::Next 0x{:08X}: {}",
                hr.0 as u32,
                hr.message()
            )));
        }
        if returned == 0 {
            break;
        }
    }

    // 本函数里的临时 COM 对象（enumerator / services / locator）在 return 时先于
    // guard 析构；拿出去的行由 WmiRows 保住房间，直到调用方用完为止。
    drop(enumerator);
    drop(services);
    drop(locator);
    Ok(WmiRows { rows, _guard: guard })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 真机冒烟：本机一定有的类（显卡）必须能读出至少一行，且读到的字段非空。
    /// 这个测试就是为了拦住「错误被吞成空列表」——
    /// 以前 `Next` 回 0x80041003 也会被当成「本机没有」，测试照样绿，所以这里断言非空。
    #[test]
    fn real_query_returns_rows_and_fields() {
        let rows = query("SELECT Name FROM Win32_VideoController").expect("WMI query must not fail");
        let first = rows.iter().next().expect("Win32_VideoController returned no rows");
        let name = unsafe { read_property(first, "Name") };
        assert!(!name.is_empty(), "first video controller has empty Name");
    }

    /// 不存在的类必须报错而不是静默回空列表。
    #[test]
    fn unknown_class_is_an_error_not_an_empty_list() {
        let res = query("SELECT Name FROM Win32_NoSuchClassForDockioTest");
        assert!(res.is_err(), "querying a nonexistent class must fail loudly");
    }
}
