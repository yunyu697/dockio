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
    /// 这一行在启动项清单里的 id（`<source>:<name>`）；不是自启项就是 `None`。
    ///
    /// 由体检装配时填：同一个镜像名可能是自启项，也可能是计划任务或服务拉起的。
    /// 前者能一键跳到启动项页那一行去关，后者跳过去只会扑空——所以要分清楚，
    /// 不能对每个慢应用都摆一个「在启动项里看」的按钮。
    pub startup_id: Option<String>,
    /// 这一行对应的计划任务全路径（`\Microsoft\Windows\...`），不是计划任务就是 `None`。
    ///
    /// 同样由体检装配时填：按任务 ExecAction 的镜像名匹配，**只有唯一命中才给**。
    /// 同一个 exe 被一串任务共用的情形（更新器、遥测）指错一条比不给更糟。
    pub task_path: Option<String>,
    /// 这一行对应的服务名（SCM 的短名，如 `Winmgmt`），不是服务拉起的就是 `None`。
    ///
    /// 只有唯一命中才给：`svchost.exe` 这类共享宿主会挂一串服务，按镜像名匹配
    /// 必然同时命中十几条，指哪一条都是猜。
    pub service_name: Option<String>,
    /// 命中多条时的候选（只放计划任务与服务）。唯一命中不进这里——那时
    /// `task_path` / `service_name` 已经是答案，再列一遍是同一条说两次。
    ///
    /// 上限 [`CANDIDATE_LIMIT`]，超出的条数记在 `candidate_total` 里，
    /// 这样界面上能说「还可能有 N 条」而不是假装只有这几条。
    pub candidates: Vec<SlowCandidate>,
    /// 匹配到的候选总条数（含没列出来的）。0 表示一个都没命中。
    pub candidate_total: usize,
    /// 这一行背后的处置账：处置还在位时体检要说「已处置」，
    /// 否则用户关完回来看到的还是同一行红字，等于不认账。
    pub deed: Option<SlowDeed>,
}

/// 一个「可能是它」的候选。
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SlowCandidate {
    /// `task` / `service`。
    pub kind: String,
    /// 计划任务的全路径，或服务的短名。
    pub id: String,
    /// 给人看的名字（任务的显示名 / 服务的显示名）。
    pub label: String,
}

/// 慢应用背后那笔处置账的当前结论。
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SlowDeed {
    /// `startup` / `task` / `service`。
    pub kind: String,
    /// 处置动作：`disable` / `enable` / `remove` / `disable_start`。
    pub action: String,
    /// 处置时刻（Unix 秒）。
    pub at: i64,
    /// 现算的结论：只有 `kept` / `pending` 才算「处置在位」。
    pub verdict: String,
}

/// 候选清单上限：再多就不列了，界面只报「还可能有 N 条」。
pub const CANDIDATE_LIMIT: usize = 5;

/// 判「跟平时差不多」至少要几次历史开机。
///
/// 一次开机就能当「平时」的话，第一次量的那次永远既是本次又是基准——
/// 这种参照等于没有。
pub const TREND_MIN_HISTORY: usize = 2;
/// 绝对噪声线：整机差 3 秒以内不下「更快/更慢」的结论。
pub const TREND_SAME_FLOOR_MS: u64 = 3_000;
/// 相对噪声线：差不到中位数的 10% 也算「差不多」。
pub const TREND_SAME_RATIO: f64 = 0.10;

/// 两种判据：整机（用户感知的「开机要等多久」）与进桌面后仍在忙
/// （这一段才是 Dockio 管得着的，关自启、清临时文件都落在这里）。
pub const TREND_INSUFFICIENT: &str = "insufficient";
pub const TREND_FASTER: &str = "faster";
pub const TREND_SAME: &str = "same";
pub const TREND_SLOWER: &str = "slower";

/// 开机耗时的参照线。
///
/// 「86.3 秒」这个数字本身不含信息——同一台机器上 34 秒和 90 秒都出现过，
/// 用户要知道的是「这次算不算慢」。所以参照只在历史够的时候给结论：
/// 历史不足两次时宁可不说，也不拿一次开机冒充「平时」。
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Trend {
    /// 参与统计的开机次数（含本次）。
    pub count: usize,
    /// 历史样本数（不含本次）。小于 [`TREND_MIN_HISTORY`] 时结论恒为 insufficient。
    pub history: usize,
    /// 历史整机耗时的中位数。
    pub boot_median_ms: Option<u64>,
    /// 本次整机耗时相对中位数的差（正数 = 更慢）。
    pub boot_delta_ms: Option<i64>,
    /// 历史「进桌面后仍在忙」的中位数。
    pub post_median_ms: Option<u64>,
    /// 本次「进桌面后」相对中位数的差（正数 = 更慢）。
    pub post_delta_ms: Option<i64>,
    /// `insufficient` / `faster` / `same` / `slower`。
    pub verdict: String,
}

/// 样本中位数（偶数个取中间两个的均值）。空样本给 `None`，不返回 0 冒充。
pub fn median_of(mut values: Vec<u64>) -> Option<u64> {
    if values.is_empty() {
        return None;
    }
    values.sort_unstable();
    let mid = values.len() / 2;
    if values.len() % 2 == 1 {
        Some(values[mid])
    } else {
        Some((values[mid - 1] + values[mid]) / 2)
    }
}

/// 现算参照线。`samples` 必须新到旧（[`parse`] 已按这个顺序给）。
pub fn trend_of(samples: &[BootSample]) -> Trend {
    let latest = samples.first();
    let history: Vec<&BootSample> = samples.iter().skip(1).collect();
    let boot_median = median_of(history.iter().map(|s| s.boot_ms).collect());
    let post_median = median_of(history.iter().map(|s| s.post_boot_ms).collect());

    let boot_delta = match (latest, boot_median) {
        (Some(s), Some(m)) => Some(s.boot_ms as i64 - m as i64),
        _ => None,
    };
    let post_delta = match (latest, post_median) {
        (Some(s), Some(m)) => Some(s.post_boot_ms as i64 - m as i64),
        _ => None,
    };

    let verdict = match (boot_delta, boot_median) {
        (Some(delta), Some(median)) if history.len() >= TREND_MIN_HISTORY => {
            let abs = delta.unsigned_abs() as f64;
            // 两条噪声线取「或」：大机器差 10 秒是噪声（相对不到 10%），
            // 小机器差 4 秒也是噪声（绝对值不到 3 秒）。
            if delta.unsigned_abs() < TREND_SAME_FLOOR_MS
                || abs / (median as f64) < TREND_SAME_RATIO
            {
                TREND_SAME
            } else if delta > 0 {
                TREND_SLOWER
            } else {
                TREND_FASTER
            }
        }
        _ => TREND_INSUFFICIENT,
    };

    Trend {
        count: samples.len(),
        history: history.len(),
        boot_median_ms: boot_median,
        boot_delta_ms: boot_delta,
        post_median_ms: post_median,
        post_delta_ms: post_delta,
        verdict: verdict.to_string(),
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct BootPerf {
    /// 最近几次开机，新到旧。
    pub samples: Vec<BootSample>,
    /// 这次开机相对最近几次的参照线。样本不足时它是 insufficient，不给结论。
    pub trend: Trend,
    /// 最近一次开机里最慢的几个应用，耗时降序。
    pub slow_apps: Vec<SlowApp>,
}

/// 最近一次开机里某个应用的启动耗时。
///
/// 与 `SlowApp` 的区别只有一个：这里**不设下限、不截断**。榜是给「谁最拖」
/// 看的，这张表是给启动项逐条对账用的——一条 800 ms 的自启项在榜上永远不
/// 出现，但用户要关它时，那 800 ms 也是他自己等掉的。
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct AppCost {
    /// 镜像名，小写（`msedge.exe`）。启动项命令行解析出的名字按同一规则归一。
    pub image: String,
    /// 这次启动它一共花了多久。
    pub total_ms: u64,
    /// 其中比预期多花的时间。
    pub extra_ms: u64,
}

/// 最近一次开机的应用耗时表。
#[derive(Debug, Clone, Serialize)]
pub struct AppCosts {
    /// 那次开机的起始时刻（UTC ISO），没有日志时为空串。
    pub at: String,
    /// 按总耗时降序。
    pub apps: Vec<AppCost>,
}

/// 启动项对账结果：`costs` 与调用方传进来的命令行**逐位对应**，
/// 对不上的位置是 `None`（这次开机没记到它，不是 0 秒）。
#[derive(Debug, Clone, Serialize)]
pub struct StartupCosts {
    pub at: String,
    pub costs: Vec<Option<AppCost>>,
    /// 每条命令行解析出的镜像名，与 `costs` 一样逐位对应。
    ///
    /// 单列出来是为了让前端能「按镜像名认行」——体检页说「msedge.exe 拖了
    /// 63 秒」，要跳到启动项页的那一行，靠的就是这份名字。名字只在 Rust 侧
    /// 解析一次，前端只做比较，不重写一遍命令行解析：同一条规则有两份实现，
    /// 迟早对不上，那时光耗会挂到另一个程序头上。
    pub images: Vec<Option<String>>,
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

/// 最近一次开机的逐应用耗时表（全量）。没权限同样返回 `ERR_ELEVATION`。
pub fn app_costs() -> Result<AppCosts, String> {
    let xml = query_xml()?;
    Ok(parse_app_costs(&xml))
}

/// 把「启动项命令行清单」与「那次开机的应用耗时表」按位对上。
///
/// 两条硬口径：`costs[i]` 只对 `commands[i]` 负责，绝不按名字重新匹配一遍；
/// `images[i]` 无论这次开机有没有记到耗时都要给——前端要靠它认行（体检页点
/// 过来定位就是这么做的）。解析不出可执行文件名的位置，两个都是 `None`。
pub fn startup_costs_for(commands: &[String], apps: &[AppCost], at: &str) -> StartupCosts {
    let images: Vec<Option<String>> = commands.iter().map(|command| image_of(command)).collect();
    let costs = images
        .iter()
        .map(|image| {
            image
                .as_ref()
                .and_then(|image| apps.iter().find(|app| &app.image == image).cloned())
        })
        .collect();
    StartupCosts {
        at: at.to_string(),
        costs,
        images,
    }
}

/// 从一条自启动命令行里取「真正干活的那个可执行文件名」，小写。
///
/// 命令行形态比想象中杂：带引号的完整路径、裸路径、`cmd /c "…"` 套壳、
/// `rundll32.exe "x.dll",Entry`（101 事件把这类记为 rundll32.exe 本身）。
/// 所以先取第一个像可执行文件的 token；若它只是壳（cmd / powershell /
/// wscript…），继续往后找，找不到才算壳本身。
pub fn image_of(command: &str) -> Option<String> {
    const SHELL_HOSTS: &[&str] = &[
        "cmd.exe",
        "powershell.exe",
        "pwsh.exe",
        "wscript.exe",
        "cscript.exe",
        "rundll32.exe",
        "mshta.exe",
    ];
    const SUFFIXES: &[&str] = &[".exe", ".com", ".bat", ".cmd", ".lnk"];

    let mut rest = command.trim();
    let mut host: Option<String> = None;
    while !rest.trim().is_empty() {
        rest = rest.trim_start();
        let (token, tail) = match rest.strip_prefix('"') {
            Some(stripped) => match stripped.find('"') {
                Some(end) => (&stripped[..end], &stripped[end + 1..]),
                None => (stripped, ""),
            },
            None => match rest.find(char::is_whitespace) {
                Some(end) => (&rest[..end], &rest[end..]),
                None => (rest, ""),
            },
        };
        rest = tail;

        let base = token
            .rsplit(|c| c == '\\' || c == '/')
            .next()
            .unwrap_or("")
            .trim_matches('"')
            .to_ascii_lowercase();
        if base.is_empty() || !SUFFIXES.iter().any(|s| base.ends_with(s)) {
            continue;
        }
        if SHELL_HOSTS.contains(&base.as_str()) {
            // 壳后面才是真正启动的程序，先把壳记下当兜底。
            host = Some(base);
            continue;
        }
        return Some(base);
    }
    host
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
        // 归到哪个启动项 / 计划任务 / 服务，由 health 装配时判定（那里才有清单）。
        startup_id: None,
        task_path: None,
        service_name: None,
        candidates: Vec::new(),
        candidate_total: 0,
        deed: None,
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

    BootPerf {
        trend: trend_of(&samples),
        samples,
        slow_apps,
    }
}

/// 逐应用耗时表：只取最近一次开机，不设下限、不截断；同一镜像重复记时取较大者。
pub fn parse_app_costs(xml: &str) -> AppCosts {
    let mut latest: Option<String> = None;
    let mut stamped: Vec<(String, AppCost)> = Vec::new();

    for block in blocks(xml) {
        match event_id(block) {
            Some(100) => {
                if let Some(sample) = boot_sample(block) {
                    if latest.as_ref().map_or(true, |cur| sample.at > *cur) {
                        latest = Some(sample.at);
                    }
                }
            }
            Some(101) => {
                if let Some(app) = slow_app(block) {
                    stamped.push((
                        app.at,
                        AppCost {
                            image: app.name.to_ascii_lowercase(),
                            total_ms: app.total_ms,
                            extra_ms: app.extra_ms,
                        },
                    ));
                }
            }
            _ => {}
        }
    }

    let mut apps: Vec<AppCost> = Vec::new();
    for (at, cost) in stamped {
        if latest.as_ref() != Some(&at) {
            continue;
        }
        match apps.iter_mut().find(|a| a.image == cost.image) {
            Some(slot) => {
                if cost.total_ms > slot.total_ms {
                    *slot = cost;
                }
            }
            None => apps.push(cost),
        }
    }
    apps.sort_by(|a, b| b.total_ms.cmp(&a.total_ms).then_with(|| a.image.cmp(&b.image)));

    AppCosts {
        at: latest.unwrap_or_default(),
        apps,
    }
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

    /// 中位数：奇数取中间、偶数取中间两个的均值；空样本给 None 而不是 0。
    #[test]
    fn median_of_is_honest_about_empty() {
        assert_eq!(median_of(vec![]), None);
        assert_eq!(median_of(vec![7]), Some(7));
        assert_eq!(median_of(vec![9, 1, 5]), Some(5));
        assert_eq!(median_of(vec![10, 2, 8, 4]), Some(6));
    }

    fn sample(at: &str, boot_ms: u64, post_ms: u64) -> BootSample {
        BootSample {
            at: at.to_string(),
            boot_ms,
            main_path_ms: 0,
            post_boot_ms: post_ms,
            startup_apps: 0,
            logon_wait_ms: 0,
            devices_ms: 0,
            explorer_ms: 0,
            degraded: false,
        }
    }

    /// 一次开机当不了「平时」：历史不足两次时不许下结论。
    #[test]
    fn trend_needs_history_before_judging() {
        let one = trend_of(&[sample("a", 90_000, 40_000)]);
        assert_eq!(one.verdict, TREND_INSUFFICIENT);
        assert_eq!(one.history, 0);
        assert_eq!(one.boot_median_ms, None);

        // 两条：历史只有一条，仍然不给结论。
        let two = trend_of(&[sample("b", 90_000, 40_000), sample("a", 30_000, 10_000)]);
        assert_eq!(two.verdict, TREND_INSUFFICIENT);
        assert_eq!(two.history, 1);
        // 中位数与差值照给：它们是事实，只是不下「更快/更慢」的判词。
        assert_eq!(two.boot_median_ms, Some(30_000));
        assert_eq!(two.boot_delta_ms, Some(60_000));
    }

    /// 差得明显才说更慢，并且两条参照各算各的。
    #[test]
    fn trend_says_slower_with_both_references() {
        let t = trend_of(&[
            sample("d", 86_300, 69_900),
            sample("c", 34_500, 18_500),
            sample("b", 36_000, 20_000),
            sample("a", 33_000, 17_000),
        ]);
        assert_eq!(t.verdict, TREND_SLOWER);
        assert_eq!(t.history, 3);
        // 历史整机 33.0 / 34.5 / 36.0 → 中位 34.5
        assert_eq!(t.boot_median_ms, Some(34_500));
        assert_eq!(t.boot_delta_ms, Some(51_800));
        // 进桌面后同样是中位数（17.0 / 18.5 / 20.0）
        assert_eq!(t.post_median_ms, Some(18_500));
        assert_eq!(t.post_delta_ms, Some(51_400));
    }

    /// 噪声不许喊「更快了」：绝对 3 秒线与相对 10% 线取「或」。
    #[test]
    fn trend_ignores_noise() {
        // 36.0 vs 中位 34.5：差 1.5 秒，不到 3 秒线。
        let small = trend_of(&[
            sample("c", 36_000, 18_000),
            sample("b", 34_500, 18_500),
            sample("a", 34_000, 18_000),
        ]);
        assert_eq!(small.verdict, TREND_SAME);

        // 大机器：200 s vs 中位 190 s 差 10 秒（>3 秒），但相对只有 5%。
        let big = trend_of(&[
            sample("c", 200_000, 90_000),
            sample("b", 190_000, 80_000),
            sample("a", 191_000, 85_000),
        ]);
        assert_eq!(big.verdict, TREND_SAME);

        // 反向也对称：明显更快就说更快。
        let fast = trend_of(&[
            sample("c", 30_000, 10_000),
            sample("b", 60_000, 40_000),
            sample("a", 62_000, 41_000),
        ]);
        assert_eq!(fast.verdict, TREND_FASTER);
    }

    #[test]
    fn app_costs_keep_every_app_of_the_latest_boot() {
        let costs = parse_app_costs(SAMPLE);
        assert_eq!(costs.at, "2026-12-19T11:04:01.901Z");
        // 榜上只留 3 秒以上的，对账表要全留：1200 ms 的 tiny.exe 也在。
        assert_eq!(costs.apps.len(), 2);
        assert_eq!(costs.apps[0].image, "msedge.exe");
        assert_eq!(costs.apps[0].total_ms, 63170);
        assert_eq!(costs.apps[0].extra_ms, 58170);
        assert_eq!(costs.apps[1].image, "tiny.exe");
    }

    #[test]
    fn app_costs_drop_an_older_boot() {
        let older = SAMPLE.replace(
            "<Data Name='StartTime'>2026-12-19T11:04:01.9010586Z</Data><Data Name='Name'>msedge.exe</Data>",
            "<Data Name='StartTime'>2026-12-01T09:00:00.0000000Z</Data><Data Name='Name'>msedge.exe</Data>",
        );
        let costs = parse_app_costs(&older);
        // 只剩 tiny.exe 属于最新那次开机。
        assert_eq!(costs.apps.len(), 1);
        assert_eq!(costs.apps[0].image, "tiny.exe");
    }

    #[test]
    fn image_of_reads_the_real_executable() {
        assert_eq!(
            image_of(
                "\"C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe\" --no-startup-window"
            )
            .as_deref(),
            Some("msedge.exe")
        );
        assert_eq!(
            image_of("C:\\Program Files\\Tencent\\WeType\\wetype_update.exe").as_deref(),
            Some("wetype_update.exe")
        );
        // 套壳：壳不干活，后面那个才是被启动的程序。
        assert_eq!(
            image_of("cmd.exe /c \"D:\\Green\\oldtool\\run.bat\"").as_deref(),
            Some("run.bat")
        );
        // 只有壳且后面没有可执行文件时，壳本身就是 101 里记的那个进程。
        assert_eq!(
            image_of("rundll32.exe \"C:\\d.dll\",Entry").as_deref(),
            Some("rundll32.exe")
        );
        assert_eq!(image_of("   "), None);
    }

    /// 逐位对账：第三个命令行套着 cmd 壳，也必须是第三位拿到 Thunder 的耗时；
    /// 解析不出来的位置两个值都是 None，不往前后挪。
    #[test]
    fn startup_costs_line_up_position_by_position() {
        let apps = vec![
            AppCost {
                image: "msedge.exe".to_string(),
                total_ms: 63_170,
                extra_ms: 58_170,
            },
            AppCost {
                image: "thunder.exe".to_string(),
                total_ms: 5_230,
                extra_ms: 4_230,
            },
        ];
        let commands = vec![
            "\"C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe\" --no-startup-window"
                .to_string(),
            "not-a-path".to_string(),
            "cmd.exe /c \"D:\\Thunder\\Thunder.exe\" --boot".to_string(),
        ];
        let out = startup_costs_for(&commands, &apps, "at");
        assert_eq!(out.images.len(), 3);
        assert_eq!(out.costs.len(), 3);
        assert_eq!(out.images[0].as_deref(), Some("msedge.exe"));
        assert_eq!(out.costs[0].as_ref().map(|c| c.total_ms), Some(63_170));
        assert_eq!(out.images[1], None);
        assert!(out.costs[1].is_none());
        assert_eq!(out.images[2].as_deref(), Some("thunder.exe"));
        assert_eq!(out.costs[2].as_ref().map(|c| c.extra_ms), Some(4_230));
    }

    /// 这次开机没记到它，镜像名仍然要给——前端要靠它把体检页那一行认出来。
    #[test]
    fn startup_costs_keep_the_image_when_boot_did_not_record_it() {
        let commands = vec!["D:\\Green\\oldtool\\run.bat".to_string()];
        let out = startup_costs_for(&commands, &[], "at");
        assert_eq!(out.images[0].as_deref(), Some("run.bat"));
        assert!(out.costs[0].is_none());
    }
}
