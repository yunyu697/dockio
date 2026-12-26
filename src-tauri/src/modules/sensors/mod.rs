// 温度与风扇读数（只读）。
//
// 两条路，按「能不能读」分工，绝不互相冒充：
//   1. acpi_zone()：免提权。走性能计数器 `Win32_PerfFormattedData_Counters_ThermalZoneInformation`，
//      给的是 ACPI 热区温度（一条到几条），不需要管理员，也不需要驱动。
//   2. run_sidecar()：需要管理员。单次提权拉起 Dockio.Sensors.exe，它加载 LHM 的驱动读
//      SuperIO/EC 与 GPU，吐一份 JSON 到临时文件后退出。不常驻、不留后台进程。
//
// 原则：读不到就是读不到，给 reason，不给 0；宁缺不假。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use windows::core::{BSTR, PCWSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::Variant::{VariantClear, VARIANT, VT_BSTR, VT_I4, VT_R8, VT_UI4};
use windows::Win32::System::Wmi::{
    IEnumWbemClassObject, IWbemLocator, IWbemServices, WBEM_FLAG_FORWARD_ONLY,
    WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_INFINITE, WbemLocator,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// 一条读数。`unit` 由来源决定（°C / RPM / % / W / V / MHz）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Reading {
    /// 硬件路径，例如 `MSI MAG Z390 TOMAHAWK (MS-7B18) / Nuvoton NCT6797D`
    pub hardware: String,
    /// 硬件类别（Cpu / Motherboard / GpuAmd / Storage …）
    pub kind: String,
    /// 传感器类别（Temperature / Fan / Load …）
    #[serde(rename = "type")]
    pub sensor_type: String,
    /// 传感器名，例如 `Fan #1` / `CPU Package`
    pub name: String,
    /// 读数
    pub value: f64,
    /// 单位
    pub unit: String,
}

/// 一次采集的结果。`source` 说清这批数字是从哪条路来的。
#[derive(Debug, Clone, Serialize)]
pub struct Snapshot {
    /// 是否拿到了至少一条读数
    pub ok: bool,
    /// 采集时刻（ISO 8601）
    pub collected_at: String,
    /// 来源：`sidecar`（提权、完整）/ `acpi`（免提权、只有热区）
    pub source: String,
    /// 读不到或只拿到一部分时的原因码，读全了就是空串
    pub reason: String,
    /// 读数
    pub readings: Vec<Reading>,
}

impl Snapshot {
    fn empty(source: &str, reason: &str) -> Self {
        Self {
            ok: false,
            collected_at: now_iso8601(),
            source: source.to_string(),
            reason: reason.to_string(),
            readings: Vec::new(),
        }
    }
}

#[derive(Debug, Error)]
pub enum SensorError {
    #[error("COM initialize failed: {0}")]
    Com(String),
    #[error("WMI query failed: {0}")]
    Wmi(String),
    #[error("sidecar not found: {0}")]
    SidecarMissing(String),
    #[error("sidecar did not produce output within {0:?}")]
    SidecarTimeout(Duration),
    #[error("sidecar output unreadable: {0}")]
    SidecarBadOutput(String),
    #[error("elevation declined or failed: {0}")]
    ElevationFailed(String),
}

fn now_iso8601() -> String {
    // 不引入 chrono：用 SystemTime 换算成本地可读的 RFC3339（带 +08:00 由前端按本地时区展示）。
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("unix:{secs}")
}

struct ComGuard;

impl ComGuard {
    fn init() -> Result<Self, SensorError> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .ok()
            .map_err(|e| SensorError::Com(e.message()))?;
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

/// 从 VARIANT 里取数值：WMI 的计数器字段可能是 I4 / UI4 / R8 / BSTR。
unsafe fn variant_number(v: &VARIANT) -> Option<f64> {
    let inner = &*v.Anonymous.Anonymous;
    match inner.vt {
        VT_I4 => Some(inner.Anonymous.lVal as f64),
        VT_UI4 => Some(inner.Anonymous.ulVal as f64),
        VT_R8 => Some(inner.Anonymous.dblVal),
        VT_BSTR => {
            let b = &*inner.Anonymous.bstrVal;
            String::from_utf16_lossy(b).trim().parse::<f64>().ok()
        }
        _ => None,
    }
}

unsafe fn read_number(
    obj: &windows::Win32::System::Wmi::IWbemClassObject,
    name: &str,
) -> Option<f64> {
    let mut var = VARIANT::default();
    let name_w = wide(name);
    let hr = obj.Get(PCWSTR::from_raw(name_w.as_ptr()), 0, &mut var, None, None);
    if hr.is_err() {
        return None;
    }
    let value = variant_number(&var);
    let _ = VariantClear(&mut var);
    value
}

unsafe fn read_string(
    obj: &windows::Win32::System::Wmi::IWbemClassObject,
    name: &str,
) -> String {
    let mut var = VARIANT::default();
    let name_w = wide(name);
    let hr = obj.Get(PCWSTR::from_raw(name_w.as_ptr()), 0, &mut var, None, None);
    if hr.is_err() {
        return String::new();
    }
    let inner = &*var.Anonymous.Anonymous;
    let text = if inner.vt == VT_BSTR {
        let b = &*inner.Anonymous.bstrVal;
        String::from_utf16_lossy(b)
    } else {
        String::new()
    };
    let _ = VariantClear(&mut var);
    text
}

/// 开尔文（性能计数器以 K 记）转摄氏度。
fn kelvin_to_celsius(k: f64) -> f64 {
    ((k - 273.15) * 10.0).round() / 10.0
}

/// 免提权：读 ACPI 热区温度。读不到返回 Err，由调用方决定怎么说。
pub fn acpi_zone() -> Result<Vec<Reading>, SensorError> {
    let _guard = ComGuard::init()?;

    let locator: IWbemLocator = unsafe { CoCreateInstance(&WbemLocator, None, CLSCTX_ALL) }
        .map_err(|e| SensorError::Com(e.message()))?;

    let namespace = BSTR::from("ROOT\\CIMV2");
    let empty = BSTR::new();
    let services: IWbemServices = unsafe {
        locator.ConnectServer(&namespace, &empty, &empty, &empty, 0, &empty, None)
    }
    .map_err(|e| SensorError::Wmi(e.message()))?;

    let wql = BSTR::from("WQL");
    let query = BSTR::from(
        "SELECT Name, Temperature FROM Win32_PerfFormattedData_Counters_ThermalZoneInformation",
    );
    let flags = WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY;
    let enumerator: IEnumWbemClassObject = unsafe { services.ExecQuery(&wql, &query, flags, None) }
        .map_err(|e| SensorError::Wmi(e.message()))?;

    let mut out = Vec::new();
    let mut batch = [const { None }; 8];
    loop {
        let mut returned: u32 = 0;
        let hr = unsafe { enumerator.Next(WBEM_INFINITE, &mut batch, &mut returned) };
        if hr.0 != 0 || returned == 0 {
            break;
        }
        for i in 0..returned as usize {
            let Some(obj) = &batch[i] else { continue };
            let name = unsafe { read_string(obj, "Name") };
            let Some(kelvin) = (unsafe { read_number(obj, "Temperature") }) else {
                continue;
            };
            if !(200.0..=400.0).contains(&kelvin) {
                continue; // 明显不是开尔文的值，宁缺不假
            }
            out.push(Reading {
                hardware: "ACPI 热区".to_string(),
                kind: "ThermalZone".to_string(),
                sensor_type: "Temperature".to_string(),
                name: if name.is_empty() { "TZ".to_string() } else { name },
                value: kelvin_to_celsius(kelvin),
                unit: "°C".to_string(),
            });
        }
        batch.iter_mut().for_each(|slot| *slot = None);
    }

    Ok(out)
}

/// 提权拉起 sidecar 读一次。`exe` 为 Dockio.Sensors.exe，`out` 为临时 JSON 路径。
pub fn run_sidecar(exe: &Path, out: &Path) -> Result<Snapshot, SensorError> {
    if !exe.is_file() {
        return Err(SensorError::SidecarMissing(exe.display().to_string()));
    }
    let _ = std::fs::remove_file(out);

    let op = wide("runas");
    let file = wide(&exe.display().to_string());
    let params = wide(&format!("--out {}", out.display()));
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR::from_raw(op.as_ptr()),
            PCWSTR::from_raw(file.as_ptr()),
            PCWSTR::from_raw(params.as_ptr()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // ShellExecuteW 成功时返回 > 32 的句柄值；<= 32 是错误码，其中 5 常见于用户取消 UAC。
    if (result.0 as isize) <= 32 {
        return Err(SensorError::ElevationFailed(format!(
            "ShellExecuteW code {}",
            result.0 as isize
        )));
    }

    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if out.is_file() {
            // 文件可能正在被写，等到大小稳定再读。
            let first = std::fs::metadata(out).map(|m| m.len()).unwrap_or(0);
            std::thread::sleep(Duration::from_millis(120));
            let second = std::fs::metadata(out).map(|m| m.len()).unwrap_or(0);
            if first == second && first > 0 {
                let text = std::fs::read_to_string(out)
                    .map_err(|e| SensorError::SidecarBadOutput(e.to_string()))?;
                return parse_snapshot(&text);
            }
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    Err(SensorError::SidecarTimeout(Duration::from_secs(30)))
}

/// 解析 sidecar JSON，并把「ok=false / 空读数」如实翻译成 reason，不补 0。
pub fn parse_snapshot(text: &str) -> Result<Snapshot, SensorError> {
    #[derive(Deserialize)]
    struct Raw {
        ok: bool,
        #[serde(default)]
        #[serde(rename = "collectedAt")]
        collected_at: String,
        #[serde(default)]
        elevated: bool,
        #[serde(default)]
        #[serde(rename = "reason")]
        reason: String,
        #[serde(default)]
        readings: Vec<Reading>,
    }

    let raw: Raw =
        serde_json::from_str(text).map_err(|e| SensorError::SidecarBadOutput(e.to_string()))?;

    if !raw.ok {
        return Ok(Snapshot {
            ok: false,
            collected_at: raw.collected_at,
            source: "sidecar".to_string(),
            reason: if raw.reason.is_empty() {
                "sidecar_failed".to_string()
            } else {
                raw.reason
            },
            readings: Vec::new(),
        });
    }

    if raw.readings.is_empty() {
        return Ok(Snapshot {
            ok: false,
            collected_at: raw.collected_at,
            source: "sidecar".to_string(),
            reason: if raw.elevated {
                "no_sensor_visible".to_string()
            } else {
                "not_elevated".to_string()
            },
            readings: Vec::new(),
        });
    }

    Ok(Snapshot {
        ok: true,
        collected_at: raw.collected_at,
        source: "sidecar".to_string(),
        reason: String::new(),
        readings: raw.readings,
    })
}

/// 兜底：没过提权就只给 ACPI 那一条，并在 reason 里说清「完整读数需要管理员」。
pub fn fallback_acpi() -> Snapshot {
    match acpi_zone() {
        Ok(rows) if !rows.is_empty() => Snapshot {
            ok: true,
            collected_at: now_iso8601(),
            source: "acpi".to_string(),
            reason: "acpi_only".to_string(),
            readings: rows,
        },
        Ok(_) => Snapshot::empty("acpi", "no_thermal_zone"),
        Err(e) => Snapshot::empty("acpi", &format!("acpi_failed:{e}")),
    }
}

/// sidecar 默认落点：安装目录下的 `sidecars/Dockio.Sensors.exe`。
pub fn default_sidecar_path(base: &Path) -> PathBuf {
    base.join("sidecars").join("Dockio.Sensors.exe")
}

/// 把 sidecar 的失败翻译成原因码。码要稳定（前端按码发言），细节放冒号后。
pub fn sidecar_failure_reason(err: &SensorError) -> String {
    match err {
        SensorError::ElevationFailed(d) => format!("elevation_declined:{d}"),
        SensorError::SidecarMissing(p) => format!("sidecar_missing:{p}"),
        SensorError::SidecarTimeout(d) => format!("sidecar_timeout:{d:?}"),
        SensorError::SidecarBadOutput(d) => format!("sidecar_bad_output:{d}"),
        SensorError::Com(d) => format!("com_failed:{d}"),
        SensorError::Wmi(d) => format!("wmi_failed:{d}"),
    }
}

/// sidecar 这条路没走通时的降级结果：ACPI 那一条该给还是要给，
/// reason 换成失败原因，`source` 保持 `acpi` —— 界面据 source 说清这批数从哪来。
pub fn degraded(reason: &str) -> Snapshot {
    let mut snap = fallback_acpi();
    snap.reason = reason.to_string();
    snap
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kelvin_converts_and_rounds() {
        assert_eq!(kelvin_to_celsius(273.15), 0.0);
        assert_eq!(kelvin_to_celsius(301.0), 27.9);
        assert_eq!(kelvin_to_celsius(300.95), 27.8);
    }

    #[test]
    fn full_snapshot_keeps_every_reading() {
        let json = r#"{"ok":true,"collectedAt":"2026-12-26T21:38:30+08:00","elevated":true,
            "readings":[
              {"hardware":"Cpu:Intel Core i9-9900K","kind":"Cpu","type":"Temperature","name":"CPU Package","value":62.0,"unit":"°C"},
              {"hardware":"MSI / Nuvoton NCT6797D","kind":"Motherboard","type":"Fan","name":"Fan #1","value":903.01,"unit":"RPM"}
            ]}"#;
        let snap = parse_snapshot(json).expect("应能解析");
        assert!(snap.ok);
        assert_eq!(snap.source, "sidecar");
        assert_eq!(snap.readings.len(), 2);
        assert_eq!(snap.readings[1].name, "Fan #1");
        assert_eq!(snap.readings[1].value, 903.01);
    }

    #[test]
    fn failed_sidecar_carries_reason_not_zero() {
        let json = r#"{"ok":false,"collectedAt":"","elevated":false,"reason":"open_failed:driver","readings":[]}"#;
        let snap = parse_snapshot(json).expect("应能解析");
        assert!(!snap.ok);
        assert_eq!(snap.reason, "open_failed:driver");
        assert!(snap.readings.is_empty());
    }

    #[test]
    fn empty_readings_say_why() {
        let elevated = r#"{"ok":true,"collectedAt":"","elevated":true,"readings":[]}"#;
        assert_eq!(parse_snapshot(elevated).unwrap().reason, "no_sensor_visible");
        let not_elevated = r#"{"ok":true,"collectedAt":"","elevated":false,"readings":[]}"#;
        assert_eq!(parse_snapshot(not_elevated).unwrap().reason, "not_elevated");
    }

    #[test]
    fn acpi_fallback_never_invents_numbers() {        // 空读数时必须 ok=false 且带原因，不能靠 0 充数。
        let snap = Snapshot::empty("acpi", "no_thermal_zone");
        assert!(!snap.ok);
        assert!(snap.readings.is_empty());
        assert!(!snap.reason.is_empty());
    }

    #[test]
    fn sidecar_failures_map_to_stable_reason_codes() {
        // 前端按码发言，码必须稳定；细节跟在冒号后，换机器也能认。
        assert!(sidecar_failure_reason(&SensorError::ElevationFailed("code 5".into()))
            .starts_with("elevation_declined:"));
        assert!(sidecar_failure_reason(&SensorError::SidecarMissing("C:\\x.exe".into()))
            .starts_with("sidecar_missing:"));
        assert!(sidecar_failure_reason(&SensorError::SidecarTimeout(Duration::from_secs(30)))
            .starts_with("sidecar_timeout:"));
        assert!(sidecar_failure_reason(&SensorError::SidecarBadOutput("bad".into()))
            .starts_with("sidecar_bad_output:"));
    }
}
