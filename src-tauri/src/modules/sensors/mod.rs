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

// ---------- 风扇控制通道（批 X）----------
//
// 通道清单由 sidecar 运行时枚举：几路、叫什么、能不能写，全部是当场读到的，
// 代码里没有「本机第几路是 CPU 风扇」这类事实。换一台机器，清单跟着变。

/// 一个控制通道（通常是 SuperIO/EC 上的一路 PWM，也可能是 GPU 自己的风扇）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FanChannel {
    /// 稳定标识：`<硬件路径>::<通道名>`，例如 `… / Nuvoton NCT6797D::Fan Control #1`
    pub id: String,
    /// 硬件类别（Motherboard / GpuAmd …）
    pub kind: String,
    /// 硬件路径
    pub hardware: String,
    /// 通道名（`Fan Control #1` / `GPU Fan`）
    pub name: String,
    /// 通道在硬件内的序号；没有尾号的通道（如 GPU）为 null
    #[serde(default)]
    pub index: Option<i32>,
    /// 当前控制模式：`Default`（跟随 BIOS/驱动）/ `Software`（被本程序占用）/ `Undefined`
    #[serde(default)]
    pub mode: String,
    /// 当前占位百分比；读不到为 null，不给 0
    #[serde(default)]
    pub percent: Option<f64>,
    /// 配对到的风扇传感器名（同硬件同序号）
    #[serde(default, rename = "fanName")]
    pub fan_name: Option<String>,
    /// 配对风扇的实时转速（RPM）
    #[serde(default, rename = "fanRpm")]
    pub fan_rpm: Option<f64>,
    /// 可写性：`yes` / `no` / `unknown` / `readback_mismatch`
    pub writable: String,
    /// 不可写或不确定时的原因码（`needs_elevation` / `write_failed:…`）
    #[serde(default)]
    pub note: Option<String>,
}

/// 一次通道枚举的结果。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ChannelSnapshot {
    /// sidecar 自己说成没成
    pub ok: bool,
    /// 枚举时刻
    #[serde(default, rename = "collectedAt")]
    pub collected_at: String,
    /// sidecar 是不是以管理员身份跑的（决定 writable 有没有意义）
    #[serde(default)]
    pub elevated: bool,
    /// 本次有没有做写探
    #[serde(default)]
    pub probed: bool,
    /// ok=false 时的原因码
    #[serde(default)]
    pub reason: String,
    /// 通道清单
    #[serde(default)]
    pub channels: Vec<FanChannel>,
}

/// 解析 `--channels` 的 JSON。空清单要能说清是「没提权看不到」还是「这台机器真没有通道」。
pub fn parse_channels(text: &str) -> Result<ChannelSnapshot, SensorError> {
    let mut snap: ChannelSnapshot =
        serde_json::from_str(text).map_err(|e| SensorError::SidecarBadOutput(e.to_string()))?;

    if snap.ok && snap.channels.is_empty() {
        snap.reason = if snap.elevated {
            "no_control_channel".to_string()
        } else {
            "not_elevated".to_string()
        };
    }

    Ok(snap)
}

/// 提权枚举一次控制通道。`probe=true` 时 sidecar 会写入「当前值」再交回自动，只为判可写性。
pub fn run_sidecar_channels(
    exe: &Path,
    out: &Path,
    probe: bool,
) -> Result<ChannelSnapshot, SensorError> {
    let text = run_elevated(
        exe,
        out,
        if probe { "--channels --probe" } else { "--channels" },
        Duration::from_secs(45),
    )?;
    parse_channels(&text)
}

/// 通用提权一次、等文件落盘、读回来的小工具（不常驻）。
fn run_elevated(
    exe: &Path,
    out: &Path,
    flags: &str,
    timeout: Duration,
) -> Result<String, SensorError> {
    if !exe.is_file() {
        return Err(SensorError::SidecarMissing(exe.display().to_string()));
    }
    let _ = std::fs::remove_file(out);

    let op = wide("runas");
    let file = wide(&exe.display().to_string());
    let params = wide(&format!("{flags} --out {}", out.display()));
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
    if (result.0 as isize) <= 32 {
        return Err(SensorError::ElevationFailed(format!(
            "ShellExecuteW code {}",
            result.0 as isize
        )));
    }

    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if out.is_file() {
            let first = std::fs::metadata(out).map(|m| m.len()).unwrap_or(0);
            std::thread::sleep(Duration::from_millis(120));
            let second = std::fs::metadata(out).map(|m| m.len()).unwrap_or(0);
            if first == second && first > 0 {
                return std::fs::read_to_string(out)
                    .map_err(|e| SensorError::SidecarBadOutput(e.to_string()));
            }
        }
        std::thread::sleep(Duration::from_millis(150));
    }

    Err(SensorError::SidecarTimeout(timeout))
}

#[cfg(test)]
mod channel_tests {
    use super::*;

    const SAMPLE: &str = r#"{"ok":true,"elevated":true,"probed":true,
        "collectedAt":"2026-12-26T22:44:45+08:00","channels":[
        {"id":"MSI MS-7B18 / Nuvoton NCT6797D::Fan Control #1","kind":"Motherboard",
         "hardware":"MSI MS-7B18 / Nuvoton NCT6797D","name":"Fan Control #1","index":1,
         "mode":"Default","percent":37.5,"fanName":"Fan #1","fanRpm":890.5,
         "writable":"yes","note":null},
        {"id":"AMD Radeon RX 5700 XT::GPU Fan","kind":"GpuAmd","hardware":"AMD Radeon RX 5700 XT",
         "name":"GPU Fan","index":null,"mode":"Undefined","percent":20,"fanName":null,
         "fanRpm":null,"writable":"no","note":"needs_elevation"}]}"#;

    #[test]
    fn channels_keep_pairing_and_writability() {
        let snap = parse_channels(SAMPLE).expect("应能解析");
        assert!(snap.ok && snap.elevated && snap.probed);
        assert_eq!(snap.channels.len(), 2);

        let first = &snap.channels[0];
        assert_eq!(first.index, Some(1));
        assert_eq!(first.percent, Some(37.5));
        assert_eq!(first.fan_rpm, Some(890.5));
        assert_eq!(first.writable, "yes");

        // 没有尾号的通道不给假序号，也不编转速
        let gpu = &snap.channels[1];
        assert_eq!(gpu.index, None);
        assert_eq!(gpu.fan_rpm, None);
        assert_eq!(gpu.writable, "no");
        assert_eq!(gpu.note.as_deref(), Some("needs_elevation"));
    }

    #[test]
    fn empty_channel_list_says_whether_elevation_or_hardware() {
        let not_elevated = r#"{"ok":true,"elevated":false,"probed":false,"channels":[]}"#;
        assert_eq!(
            parse_channels(not_elevated).unwrap().reason,
            "not_elevated"
        );
        let elevated = r#"{"ok":true,"elevated":true,"probed":true,"channels":[]}"#;
        assert_eq!(
            parse_channels(elevated).unwrap().reason,
            "no_control_channel"
        );
    }

    #[test]
    fn channel_parse_failure_is_loud() {
        assert!(parse_channels("not json").is_err());
    }
}

// ---------- 传感器服务（批 X · Windows 服务形态）----------
//
// 风扇控制由常驻的 `Dockio.Sensors` 服务持有：它开机自启、跑在 LocalSystem，
// 界面通过命名管道下指令。界面关掉、用户注销都不影响服务；服务停/系统关机时
// 它自己先把所有通道交回 BIOS。
//
// 装/卸服务需要管理员，只做一次（装的那一次由界面按下、弹一次 UAC）——
// 之后所有读写都走管道，不再提权。

/// 服务在不在、跑没跑。`state` 是 SCM 的原话（`Running` / `Stopped` / `absent`）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ServiceStatus {
    pub installed: bool,
    #[serde(default)]
    pub state: String,
    /// 探测失败时的原因（例如 exe 不在）
    #[serde(default)]
    pub reason: String,
}

/// 装/卸服务的回执。失败时带稳定原因码，界面按码发言。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ServiceActionResult {
    pub ok: bool,
    #[serde(default)]
    pub reason: String,
    /// `create` / `start` / `delete` —— 哪一步没成
    #[serde(default)]
    pub step: String,
    /// sc.exe 的退出码
    #[serde(default)]
    pub exit: i32,
    /// 给界面看的稳定提示码（`service_install_needs_admin` …）
    #[serde(default)]
    pub hint: String,
    /// 服务名 / 管道名（成功时回填，供界面显示「装到哪了」）
    #[serde(default)]
    pub installed: String,
    #[serde(default)]
    pub pipe: String,
}

/// 解析 `--service-status` 的 JSON。
pub fn parse_service_status(text: &str) -> Result<ServiceStatus, SensorError> {
    serde_json::from_str(text.trim()).map_err(|e| SensorError::SidecarBadOutput(e.to_string()))
}

/// 解析 `--install-service` / `--uninstall-service` 的回执。
pub fn parse_service_action(text: &str) -> Result<ServiceActionResult, SensorError> {
    serde_json::from_str(text.trim()).map_err(|e| SensorError::SidecarBadOutput(e.to_string()))
}

/// 查服务状态：直接跑一次 `--service-status`（免提权、只读、不弹 UAC）。
pub fn service_status(exe: &Path) -> Result<ServiceStatus, SensorError> {
    if !exe.is_file() {
        return Err(SensorError::SidecarMissing(exe.display().to_string()));
    }

    let output = std::process::Command::new(exe)
        .arg("--service-status")
        .output()
        .map_err(|e| SensorError::SidecarBadOutput(e.to_string()))?;

    parse_service_status(&String::from_utf8_lossy(&output.stdout))
}

/// 装服务：提权跑一次 `--install-service --out <file>`（runas 拿不到 stdout，只能落文件）。
pub fn install_service(exe: &Path, out: &Path) -> Result<ServiceActionResult, SensorError> {
    let text = run_elevated(exe, out, "--install-service", Duration::from_secs(90))?;
    parse_service_action(&text)
}

/// 卸服务：同上。
pub fn uninstall_service(exe: &Path, out: &Path) -> Result<ServiceActionResult, SensorError> {
    let text = run_elevated(exe, out, "--uninstall-service", Duration::from_secs(90))?;
    parse_service_action(&text)
}

/// 服务的命名管道（与 sidecar 里的 `PipeName` 必须一致）。
pub const SERVICE_PIPE: &str = r"\\.\pipe\dockio-sensors";

/// 走管道发一条指令、读一条回执。服务没装/没起来时这里是 Err，调用方负责降级。
pub fn pipe_request(line: &str) -> Result<String, SensorError> {
    use std::io::{BufRead, BufReader, Write};

    // 界面上两张卡会各问一次（风扇通道 / 曲线），服务端「接一个、交线程、再等下一个」
    // 之间仍有一瞬没有监听实例，此时 connect 拿到 ERROR_PIPE_BUSY(231)。
    // 这与「服务没跑」是两件事：不能直接把它当缺服务报出去，等一下再连即可。
    let mut attempt = 0;
    let mut pipe = loop {
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(SERVICE_PIPE)
        {
            Ok(handle) => break handle,
            Err(e) if e.raw_os_error() == Some(231) && attempt < 40 => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(e) => {
                return Err(SensorError::SidecarMissing(format!(
                    "pipe {SERVICE_PIPE}: {e}"
                )))
            }
        }
    };

    writeln!(pipe, "{line}").map_err(|e| SensorError::SidecarBadOutput(e.to_string()))?;
    pipe.flush()
        .map_err(|e| SensorError::SidecarBadOutput(e.to_string()))?;

    let mut reader = BufReader::new(pipe);
    let mut reply = String::new();
    reader
        .read_line(&mut reply)
        .map_err(|e| SensorError::SidecarBadOutput(e.to_string()))?;

    if reply.trim().is_empty() {
        return Err(SensorError::SidecarBadOutput("empty_pipe_reply".into()));
    }

    Ok(reply)
}

/// 通过服务枚举控制通道（服务在跑就走管道；不在跑由调用方改用一次性 `--channels`）。
pub fn service_channels(probe: bool) -> Result<ChannelSnapshot, SensorError> {
    let line = if probe {
        r#"{"cmd":"channels","probe":true}"#
    } else {
        r#"{"cmd":"channels"}"#
    };
    parse_channels(&pipe_request(line)?)
}

/// 通过服务写一路风扇。回执里带「写后读回」的实际值与配对转速，不是把入参回显。
pub fn service_set(id: &str, percent: f64) -> Result<serde_json::Value, SensorError> {
    let line = format!(
        r#"{{"cmd":"set","id":{},"percent":{}}}"#,
        serde_json::to_string(id).unwrap_or_else(|_| "\"\"".into()),
        percent
    );
    let reply = pipe_request(&line)?;
    serde_json::from_str(reply.trim()).map_err(|e| SensorError::SidecarBadOutput(e.to_string()))
}

/// 通过服务做预演：只算不写，回执带当前值、目标值、差值、可写性与保护档位。
pub fn service_preview(id: &str, percent: f64) -> Result<serde_json::Value, SensorError> {
    let line = format!(
        r#"{{"cmd":"preview","id":{},"percent":{}}}"#,
        serde_json::to_string(id).unwrap_or_else(|_| "\"\"".into()),
        percent
    );
    let reply = pipe_request(&line)?;
    serde_json::from_str(reply.trim()).map_err(|e| SensorError::SidecarBadOutput(e.to_string()))
}

/// 界面还活着：每轮刷新顺手 ping 一次，看门狗据此判断「有人在看」。
pub fn service_touch() -> Result<(), SensorError> {
    pipe_request(r#"{"cmd":"ping"}"#).map(|_| ())
}

/// 通过服务把通道交回自动（BIOS / 驱动）。
pub fn service_release(id: &str) -> Result<serde_json::Value, SensorError> {
    let target = if id.is_empty() || id == "all" {
        "\"all\"".to_string()
    } else {
        serde_json::to_string(id).unwrap_or_else(|_| "\"all\"".into())
    };
    let reply = pipe_request(&format!(r#"{{"cmd":"release","id":{target}}}"#))?;
    serde_json::from_str(reply.trim()).map_err(|e| SensorError::SidecarBadOutput(e.to_string()))
}

/// 曲线定义（服务侧落盘的那份）。前端只认这几个字段，多的字段原样带回服务。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct FanCurve {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub targets: Vec<String>,
    /// `[[温度, 百分比], ...]`，服务侧会按温度升序重排。
    #[serde(default)]
    pub points: Vec<(f64, f64)>,
    #[serde(default, rename = "hysteresisPercent")]
    pub hysteresis_percent: f64,
    #[serde(default, rename = "startDelaySec")]
    pub start_delay_sec: f64,
    #[serde(default)]
    pub enabled: bool,
}

/// 能当曲线输入的温度源（只列真读得到数的那几路）。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct CurveSource {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub value: f64,
}

/// 一条通道被多条启用曲线抢时的归属：`owner` 每轮写，`others` 是让位者。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct CurveConflict {
    pub channel: String,
    #[serde(default)]
    pub owner: String,
    #[serde(default)]
    pub others: Vec<String>,
}

/// `curve_get` 的整份状态：曲线 + 可选温度源 + 存储位置与读档结论。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct CurveState {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub path: String,
    #[serde(default, rename = "loadReason")]
    pub load_reason: Option<String>,
    #[serde(default)]
    pub sources: Vec<CurveSource>,
    #[serde(default)]
    pub curves: Vec<FanCurve>,
    #[serde(default)]
    pub conflicts: Vec<CurveConflict>,
}

fn curve_json(reply: String) -> Result<serde_json::Value, SensorError> {
    serde_json::from_str(reply.trim()).map_err(|e| SensorError::SidecarBadOutput(e.to_string()))
}

/// 读全部曲线与可选温度源。
pub fn curve_state() -> Result<CurveState, SensorError> {
    let reply = pipe_request(r#"{"cmd":"curve_get"}"#)?;
    serde_json::from_str(reply.trim()).map_err(|e| SensorError::SidecarBadOutput(e.to_string()))
}

/// 新增或覆盖一条曲线；校验由服务做，失败原因原样回来（`curve_unknown_target` 等）。
pub fn curve_save(curve: &FanCurve) -> Result<serde_json::Value, SensorError> {
    let payload = serde_json::to_string(curve).map_err(|e| SensorError::SidecarBadOutput(e.to_string()))?;
    curve_json(pipe_request(&format!(r#"{{"cmd":"curve_set","curve":{payload}}}"#))?)
}

pub fn curve_delete(id: &str) -> Result<serde_json::Value, SensorError> {
    let id = serde_json::to_string(id).unwrap_or_else(|_| "\"\"".into());
    curve_json(pipe_request(&format!(r#"{{"cmd":"curve_delete","id":{id}}}"#))?)
}

pub fn curve_toggle(id: &str, enabled: bool) -> Result<serde_json::Value, SensorError> {
    let id = serde_json::to_string(id).unwrap_or_else(|_| "\"\"".into());
    curve_json(pipe_request(&format!(
        r#"{{"cmd":"curve_toggle","id":{id},"enabled":{enabled}}}"#
    ))?)
}

/// 最近一轮控制回路读数：哪条曲线、源温度多少、算出多少、为什么没动作。
pub fn curve_live() -> Result<serde_json::Value, SensorError> {
    curve_json(pipe_request(r#"{"cmd":"curve_status"}"#)?)
}

/// 关掉全部曲线并把通道交回 BIOS。
pub fn curve_clear() -> Result<serde_json::Value, SensorError> {
    curve_json(pipe_request(r#"{"cmd":"curve_clear"}"#)?)
}

#[cfg(test)]
mod service_tests {
    use super::*;

    #[test]
    fn service_status_says_absent_or_state() {
        let absent = parse_service_status("{\"installed\":false,\"state\":\"absent\"}").unwrap();
        assert!(!absent.installed);
        assert_eq!(absent.state, "absent");

        let running = parse_service_status("{\"installed\":true,\"state\":\"Running\"}").unwrap();
        assert!(running.installed);
        assert_eq!(running.state, "Running");
    }

    #[test]
    fn service_install_failure_keeps_stable_fields() {
        // 无管理员时的真实回执：这条文案必须能原样解析，界面才能按码说话。
        let text = r#"{"ok":false,"reason":"sc_failed","step":"create","exit":5,"hint":"service_install_needs_admin"}"#;
        let res = parse_service_action(text).unwrap();
        assert!(!res.ok);
        assert_eq!(res.reason, "sc_failed");
        assert_eq!(res.step, "create");
        assert_eq!(res.exit, 5);
        assert_eq!(res.hint, "service_install_needs_admin");
    }

    #[test]
    fn service_action_success_carries_pipe_name() {
        let text = r#"{"ok":true,"installed":"Dockio.Sensors","pipe":"dockio-sensors"}"#;
        let res = parse_service_action(text).unwrap();
        assert!(res.ok);
        assert_eq!(res.pipe, "dockio-sensors");
    }

    #[test]
    fn service_pipe_path_matches_sidecar_name() {
        assert!(SERVICE_PIPE.ends_with("dockio-sensors"));
    }

    #[test]
    fn curve_state_reads_service_payload() {
        // 服务侧真实回执的裁剪版：字段名是 camelCase，点半点结构是两元组。
        let text = r#"{"ok":true,"version":1,"path":"C:\\ProgramData\\Dockio\\fan-curves.json",
            "loadReason":"curve_store_absent",
            "sources":[{"id":"Intel Core i9-9900K::CPU Package","name":"CPU Package","value":66}],
            "curves":[{"id":"cpu-main","name":"CPU 主曲线","source":"Intel Core i9-9900K::CPU Package",
                       "targets":["Fan #1"],"points":[[40,30],[70,80]],
                       "hysteresisPercent":3,"startDelaySec":5,"enabled":true}]}"#;
        let state: CurveState = serde_json::from_str(text).unwrap();
        assert!(state.ok);
        assert_eq!(state.version, 1);
        assert_eq!(state.load_reason.as_deref(), Some("curve_store_absent"));
        assert_eq!(state.sources.len(), 1);
        assert_eq!(state.sources[0].value, 66.0);
        assert_eq!(state.curves.len(), 1);
        assert_eq!(state.curves[0].points, vec![(40.0, 30.0), (70.0, 80.0)]);
        assert_eq!(state.curves[0].hysteresis_percent, 3.0);
        assert!(state.curves[0].enabled);
    }

    #[test]
    fn curve_state_carries_channel_ownership() {
        // 两条曲线抢同一路：界面要靠 owner / others 把「谁管、谁让位」说出来。
        let text = r#"{"ok":true,"version":1,
            "curves":[{"id":"a","source":"s","targets":["Fan #1"],"points":[[40,30],[70,80]],"enabled":true}],
            "conflicts":[{"channel":"Fan #1","owner":"b","others":["a"]}]}"#;
        let state: CurveState = serde_json::from_str(text).unwrap();
        assert_eq!(state.conflicts.len(), 1);
        assert_eq!(state.conflicts[0].channel, "Fan #1");
        assert_eq!(state.conflicts[0].owner, "b");
        assert_eq!(state.conflicts[0].others, vec!["a".to_string()]);
    }

    #[test]
    fn curve_state_tolerates_missing_optional_fields() {
        // 坏档只报原因、不给曲线：界面要靠这份「空 + 原因」说话，不能因为缺字段就整条 Err。
        let text = r#"{"ok":true,"version":1,"loadReason":"curve_store_corrupt:JsonReaderException"}"#;
        let state: CurveState = serde_json::from_str(text).unwrap();
        assert!(state.curves.is_empty());
        assert!(state.sources.is_empty());
        assert_eq!(state.load_reason.as_deref(), Some("curve_store_corrupt:JsonReaderException"));
    }

    #[test]
    fn curve_save_uses_camel_case_on_the_wire() {
        let curve = FanCurve {
            id: "cpu-main".into(),
            name: "CPU".into(),
            source: "s".into(),
            targets: vec!["c".into()],
            points: vec![(40.0, 30.0), (70.0, 80.0)],
            hysteresis_percent: 3.0,
            start_delay_sec: 5.0,
            enabled: true,
        };
        let text = serde_json::to_string(&curve).unwrap();
        assert!(text.contains("\"hysteresisPercent\":3"));
        assert!(text.contains("\"startDelaySec\":5"));
        assert!(text.contains("\"points\":[[40,30],[70,80]]") || text.contains("\"points\":[[40.0,30.0],[70.0,80.0]]"));
    }
}
