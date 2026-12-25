// 开机账：读 Windows 自己的诊断性能日志。
//
// 这份日志由系统在每次开机后写入，记录整机启动各阶段耗时、那次开机
// 实际加载了多少启动项、以及哪些应用在启动阶段拖了多久。任务管理器
// 「启动」页上的影响评级，源头就是这批事件——所以这里读的是同一份
// 事实，不是估出来的分数。
//
// 只读两件事：
//   100 —— 整机启动：总耗时、到桌面可用、进桌面后仍在忙、启动项条数
//   101 —— 单次启动阶段里某个应用花了多久、其中比预期多花多久
//
// 通道 ACL 只给管理员：普通账号连 evtx 文件都打不开。所以拿不到不是
// 「这台机器没有数据」，而是「这个账号量不到」，调用方据此给提权出口，
// 不要把它当成 0。

use serde::Serialize;
use std::os::windows::process::CommandExt;
use std::process::Command;

const CHANNEL: &str = "Microsoft-Windows-Diagnostics-Performance/Operational";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 读不到时的稳定标识：调用方据此区分「需要提权」和「真的坏了」。
pub const ERR_ELEVATION: &str = "elevation_required";

/// 保留最近几次开机，够看出趋势就行。
const MAX_SAMPLES: usize = 6;
/// 单次开机最多列几个慢应用。
const MAX_SLOW_APPS: usize = 5;
/// 低于这个耗时的应用不进榜：启动阶段几百毫秒的差异没有说服力。
const SLOW_APP_FLOOR_MS: u64 = 3000;

/// 一次开机的读数。全部来自那条 100 事件，没有任何推算。
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct BootSample {
    /// 这次开机的起始时刻（UTC，ISO 8601，毫秒精度）。前端按本地时区显示。
    pub at: String,
    /// 整机从开机到日志记录的完整耗时。
    pub boot_ms: u64,
    /// 到桌面可用的主路径耗时。
    pub main_path_ms: u64,
    /// 进桌面之后系统仍在忙的时间。
    pub post_boot_ms: u64,
    /// 这次开机实际加载的启动项条数（系统记的，不是当前配置）。
    pub startup_apps: u32,
    /// 等用户登录完成的时间。
    pub logon_wait_ms: u64,
    /// 设备初始化。
    pub devices_ms: u64,
    /// 资源管理器初始化。
    pub explorer_ms: u64,
    /// 系统自己判定这次比平时慢。
    pub degraded: bool,
}

/// 启动阶段拖后腿的一个应用。
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SlowApp {
    pub name: String,
    pub path: String,
    /// 这次启动它一共花了多久。
    pub total_ms: u64,
    /// 其中比预期多花的时间。
    pub extra_ms: u64,
    /// 属于哪一次开机。
    pub at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct BootPerf {
    /// 最近几次开机，新到旧。
    pub samples: Vec<BootSample>,
    /// 最近一次开机里最慢的几个应用，耗时降序。
    pub slow_apps: Vec<SlowApp>,
}

// ---- 取数 ----

fn wevtutil() -> String {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
    format!("{root}\\System32\\wevtutil.exe")
}

/// 拉原始事件 XML。失败时把「没权限」和「其它错」分开，别混成一个。
fn query_xml() -> Result<String, String> {
    let output = Command::new(wevtutil())
        .args([
            "qe",
            CHANNEL,
            "/q:*[System[(EventID=100 or EventID=101)]]",
            "/c:300",
            "/rd:true",
            "/f:xml",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("wevtutil 启动失败：{e}"))?;

    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    if !output.status.success() {
        let code = output.status.code();
        if code == Some(5) || stderr.contains("Access is denied") {
            return Err(ERR_ELEVATION.to_string());
        }
        return Err(format!(
            "wevtutil 退出码 {code:?}：{}",
            stderr.trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

/// 读一次。没权限就返回 `ERR_ELEVATION`。
pub fn read() -> Result<BootPerf, String> {
    let xml = query_xml()?;
    Ok(parse(&xml))
}

// ---- 解析（输入是 wevtutil 的 XML，可单测） ----

/// 把整段输出切成一条条 `<Event>…</Event>`。
fn blocks(xml: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<Event ") {
        let tail = &rest[start..];
        match tail.find("</Event>") {
            Some(end) => {
                out.push(&tail[..end + "</Event>".len()]);
                rest = &tail[end + "</Event>".len()..];
            }
            None => break,
        }
    }
    out
}

/// 事件 ID。
fn event_id(block: &str) -> Option<u32> {
    let start = block.find("<EventID>")? + "<EventID>".len();
    let end = block[start..].find("</EventID>")? + start;
    block[start..end].trim().parse().ok()
}

/// 取一个 `<Data Name='X'>…</Data>` 的值，已反转义。
fn data(block: &str, name: &str) -> Option<String> {
    let needle = format!("<Data Name='{name}'>");
    let start = block.find(&needle)? + needle.len();
    let end = block[start..].find("</Data>")? + start;
    Some(unescape(block[start..end].trim()))
}

/// 事件的记录时刻（UTC ISO）。
fn system_time(block: &str) -> Option<String> {
    let needle = "TimeCreated SystemTime='";
    let start = block.find(needle)? + needle.len();
    let end = block[start..].find('\'')? + start;
    Some(normalize_time(&block[start..end]))
}

fn normalize_time(raw: &str) -> String {
    // 事件里是 7 位小数秒（…:54.8663753Z），JS 只保证认 3 位，截掉多余的。
    match raw.find('.') {
        Some(dot) => {
            let (head, tail) = raw.split_at(dot + 1);
            let digits: String = tail.chars().take(3).collect();
            format!("{head}{digits}Z")
        }
        None => raw.to_string(),
    }
}

fn unescape(raw: &str) -> String {
    raw.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn num(block: &str, name: &str) -> Option<u64> {
    data(block, name)?.trim().parse().ok()
}

fn truthy(block: &str, name: &str) -> bool {
    matches!(
        data(block, name).as_deref(),
        Some(v) if v.eq_ignore_ascii_case("true")
    )
}

fn boot_sample(block: &str) -> Option<BootSample> {
    let boot_ms = num(block, "BootTime")?;
    // 起始时刻优先用事件自带的 BootStartTime，缺了退到记录时刻。
    let at = data(block, "BootStartTime")
        .map(|v| normalize_time(&v))
        .or_else(|| system_time(block))?;
    Some(BootSample {
        at,
        boot_ms,
        main_path_ms: num(block, "MainPathBootTime").unwrap_or(0),
        post_boot_ms: num(block, "BootPostBootTime").unwrap_or(0),
        startup_apps: num(block, "BootNumStartupApps").unwrap_or(0) as u32,
        logon_wait_ms: num(block, "UserLogonWaitDuration").unwrap_or(0),
        devices_ms: num(block, "BootDevicesInitTime").unwrap_or(0),
        explorer_ms: num(block, "BootExplorerInitTime").unwrap_or(0),
        degraded: truthy(block, "BootIsDegradation"),
    })
}

fn slow_app(block: &str) -> Option<SlowApp> {
    let name = data(block, "Name")?.trim().to_string();
    if name.is_empty() {
        return None;
    }
    let total_ms = num(block, "TotalTime")?;
    let at = data(block, "StartTime")
        .map(|v| normalize_time(&v))
        .or_else(|| system_time(block))?;
    Some(SlowApp {
        name,
        path: data(block, "Path").unwrap_or_default(),
        total_ms,
        extra_ms: num(block, "DegradationTime").unwrap_or(0),
        at,
    })
}

/// 把 XML 折成开机账。`slow_apps` 只取最近一次开机那一批：
/// 101 事件的 StartTime 与 100 事件的 BootStartTime 是同一个值。
pub fn parse(xml: &str) -> BootPerf {
    let mut samples: Vec<BootSample> = Vec::new();
    let mut apps: Vec<SlowApp> = Vec::new();

    for block in blocks(xml) {
        match event_id(block) {
            Some(100) => {
                if let Some(sample) = boot_sample(block) {
                    samples.push(sample);
                }
            }
            Some(101) => {
                if let Some(app) = slow_app(block) {
                    apps.push(app);
                }
            }
            _ => {}
        }
    }

    // 日志是倒序读的，但别依赖这个前提：按开机时刻新到旧排。
    samples.sort_by(|a, b| b.at.cmp(&a.at));
    samples.truncate(MAX_SAMPLES);

    let latest = samples.first().map(|s| s.at.clone());
    let mut slow_apps: Vec<SlowApp> = apps
        .into_iter()
        .filter(|a| Some(&a.at) == latest.as_ref())
        .filter(|a| a.total_ms >= SLOW_APP_FLOOR_MS)
        .collect();
    slow_apps.sort_by(|a, b| {
        b.total_ms
            .cmp(&a.total_ms)
            .then_with(|| a.name.cmp(&b.name))
    });
    slow_apps.truncate(MAX_SLOW_APPS);

    BootPerf { samples, slow_apps }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><EventID>100</EventID><TimeCreated SystemTime='2026-12-19T11:05:54.8663753Z'/><Channel>Microsoft-Windows-Diagnostics-Performance/Operational</Channel></System><EventData><Data Name='BootStartTime'>2026-12-19T11:04:01.9010586Z</Data><Data Name='BootTime'>86279</Data><Data Name='MainPathBootTime'>16379</Data><Data Name='BootPostBootTime'>69900</Data><Data Name='BootNumStartupApps'>22</Data><Data Name='UserLogonWaitDuration'>1003</Data><Data Name='BootDevicesInitTime'>3264</Data><Data Name='BootExplorerInitTime'>3062</Data><Data Name='BootIsDegradation'>false</Data></EventData></Event><Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><EventID>101</EventID><TimeCreated SystemTime='2026-12-19T11:05:54.8664163Z'/><Channel>x</Channel></System><EventData><Data Name='StartTime'>2026-12-19T11:04:01.9010586Z</Data><Data Name='Name'>msedge.exe</Data><Data Name='FriendlyName'>TODO: &lt;File description&gt;</Data><Data Name='TotalTime'>63170</Data><Data Name='DegradationTime'>58170</Data><Data Name='Path'>C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe</Data></EventData></Event><Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><EventID>101</EventID><TimeCreated SystemTime='2026-12-19T11:05:54.8664163Z'/><Channel>x</Channel></System><EventData><Data Name='StartTime'>2026-12-19T11:04:01.9010586Z</Data><Data Name='Name'>tiny.exe</Data><Data Name='TotalTime'>1200</Data><Data Name='DegradationTime'>100</Data><Data Name='Path'>C:\tiny.exe</Data></EventData></Event>"#;

    #[test]
    fn parses_boot_sample_fields() {
        let perf = parse(SAMPLE);
        assert_eq!(perf.samples.len(), 1);
        let s = &perf.samples[0];
        assert_eq!(s.boot_ms, 86279);
        assert_eq!(s.main_path_ms, 16379);
        assert_eq!(s.post_boot_ms, 69900);
        assert_eq!(s.startup_apps, 22);
        assert_eq!(s.devices_ms, 3264);
        assert_eq!(s.explorer_ms, 3062);
        assert!(!s.degraded);
        // 7 位小数秒截到 3 位，前端才认。
        assert_eq!(s.at, "2026-12-19T11:04:01.901Z");
    }

    #[test]
    fn slow_apps_only_from_latest_boot_and_above_floor() {
        let perf = parse(SAMPLE);
        assert_eq!(perf.slow_apps.len(), 1);
        let app = &perf.slow_apps[0];
        assert_eq!(app.name, "msedge.exe");
        assert_eq!(app.total_ms, 63170);
        assert_eq!(app.extra_ms, 58170);
        // tiny.exe 在同一批里但不到下限，不该进榜。
        assert!(perf.slow_apps.iter().all(|a| a.name != "tiny.exe"));
    }

    #[test]
    fn friendly_name_entities_are_unescaped() {
        let block = blocks(SAMPLE)[1];
        assert_eq!(
            data(block, "FriendlyName").as_deref(),
            Some("TODO: <File description>")
        );
    }

    #[test]
    fn slow_apps_from_an_older_boot_are_dropped() {
        let older = SAMPLE.replace(
            "<Data Name='StartTime'>2026-12-19T11:04:01.9010586Z</Data><Data Name='Name'>msedge.exe</Data>",
            "<Data Name='StartTime'>2026-12-01T09:00:00.0000000Z</Data><Data Name='Name'>msedge.exe</Data>",
        );
        let perf = parse(&older);
        assert!(perf.slow_apps.is_empty(), "上一次开机的应用不能算进这次");
    }

    #[test]
    fn empty_log_still_parses() {
        let perf = parse("");
        assert!(perf.samples.is_empty());
        assert!(perf.slow_apps.is_empty());
    }

    #[test]
    fn missing_optional_fields_default_to_zero() {
        let thin = r#"<Event xmlns='x'><System><EventID>100</EventID></System><EventData><Data Name='BootStartTime'>2026-12-19T11:04:01.9010586Z</Data><Data Name='BootTime'>5000</Data></EventData></Event>"#;
        let perf = parse(thin);
        assert_eq!(perf.samples.len(), 1);
        assert_eq!(perf.samples[0].post_boot_ms, 0);
        assert_eq!(perf.samples[0].startup_apps, 0);
    }

    #[test]
    fn samples_sort_newest_first() {
        let two = SAMPLE.replace(
            "<Data Name='BootStartTime'>2026-12-19T11:04:01.9010586Z</Data>",
            "<Data Name='BootStartTime'>2026-12-10T08:00:00.0000000Z</Data>",
        );
        let xml = format!("{two}{SAMPLE}");
        let perf = parse(&xml);
        assert_eq!(perf.samples.len(), 2);
        assert_eq!(perf.samples[0].at, "2026-12-19T11:04:01.901Z");
    }
}
