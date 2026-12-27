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
///
/// 字段名有两种来源：一次性 sidecar 输出 camelCase（`hardware`），常驻服务的
/// `read` 回执是 C# 默认序列化的 PascalCase（`Hardware`）。两种都要接：
/// 服务与 app 的版本不同步时，解析不能只认其中一种，否则整份回执一个字都读不出来。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Reading {
    /// 硬件路径，例如 `MSI MAG Z390 TOMAHAWK (MS-7B18) / Nuvoton NCT6797D`
    #[serde(alias = "Hardware")]
    pub hardware: String,
    /// 硬件类别（Cpu / Motherboard / GpuAmd / Storage …）
    #[serde(alias = "Kind")]
    pub kind: String,
    /// 传感器类别（Temperature / Fan / Load …）
    #[serde(rename = "type", alias = "Type")]
    pub sensor_type: String,
    /// 传感器名，例如 `Fan #1` / `CPU Package`
    #[serde(alias = "Name")]
    pub name: String,
    /// 读数
    #[serde(alias = "Value")]
    pub value: f64,
    /// 单位
    #[serde(alias = "Unit")]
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
    parse_snapshot_with(text, "sidecar")
}

/// 同一份回执结构，来源不同就照实写：常驻服务的管道回执是 `service`，
/// 一次性拉起的 sidecar 是 `sidecar`。界面按 `source` 判「这份读数是不是全量」，
/// 不能把服务回执也谎称成 sidecar——否则「服务在跑」这件事在界面上没有痕迹。
pub fn parse_snapshot_with(text: &str, source: &str) -> Result<Snapshot, SensorError> {
    // 服务回执是 `{"Ok":true,"CollectedAt":…,"Reason":null,"Readings":[…]}`，
    // sidecar 输出是 camelCase。同一个结构体接两种写法，界面对来源不做假设。
    #[derive(Deserialize)]
    struct Raw {
        #[serde(alias = "Ok")]
        ok: bool,
        #[serde(default)]
        #[serde(rename = "collectedAt", alias = "CollectedAt")]
        collected_at: String,
        #[serde(default)]
        #[serde(alias = "Elevated")]
        elevated: bool,
        // 服务端读全了会写 `"Reason":null`，不能按 String 解。
        #[serde(default, alias = "Reason")]
        reason: Option<String>,
        #[serde(default, alias = "Readings")]
        readings: Vec<Reading>,
    }

    let raw: Raw =
        serde_json::from_str(text).map_err(|e| SensorError::SidecarBadOutput(e.to_string()))?;
    let reason = raw.reason.unwrap_or_default();

    if !raw.ok {
        return Ok(Snapshot {
            ok: false,
            collected_at: raw.collected_at,
            source: source.to_string(),
            reason: if reason.is_empty() {
                "sidecar_failed".to_string()
            } else {
                reason
            },
            readings: Vec::new(),
        });
    }

    if raw.readings.is_empty() {
        return Ok(Snapshot {
            ok: false,
            collected_at: raw.collected_at,
            source: source.to_string(),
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
        source: source.to_string(),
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
    fn service_snapshot_keeps_its_own_source() {
        // 服务回执与一次性 sidecar 结构相同，但来源必须照实写：
        // 界面靠 source 判「这份读数走的是不是常驻服务」，谎称 sidecar 会让人以为还缺提权。
        let json = r#"{"ok":true,"collectedAt":"2026-12-27T09:34:55+08:00","elevated":true,
            "readings":[
              {"hardware":"Cpu:Intel Core i9-9900K","kind":"Cpu","type":"Temperature","name":"CPU Package","value":53.0,"unit":"°C"}
            ]}"#;
        let snap = parse_snapshot_with(json, "service").expect("应能解析");
        assert_eq!(snap.source, "service");
        assert!(snap.ok);
        assert_eq!(snap.readings.len(), 1);
        // 老入口不变：默认仍是 sidecar，历史调用与既有断言都不用改。
        assert_eq!(parse_snapshot(json).unwrap().source, "sidecar");
    }

    #[test]
    fn service_pascal_case_reply_parses() {
        // 真机回执长这样（C# 默认序列化 + 读全了 Reason 为 null）。
        // 这条测试的意义：以前只认 camelCase，整份回执解析失败后又悄悄退回 ACPI，
        // 界面上看着像「这台机器读不到温度」。
        let json = r#"{"Ok":true,"CollectedAt":"2026-12-27T09:49:10.7144819+08:00",
            "Elevated":true,"HardwareCount":14,"Reason":null,"Readings":[
              {"Hardware":"MSI MAG Z390 TOMAHAWK (MS-7B18) / Nuvoton NCT6797D","Kind":"Motherboard","Type":"Temperature","Name":"CPU Core","Value":53,"Unit":"°C"},
              {"Hardware":"MSI MAG Z390 TOMAHAWK (MS-7B18) / Nuvoton NCT6797D","Kind":"Motherboard","Type":"Fan","Name":"Fan #5","Value":314,"Unit":"RPM"}
            ]}"#;
        let snap = parse_snapshot_with(json, "service").expect("PascalCase 服务回执要能解析");
        assert!(snap.ok);
        assert_eq!(snap.source, "service");
        assert!(snap.reason.is_empty());
        assert_eq!(snap.readings.len(), 2);
        assert_eq!(snap.readings[0].sensor_type, "Temperature");
        assert_eq!(snap.readings[0].name, "CPU Core");
        assert_eq!(snap.readings[1].value, 314.0);
    }

    #[test]
    #[ignore = "需要真机：常驻服务在跑且命名管道可达"]
    fn service_snapshot_reads_this_machine() {
        // 这条走真管道，验的是「服务在跑时界面能不能真拿到全量」——
        // 只断言解析成功是不够的，上一版就是解析对了、接线错了。
        let raw = pipe_request(r#"{"cmd":"read"}"#).expect("管道应可连");
        println!("raw_len={} head={:?}", raw.len(), &raw[..raw.len().min(160)]);
        println!("raw_tail={:?}", &raw[raw.len().saturating_sub(120)..]);
        let snap = parse_snapshot_with(&raw, "service").expect("回执应可解析");
        assert!(snap.ok, "reason={} readings={}", snap.reason, snap.readings.len());
        assert_eq!(snap.source, "service");
        assert!(!snap.readings.is_empty(), "服务回执里应有读数");
        let temps = snap
            .readings
            .iter()
            .filter(|r| r.sensor_type == "Temperature")
            .count();
        assert!(temps > 0, "全量读数里应有温度");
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
    /// 有没有配到转速传感器：false = 硬件没回报这一项，不是读到 0
    #[serde(default, rename = "fanRpmKnown")]
    pub fan_rpm_known: Option<bool>,
    /// 这块硬件上一共几个转速传感器
    #[serde(default, rename = "fanSensorCount")]
    pub fan_sensor_count: Option<i32>,
    /// 这块硬件上转速传感器的原始清单（名 + 值），给「读不出来」提供可核对的底账
    #[serde(default, rename = "fanSensors")]
    pub fan_sensors: Vec<FanSensorReading>,
    /// 可写性：`yes` / `no` / `unknown` / `readback_mismatch`
    pub writable: String,
    /// 不可写或不确定时的原因码（`needs_elevation` / `write_failed:…`）
    #[serde(default)]
    pub note: Option<String>,
    /// 用户给这一路起的别名（服务侧档案；没有就回落到 `name`）
    #[serde(default)]
    pub alias: Option<String>,
    /// 这一路现在归谁：`static:<方案 id>` / `curve:<方案 id>` / null（= BIOS 控制）
    #[serde(default, rename = "heldBy")]
    pub held_by: Option<String>,
}

/// 硬件上报的一条转速读数（原样透传 sidecar，界面用它核对「读不出来」到底缺哪一项）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FanSensorReading {
    /// 传感器名（`Fan #1` / `GPU Fan`）
    #[serde(default)]
    pub name: String,
    /// 当下读数；传感器在但读不到值为 null
    #[serde(default)]
    pub value: Option<f64>,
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

/// 查服务状态。
///
/// 两条路，先走快的那条：
/// - **管道先探一次**（`WaitNamedPipeW`，超时 0）。管道是服务自己建的，服务一停管道就没了，
///   所以「管道在」等价于「服务在跑」。这一步不建连接、不发指令，不占用服务的一次监听，
///   毫秒级返回。
/// - 管道不在，才回落到拉起 sidecar 问 `--service-status`。那条路要加载 78 MB 程序集、
///   一次 1–3 秒，但它能回答快路径答不了的那半个问题：是「装了但停了」还是「根本没装」。
///
/// 改这条之前，界面每次打开监控页都要先等那 1–3 秒，冷启动时整块卡在「正在读取…」。
pub fn service_status(exe: &Path) -> Result<ServiceStatus, SensorError> {
    if pipe_alive() {
        return Ok(ServiceStatus {
            installed: true,
            state: "Running".to_string(),
            reason: String::new(),
        });
    }

    if !exe.is_file() {
        return Err(SensorError::SidecarMissing(exe.display().to_string()));
    }

    let output = std::process::Command::new(exe)
        .arg("--service-status")
        .output()
        .map_err(|e| SensorError::SidecarBadOutput(e.to_string()))?;

    parse_service_status(&String::from_utf8_lossy(&output.stdout))
}

/// 管道在不在。只看名字能不能解析出监听实例，不打开连接。
///
/// `WaitNamedPipeW` 超时给 0 时是「有实例就成功、没实例立即失败」，失败原因才有信息量：
/// 只有「找不到文件/路径」说明管道压根不存在；`ERROR_PIPE_BUSY`（服务正在处理上一个连接）
/// 和超时都说明服务活着。
fn pipe_alive() -> bool {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::{GetLastError, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND};
    use windows::Win32::System::Pipes::WaitNamedPipeW;

    let name = HSTRING::from(SERVICE_PIPE);
    if unsafe { WaitNamedPipeW(&name, 0) }.as_bool() {
        return true;
    }
    let err = unsafe { GetLastError() };
    err != ERROR_FILE_NOT_FOUND && err != ERROR_PATH_NOT_FOUND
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

/// 通过常驻服务读全量传感器（温度 / 风扇 / 负载 …）。
///
/// 服务以 LocalSystem 运行，传感器枚举本来就在它进程里：这条路径免提权、不弹 UAC，
/// 也不用为了一句读数再拉起一个 78 MB 的 sidecar。
pub fn service_snapshot() -> Result<Snapshot, SensorError> {
    parse_snapshot_with(&pipe_request(r#"{"cmd":"read"}"#)?, "service")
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

/// 一个「方案」（批 AA）：定速或曲线。同一通道同时只允许一个方案启用。
/// 字段是扁平的：定速用 `percent`，曲线用 `source`/`points`，服务侧校验时互斥。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct FanProfile {
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// `static`（定速）/ `curve`（曲线）
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub targets: Vec<String>,
    #[serde(default)]
    pub enabled: bool,
    /// 启用顺序：数字大的更晚启用，只作归属兜底。
    #[serde(default)]
    pub seq: i64,
    /// 定速方案的目标百分比
    #[serde(default)]
    pub percent: Option<f64>,
    /// 曲线方案的温度源
    #[serde(default)]
    pub source: Option<String>,
    /// `[[温度, 百分比], ...]`，服务侧会按温度升序重排
    #[serde(default)]
    pub points: Vec<(f64, f64)>,
    #[serde(default, rename = "hysteresisPercent")]
    pub hysteresis_percent: Option<f64>,
    #[serde(default, rename = "startDelaySec")]
    pub start_delay_sec: Option<f64>,
    /// 一轮最多改多少个百分点（FanControl 的 step），None 时服务侧按 8 走。
    #[serde(default, rename = "stepPercent")]
    pub step_percent: Option<f64>,
    /// 起转阈值：从 0 起步时至少抬到这里，0/None = 不启用。
    #[serde(default, rename = "startPercent")]
    pub start_percent: Option<f64>,
    /// 停转阈值：目标低于它就归 0，0/None = 不启用。
    #[serde(default, rename = "stopPercent")]
    pub stop_percent: Option<f64>,
}

/// 抢占回执里被停用的那一个：谁、叫什么、让出了哪几路。
/// 界面走 JSON 直接读，Rust 端只在单测与类型校验里用到。
#[allow(dead_code)]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct ProfileDisplacement {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub channels: Vec<String>,
}

/// 能当曲线输入的温度源（只列真读得到数的那几路）。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct ProfileSource {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub value: f64,
}

/// 一路通道被两个启用方案同时指定时的归属：`owner` 每轮写，`others` 让位。
/// 正常路径下服务侧已在启用时抢占，这里只作手改档的兜底展示。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct ProfileConflict {
    pub channel: String,
    #[serde(default)]
    pub owner: String,
    #[serde(default)]
    pub others: Vec<String>,
}

/// 最近一轮控制回路里每个方案的读数：曲线读到多少度、算出多少、为什么没动作。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct ProfileTick {
    pub id: String,
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default, rename = "sourceTemp")]
    pub source_temp: Option<f64>,
    #[serde(default)]
    pub percent: Option<f64>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub shadowed: i64,
    #[serde(default, rename = "yieldedTo")]
    pub yielded_to: Option<String>,
    /// 本轮真正写下去的每一路，以及写完立刻读回来的值。
    #[serde(default)]
    pub written: Vec<ProfileTickChannel>,
}

/// 一轮写入的逐路账：写多少、读回多少、固件认没认。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct ProfileTickChannel {
    #[serde(default)]
    pub channel: String,
    #[serde(default)]
    pub target: Option<f64>,
    #[serde(default)]
    pub readback: Option<f64>,
    #[serde(default)]
    pub applied: bool,
}

/// `profile_get` 的整份状态：方案 + 别名 + 可选温度源 + 存储位置与读档结论。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct ProfileState {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub path: String,
    #[serde(default, rename = "loadReason")]
    pub load_reason: Option<String>,
    #[serde(default)]
    pub sources: Vec<ProfileSource>,
    #[serde(default)]
    pub profiles: Vec<FanProfile>,
    /// 通道 id → 别名（服务侧档案，托盘与界面共用）
    #[serde(default)]
    pub aliases: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub tick: Vec<ProfileTick>,
    #[serde(default)]
    pub conflicts: Vec<ProfileConflict>,
}

fn curve_json(reply: String) -> Result<serde_json::Value, SensorError> {
    serde_json::from_str(reply.trim()).map_err(|e| SensorError::SidecarBadOutput(e.to_string()))
}

/// 读全部方案、别名与可选温度源。
pub fn profile_state() -> Result<ProfileState, SensorError> {
    let reply = pipe_request(r#"{"cmd":"profile_get"}"#)?;
    serde_json::from_str(reply.trim()).map_err(|e| SensorError::SidecarBadOutput(e.to_string()))
}

/// 新增或覆盖一个方案；校验由服务做，失败原因原样回来
/// （`profile_unknown_target` / `profile_static_single_target` / `curve_points_invalid` 等）。
pub fn profile_save(profile: &FanProfile) -> Result<serde_json::Value, SensorError> {
    let payload = serde_json::to_string(profile).map_err(|e| SensorError::SidecarBadOutput(e.to_string()))?;
    curve_json(pipe_request(&format!(r#"{{"cmd":"profile_save","profile":{payload}}}"#))?)
}

pub fn profile_delete(id: &str) -> Result<serde_json::Value, SensorError> {
    let id = serde_json::to_string(id).unwrap_or_else(|_| "\"\"".into());
    curve_json(pipe_request(&format!(r#"{{"cmd":"profile_delete","id":{id}}}"#))?)
}

/// 启停一个方案。启用即抢占：回执的 `displaced` 列出被停用者与让出的通道。
pub fn profile_toggle(id: &str, enabled: bool) -> Result<serde_json::Value, SensorError> {
    let id = serde_json::to_string(id).unwrap_or_else(|_| "\"\"".into());
    curve_json(pipe_request(&format!(
        r#"{{"cmd":"profile_toggle","id":{id},"enabled":{enabled}}}"#
    ))?)
}

/// 全部停用并把通道交回 BIOS。
pub fn profile_clear() -> Result<serde_json::Value, SensorError> {
    curve_json(pipe_request(r#"{"cmd":"profile_clear"}"#)?)
}

/// 给一路通道起别名（空串 = 清除别名，回落到硬件原名）。
pub fn set_channel_alias(channel: &str, alias: &str) -> Result<serde_json::Value, SensorError> {
    let channel = serde_json::to_string(channel).unwrap_or_else(|_| "\"\"".into());
    let alias = serde_json::to_string(alias).unwrap_or_else(|_| "\"\"".into());
    curve_json(pipe_request(&format!(
        r#"{{"cmd":"alias_set","id":{channel},"alias":{alias}}}"#
    ))?)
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
    fn profile_state_reads_both_kinds_and_aliases() {
        // 服务侧真实回执的裁剪版：定速与曲线都在同一张表里，字段名是 camelCase。
        let text = r#"{"ok":true,"version":2,"path":"C:\\ProgramData\\Dockio\\fan-profiles.json",
            "loadReason":"profiles_migrated",
            "sources":[{"id":"Intel Core i9-9900K::CPU Package","name":"CPU Package","value":66}],
            "aliases":{"Fan #1":"机箱后","Fan #2":"CPU 风扇"},
            "profiles":[
              {"id":"p-static","name":"机箱常速 50%","type":"static","targets":["Fan #1"],
               "enabled":true,"seq":9,"percent":50},
              {"id":"p-curve","name":"CPU 曲线","type":"curve","targets":["Fan #2"],
               "enabled":false,"seq":3,"source":"Intel Core i9-9900K::CPU Package",
               "points":[[40,30],[70,80]],"hysteresisPercent":3,"startDelaySec":5}]}"#;
        let state: ProfileState = serde_json::from_str(text).unwrap();
        assert!(state.ok);
        assert_eq!(state.version, 2);
        assert_eq!(state.load_reason.as_deref(), Some("profiles_migrated"));
        assert_eq!(state.aliases.get("Fan #1").map(String::as_str), Some("机箱后"));
        assert_eq!(state.profiles.len(), 2);

        let stat = &state.profiles[0];
        assert_eq!(stat.kind, "static");
        assert_eq!(stat.percent, Some(50.0));
        assert_eq!(stat.targets, vec!["Fan #1".to_string()]);
        assert!(stat.enabled);

        let curve = &state.profiles[1];
        assert_eq!(curve.kind, "curve");
        assert_eq!(curve.percent, None);
        assert_eq!(curve.source.as_deref(), Some("Intel Core i9-9900K::CPU Package"));
        assert_eq!(curve.points, vec![(40.0, 30.0), (70.0, 80.0)]);
        assert_eq!(curve.hysteresis_percent, Some(3.0));
        assert!(!curve.enabled);
    }

    #[test]
    fn profile_state_carries_channel_ownership() {
        // 手改档留下两方案共用一路时，界面要靠 owner / others 把「谁管、谁让位」说出来。
        let text = r#"{"ok":true,"version":2,
            "profiles":[{"id":"a","type":"curve","source":"s","targets":["Fan #1"],"points":[[40,30],[70,80]],"enabled":true}],
            "conflicts":[{"channel":"Fan #1","owner":"b","others":["a"]}]}"#;
        let state: ProfileState = serde_json::from_str(text).unwrap();
        assert_eq!(state.conflicts.len(), 1);
        assert_eq!(state.conflicts[0].channel, "Fan #1");
        assert_eq!(state.conflicts[0].owner, "b");
        assert_eq!(state.conflicts[0].others, vec!["a".to_string()]);
    }

    #[test]
    fn profile_state_tolerates_missing_optional_fields() {
        // 坏档只报原因、不给方案：界面要靠这份「空 + 原因」说话，不能因为缺字段就整条 Err。
        let text = r#"{"ok":true,"version":2,"loadReason":"profile_store_corrupt:JsonReaderException"}"#;
        let state: ProfileState = serde_json::from_str(text).unwrap();
        assert!(state.profiles.is_empty());
        assert!(state.sources.is_empty());
        assert!(state.aliases.is_empty());
        assert_eq!(state.load_reason.as_deref(), Some("profile_store_corrupt:JsonReaderException"));
    }

    #[test]
    fn profile_save_uses_camel_case_and_the_type_field_on_the_wire() {
        let profile = FanProfile {
            id: "cpu-main".into(),
            name: "CPU".into(),
            kind: "curve".into(),
            targets: vec!["c".into()],
            enabled: true,
            seq: 1,
            percent: None,
            source: Some("s".into()),
            points: vec![(40.0, 30.0), (70.0, 80.0)],
            hysteresis_percent: Some(3.0),
            start_delay_sec: Some(5.0),
            step_percent: Some(8.0),
            start_percent: None,
            stop_percent: None,
        };
        let text = serde_json::to_string(&profile).unwrap();
        assert!(text.contains("\"type\":\"curve\""));
        assert!(text.contains("\"hysteresisPercent\":3"));
        assert!(text.contains("\"startDelaySec\":5"));
        // 新三项必须真上线：漏了 rename，服务侧就永远收到 null，界面填了等于没填。
        assert!(text.contains("\"stepPercent\":8"));
        assert!(text.contains("\"points\":[[40,30],[70,80]]") || text.contains("\"points\":[[40.0,30.0],[70.0,80.0]]"));
    }

    #[test]
    fn displaced_list_says_who_was_stopped_and_where() {
        // 启用即抢占的回执：界面据此把被抢的那张卡标成「已停用（被 X 接管）」。
        let text = r#"{"ok":true,"id":"p-curve","enabled":true,"released":0,
            "displaced":[{"id":"p-static","name":"机箱常速 50%","channels":["Fan #1"]}]}"#;
        let value: serde_json::Value = serde_json::from_str(text).unwrap();
        let rows: Vec<ProfileDisplacement> =
            serde_json::from_value(value["displaced"].clone()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "p-static");
        assert_eq!(rows[0].name, "机箱常速 50%");
        assert_eq!(rows[0].channels, vec!["Fan #1".to_string()]);
    }
}
