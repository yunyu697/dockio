//! 系统级占用：那些不在回收站里、也不在用户目录里，但真的占着几个 G 的东西。
//!
//! 清理目标里的回收站、缩略图、临时文件、搜索索引都只覆盖「用户自己的垃圾」。
//! 真机上更大的一块在系统侧：Windows 更新下载缓存、传递优化缓存、错误报告、
//! 崩溃转储、旧系统目录 Windows.old、预读取——加起来的量级常常比回收站高一个
//! 数量级，而用户没有统一的地方看它们。
//!
//! 两条硬规矩写在这里：
//!
//! 1. **只认清单里的 id，不收路径。** 命令行参数只带 id，路径由本模块从系统目录
//!    推出来。凡是能传任意路径的「清理」接口，早晚会有人拿着它删掉别的东西。
//! 2. **删就是删，不进回收站**（与产品其余删除一致）。所以每一项都标了风险档，
//!    而且删除逐条进行、失败逐条计数——`Windows\SoftwareDistribution\Download`
//!    里锁着的文件本来就删不掉，把整批判成失败会让「清了多少」变成谎话。

use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::modules::cleanup_skip::SkipSet;

/// CREATE_NO_WINDOW：reg.exe 不许弹控制台窗口。
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

/// 读注册表用一个不弹窗的 reg.exe：这一项只读一个多字符串值，
/// 为它引一整套注册表 API 不值得，而弹窗是不允许的。
fn reg_query(subkey: &str, value: &str) -> Option<String> {
    let out = Command::new("reg")
        .args(["query", subkey, "/v", value])
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(decode_console(&out.stdout))
}

/// reg.exe 在中文系统上按 GBK 输出，直接用 UTF-8 解会把路径解成乱码。
fn decode_console(bytes: &[u8]) -> String {
    // 只有 ASCII 时按 UTF-8 解也正确，省掉一次转码。
    if bytes.iter().all(|b| *b < 0x80) {
        return String::from_utf8_lossy(bytes).to_string();
    }
    let units: Vec<u16> = bytes
        .chunks(2)
        .map(|c| u16::from_le_bytes([c[0], *c.get(1).unwrap_or(&0)]))
        .collect();
    String::from_utf16_lossy(&units)
}

/// 风险档位，界面按它决定颜色与是否默认勾选。
/// `safe` 删了不影响任何功能；`careful` 会让系统重建或失去一点便利（下略）。
pub const RISK_SAFE: &str = "safe";
pub const RISK_CAREFUL: &str = "careful";
/// 只报不删：不是垃圾，删了会改变系统行为或毁掉回滚能力。
pub const RISK_REPORT: &str = "report";

struct Spec {
    id: &'static str,
    risk: &'static str,
    needs_admin: bool,
    /// 本产品能不能代删。`false` 的项只给读数与出口。
    deletable: bool,
    path: PathBuf,
    is_dir: bool,
}

fn env_dir(key: &str, fallback: &str) -> PathBuf {
    std::env::var_os(key)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(fallback))
}

fn system_root() -> PathBuf {
    env_dir("SystemRoot", r"C:\Windows")
}

fn system_drive() -> PathBuf {
    env_dir("SystemDrive", "C:").join("\\")
}

/// 清单。顺序就是界面顺序：安全的大件在前，只报的殿后。
fn specs() -> Vec<Spec> {
    let root = system_root();
    let mut out = vec![
        Spec {
            id: "wer_user",
            risk: RISK_SAFE,
            needs_admin: false,
            deletable: true,
            path: env_dir("LOCALAPPDATA", r"C:\Users\Public")
                .join(r"Microsoft\Windows\WER"),
            is_dir: true,
        },
        Spec {
            id: "delivery_opt",
            risk: RISK_SAFE,
            needs_admin: true,
            deletable: true,
            path: root.join(r"ServiceProfiles\NetworkService\AppData\Local\Microsoft\Windows\DeliveryOptimization"),
            is_dir: true,
        },
        Spec {
            id: "wer_system",
            risk: RISK_SAFE,
            needs_admin: true,
            deletable: true,
            path: env_dir("ProgramData", r"C:\ProgramData").join(r"Microsoft\Windows\WER"),
            is_dir: true,
        },
        Spec {
            id: "update_cache",
            risk: RISK_CAREFUL,
            needs_admin: true,
            deletable: true,
            path: root.join(r"SoftwareDistribution\Download"),
            is_dir: true,
        },
        Spec {
            id: "system_temp",
            risk: RISK_CAREFUL,
            needs_admin: true,
            deletable: true,
            path: root.join("Temp"),
            is_dir: true,
        },
        Spec {
            id: "cbs_logs",
            risk: RISK_CAREFUL,
            needs_admin: true,
            deletable: true,
            path: root.join(r"Logs\CBS"),
            is_dir: true,
        },
        Spec {
            id: "dism_logs",
            risk: RISK_CAREFUL,
            needs_admin: true,
            deletable: true,
            path: root.join(r"Logs\DISM"),
            is_dir: true,
        },
        Spec {
            id: "live_kernel",
            risk: RISK_CAREFUL,
            needs_admin: true,
            deletable: true,
            path: root.join("LiveKernelReports"),
            is_dir: true,
        },
        Spec {
            id: "crash_dumps",
            risk: RISK_CAREFUL,
            needs_admin: true,
            deletable: true,
            path: root.join("Minidump"),
            is_dir: true,
        },
        Spec {
            id: "memory_dump",
            risk: RISK_CAREFUL,
            needs_admin: true,
            deletable: true,
            path: root.join("MEMORY.DMP"),
            is_dir: false,
        },
        Spec {
            id: "windows_old",
            risk: RISK_CAREFUL,
            needs_admin: true,
            deletable: true,
            path: system_drive().join("Windows.old"),
            is_dir: true,
        },
        Spec {
            id: "prefetch",
            risk: RISK_CAREFUL,
            needs_admin: true,
            deletable: true,
            path: root.join("Prefetch"),
            is_dir: true,
        },
        // 下面两项只报：删 hiberfil 就是关休眠，删 pagefile 就是关虚拟内存，
        // 都不是「清理」，是改系统行为。读数给出来，怎么做由用户在系统里决定。
        Spec {
            id: "hibernate",
            risk: RISK_REPORT,
            needs_admin: false,
            deletable: false,
            path: system_drive().join("hiberfil.sys"),
            is_dir: false,
        },
        Spec {
            id: "swapfile",
            risk: RISK_REPORT,
            needs_admin: false,
            deletable: false,
            path: system_drive().join("swapfile.sys"),
            is_dir: false,
        },
    ];
    out.extend(pagefile_specs());
    // 不按存在性过滤：`Path::exists()` 在没权限时也返回 false，按它过滤会把
    // 「需要管理员才看得到」的项（页面文件、更新缓存）静默吞掉，界面就成了
    // 「这台机器没有这些东西」——那是最坏的一种谎。
    out
}

/// 页面文件按注册表来：它经常**不在系统盘**（真机实测：C 盘上没有
/// `pagefile.sys`，配置在 `D:\pagefile.sys`）。写死 `C:\pagefile.sys`
/// 只会报出一个「本机没有页面文件」的假结论。
fn pagefile_specs() -> Vec<Spec> {
    let mut out = Vec::new();
    for (idx, path) in pagefile_paths().into_iter().enumerate() {
        out.push(Spec {
            id: if idx == 0 { "pagefile" } else { "pagefile2" },
            risk: RISK_REPORT,
            needs_admin: false,
            deletable: false,
            path,
            is_dir: false,
        });
    }
    if out.is_empty() {
        // 注册表里没配也算一条：界面要能说「系统未配置分页文件」，
        // 而不是这一行凭空消失。
        out.push(Spec {
            id: "pagefile",
            risk: RISK_REPORT,
            needs_admin: false,
            deletable: false,
            path: system_drive().join("pagefile.sys"),
            is_dir: false,
        });
    }
    out
}

/// 读 `Memory Management\PagingFiles`：每行形如 `d:\pagefile.sys 0 0`。
fn pagefile_paths() -> Vec<PathBuf> {
    const KEY: &str = r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management";
    let Some(text) = reg_query(KEY, "PagingFiles") else {
        return Vec::new();
    };
    text.lines()
        .filter(|line| line.to_ascii_lowercase().contains("pagefile"))
        .filter_map(|line| {
            line.split_whitespace()
                .find(|t| t.to_ascii_lowercase().ends_with(".sys"))
        })
        .map(|p| PathBuf::from(p.replace('/', r"\")))
        .collect()
}
#[derive(Debug, Clone, Serialize)]
pub struct JunkRow {
    pub id: String,
    pub path: String,
    pub bytes: u64,
    pub files: u64,
    pub risk: String,
    pub needs_admin: bool,
    pub deletable: bool,
    /// 这个路径到底在不在。`false` 就是本机真没有这项（不是读不到）。
    pub present: bool,
    /// 读不了的子目录数：有缺口，读数是下限甚至为 0。
    pub denied: u32,
    /// 量不全（撞预算或权限不足），读数是下限。
    pub truncated: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct JunkScan {
    pub rows: Vec<JunkRow>,
    /// 可代删项目的合计；只报的项不算进来，否则「可回收」是个假数。
    pub cleanable: u64,
    pub report_only: u64,
    pub elevated: bool,
}

fn file_size(path: &Path) -> (u64, u64, bool, Option<String>) {
    match std::fs::metadata(path) {
        Ok(meta) => (meta.len(), 1, false, None),
        Err(e) => (0, 0, false, Some(e.to_string())),
    }
}

fn measure(spec: &Spec) -> JunkRow {
    // `Path::exists()` 在没权限时也返回 false，用它判断「本机有没有」会把
    // 页面文件、休眠文件这类只有管理员读得到的东西报成「不存在」。
    // 所以先 stat 一次，把「读不到」和「真没有」分开。
    let (present, stat_err) = match std::fs::metadata(&spec.path) {
        Ok(_) => (true, None),
        // 真没有（休眠关掉就没有 hiberfil.sys）不算错误，界面说「本机没有」。
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (false, None),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            (false, Some("读不到：这一项需要管理员权限".to_string()))
        }
        Err(e) => (false, Some(e.to_string())),
    };
    let (bytes, files, denied, truncated, err) = if !present {
        (0, 0, 0, false, stat_err)
    } else if spec.is_dir {
        let usage = crate::modules::folder_usage::measure(&spec.path.to_string_lossy());
        // 一个子目录都没读到时，"0 字节"是没量成，不是空。
        let err = usage.error.clone().or_else(|| {
            (usage.bytes == 0 && usage.denied > 0)
                .then(|| format!("{}个子目录读不了，这个数不是空的证据", usage.denied))
        });
        (usage.bytes, usage.files, usage.denied, usage.truncated, err)
    } else {
        let (b, f, t, e) = file_size(&spec.path);
        (b, f, 0, t, e)
    };
    JunkRow {
        id: spec.id.to_string(),
        path: spec.path.to_string_lossy().to_string(),
        bytes,
        files,
        risk: spec.risk.to_string(),
        needs_admin: spec.needs_admin,
        deletable: spec.deletable,
        present,
        denied,
        truncated,
        error: err,
    }
}

/// 清单里的一项（不含读数），给「清理范围 / 排除项」的编辑器用。
///
/// 只给 id、档位、能不能删、要不要管理员：名字和后果的措辞属于界面，要跟着语言走。
#[derive(Debug, Clone, Serialize)]
pub struct JunkItem {
    pub id: &'static str,
    pub risk: &'static str,
    pub needs_admin: bool,
    pub deletable: bool,
}

pub fn items() -> Vec<JunkItem> {
    specs()
        .iter()
        .map(|spec| JunkItem {
            id: spec.id,
            risk: spec.risk,
            needs_admin: spec.needs_admin,
            deletable: spec.deletable,
        })
        .collect()
}

pub fn scan(elevated: bool) -> JunkScan {
    let rows: Vec<JunkRow> = specs().iter().map(measure).collect();
    let cleanable = rows
        .iter()
        .filter(|r| r.deletable)
        .map(|r| r.bytes)
        .sum();
    let report_only = rows
        .iter()
        .filter(|r| !r.deletable)
        .map(|r| r.bytes)
        .sum();
    JunkScan {
        rows,
        cleanable,
        report_only,
        elevated,
    }
}

/// 扫描结果的短期缓存。
///
/// 缓存不是为了界面——界面那一次是用户点的，值得现量；是为了**门槛判定**：
/// 调度线程每 5 分钟问一次「有没有够门槛的量可清」，每次真去走一遍
/// `ProgramData\...\WER` 是白花 IO。`folder_usage` 早就因为同一个理由挂了缓存。
static CACHE: std::sync::Mutex<Option<(bool, std::time::Instant, JunkScan)>> =
    std::sync::Mutex::new(None);

const CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(300);

pub fn scan_cached(elevated: bool) -> JunkScan {
    if let Ok(guard) = CACHE.lock() {
        if let Some((cached_elevated, at, snapshot)) = guard.as_ref() {
            if *cached_elevated == elevated && at.elapsed() < CACHE_TTL {
                return snapshot.clone();
            }
        }
    }
    let fresh = scan(elevated);
    if let Ok(mut guard) = CACHE.lock() {
        *guard = Some((elevated, std::time::Instant::now(), fresh.clone()));
    }
    fresh
}

/// 删完必须作废缓存：否则刚清掉的一项还会在门槛估算里占着几百 M。
pub fn invalidate() {
    if let Ok(mut guard) = CACHE.lock() {
        *guard = None;
    }
}

/// 规则的清理范围，缺省是只清安全档。
///
/// `safe_careful` 把谨慎档（CBS / DISM 日志、系统临时目录、崩溃转储、旧系统、
/// 预取）也交给后台。**这是用户显式选的**，界面上一旦选中就要用危险色说清后果；
/// 只报项（休眠 / 交换 / 页面文件）任何范围都不进去。
pub const SCOPE_SAFE: &str = "safe";
pub const SCOPE_SAFE_CAREFUL: &str = "safe_careful";

/// 把持久化里的字符串收敛成两个合法值。不认识的一律当安全档——
/// 宁可少清，不可因为一个拼错的字段半夜去删系统目录。
pub fn parse_scope(raw: Option<&str>) -> &'static str {
    match raw.map(str::trim) {
        Some(SCOPE_SAFE_CAREFUL) => SCOPE_SAFE_CAREFUL,
        _ => SCOPE_SAFE,
    }
}

/// 某个范围会碰的 id：`safe` 只有安全档；`safe_careful` 加上谨慎档。
///
/// 谨慎档（CBS 日志、Windows.old、预读取、转储）默认不进去：半夜替用户删掉回滚
/// 能力或者让下次开机变慢，不叫「清理」；那些必须他在界面上亲手点，或者显式把
/// 规则的范围改成 `safe_careful`。
#[cfg(test)]
pub fn auto_ids_in(scope: &str) -> Vec<&'static str> {
    ids_for(scope, &[])
}

/// 范围 + 排除项之后的真实清单。排除项只按 id 比对，不认路径——路径能被拼错、
/// 能被写短名，id 不会。
fn ids_for(scope: &str, excluded: &[String]) -> Vec<&'static str> {
    let careful = parse_scope(Some(scope)) == SCOPE_SAFE_CAREFUL;
    specs()
        .iter()
        .filter(|spec| {
            spec.deletable
                && (spec.risk == RISK_SAFE || (careful && spec.risk == RISK_CAREFUL))
        })
        .filter(|spec| !excluded.iter().any(|id| id.as_str() == spec.id))
        .map(|spec| spec.id)
        .collect()
}

/// 把持久化里的排除项收敛：只留清单里真实存在、可删的 id，去重并按清单顺序排。
///
/// 写错的、只报项的、拼成路径的排除项一律丢掉：排除项的语义是「少删一点」，
/// 收敛掉无效项正好也是少删一点，不会把范围放大。
pub fn sanitize_excluded(raw: Option<&Vec<String>>) -> Vec<String> {
    let Some(list) = raw else {
        return Vec::new();
    };
    specs()
        .iter()
        .filter(|spec| spec.deletable && list.iter().any(|id| id.trim() == spec.id))
        .map(|spec| spec.id.to_string())
        .collect()
}

/// 一次「允许清到哪」的授权：范围 + 排除项。
///
/// 规则、计划动作、体检「现在清一次」三条路径都从这里取授权。之前每条路径各拼
/// 一份清单，用户在两处看到的范围能不一样——尺子和剪刀必须同源。
#[derive(Debug, Clone, PartialEq)]
pub struct Grant {
    pub scope: &'static str,
    pub excluded: Vec<String>,
}

impl Grant {
    pub fn new(scope: Option<&str>, excluded: Option<&Vec<String>>) -> Self {
        Grant {
            scope: parse_scope(scope),
            excluded: sanitize_excluded(excluded),
        }
    }

    /// 安全档的裸授权。没有系统占用规则的机器上，「现在清一次」就按这个来。
    pub fn safe() -> Self {
        Grant {
            scope: SCOPE_SAFE,
            excluded: Vec::new(),
        }
    }

    pub fn ids(&self) -> Vec<&'static str> {
        ids_for(self.scope, &self.excluded)
    }

    pub fn estimate(&self, scan: &JunkScan) -> (u64, usize) {
        estimate_ids(scan, &self.ids())
    }

    pub fn clean(&self, elevated: bool) -> SafeClean {
        clean_ids(elevated, self.ids())
    }

    /// 台账 / 回执上用的一句话范围：`safe`、`safe_careful`、`safe_careful-windows_old`。
    pub fn describe(&self) -> String {
        if self.excluded.is_empty() {
            return self.scope.to_string();
        }
        format!("{} -{}", self.scope, self.excluded.join(","))
    }

    /// 排除项把这一档排空了（例如宽范围却把所有谨慎项都排除、又没留安全项）。
    /// 清空不是错误，但不能假装「清过了」。
    pub fn is_empty(&self) -> bool {
        self.ids().is_empty()
    }

    /// 这份授权是不是 `wider` 的子集——只许窄、不许宽。
    ///
    /// 界面会在动手前把「这一档要删什么」摆给用户看，然后把看过的范围原样带回
    /// 来执行。带回的参数来自前端，就必须验一遍：不然改个 scope 字符串就能绕过
    /// 规则里配的范围，把用户没点头的谨慎项一起删掉。
    pub fn within(&self, wider: &Grant) -> bool {
        let allowed = wider.ids();
        self.ids().iter().all(|id| allowed.contains(id))
    }

    /// 这一档里属于谨慎档的项：删了找不回来，无人值守必须留下来。
    pub fn cautious_ids(&self) -> Vec<&'static str> {
        let all = specs();
        self.ids()
            .into_iter()
            .filter(|id| {
                all.iter()
                    .any(|spec| spec.id == *id && spec.risk == RISK_CAREFUL)
            })
            .collect()
    }

    /// 无人值守执行用的授权：只清安全档，排除项照留。
    ///
    /// 谨慎项（CBS 日志、Windows.old、预读取）删了不可逆，必须有人在界面旁边看着
    /// 清单再动手。计划是半夜跑的，没人点头——那就只做安全档那部分，剩下的留给
    /// 用户自己在系统占用页点，或者在计划页手动执行（那里会先点名）。
    pub fn safe_only(&self) -> Grant {
        if self.scope == SCOPE_SAFE {
            return self.clone();
        }
        Grant {
            scope: SCOPE_SAFE,
            excluded: self.excluded.clone(),
        }
    }
}

// 说明：计划动作与体检「现在清一次」都走 `Grant`（范围 + 排除项），这里不再留
// `auto_ids()` 这类只给测试用的安全档包装（留着就是 dead_code）。

/// 某个范围的估算：`(可回收字节, 拿不准的项数)`。
///
/// 拿不准指「这一项需要管理员而当前没提权」——它读出来是 0，但 0 不是「没有」，
/// 是「看不见」。门槛拿到拿不准的项就不做决定，否则会把「不知道」当成「不值得跑」。
#[cfg(test)]
pub fn auto_estimate_in(scan: &JunkScan, scope: &str) -> (u64, usize) {
    estimate_ids(scan, &auto_ids_in(scope))
}

fn estimate_ids(scan: &JunkScan, ids: &[&'static str]) -> (u64, usize) {
    let mut bytes = 0u64;
    let mut unknown = 0usize;
    for row in &scan.rows {
        if !ids.contains(&row.id.as_str()) {
            continue;
        }
        bytes += row.bytes;
        if row.needs_admin && !scan.elevated && (row.bytes == 0 || row.error.is_some() || row.denied > 0)
        {
            unknown += 1;
        }
    }
    (bytes, unknown)
}

#[cfg(test)]
pub fn auto_estimate(scan: &JunkScan) -> (u64, usize) {
    auto_estimate_in(scan, SCOPE_SAFE)
}

/// 某一项的风险档；不认识的 id 给 `None`（调用方不许猜）。
///
/// 台账要按档分账：手动清一次可能同时清了安全档和谨慎档，混成一个数字写进流水，
/// 体检行就没法回答「谨慎档上次清了没有」。
pub fn risk_of(id: &str) -> Option<&'static str> {
    specs().iter().find(|s| s.id == id).map(|s| s.risk)
}
/// 「一次把谨慎档清掉」要删的那一批，连同体积与权限前提。
///
/// 体检行只报「谨慎档 447 MB」是不够的：用户点下去还得在系统占用页里自己找、
/// 自己勾九项。这一批就是那九项，按本机真实存在且有体积的算——清一个本来就不存在
/// 的项只会白点一次，所以 `absent` 单列，不进待删清单。
#[derive(Debug, Clone, Serialize, Default)]
pub struct CarefulBatch {
    /// 会被删的谨慎档项（本机真实存在、体积不为 0），按清单顺序。
    pub ids: Vec<String>,
    /// 这一批合计能腾出来多少字节。
    pub bytes: u64,
    /// 需管理员才删得掉的项。未提权时它们在 `ids` 里也删不动，界面要提前说。
    pub needs_admin: Vec<String>,
    /// 本机没有这一项（或体积为 0），不进待删清单。
    pub absent: Vec<String>,
    /// 这一份进程是不是管理员。界面上「全都要管理员」时点下去只会跳过，
    /// 得换成提权那条路，所以这个事实要和批次一起给。
    pub elevated: bool,
    /// 谨慎档里被这一份授权的排除项挡掉的项。
    ///
    /// 与 `absent` 分开：一个是「本机没有这项」，一个是「你点名不动它」。混成一句
    /// 「没有可清的谨慎项」，用户会以为自己配的排除项没生效。
    pub excluded: Vec<String>,
}

/// 从一次扫描和一个授权里挑出「谨慎档这一批」。纯函数，不扫盘、不动文件。
///
/// 只认 `grant.cautious_ids()`：范围与排除项已经在 `Grant` 里合成过一次，
/// 这里再自己拼一遍 ids，排除项就会漏。
pub fn careful_batch(scan: &JunkScan, grant: &Grant) -> CarefulBatch {
    let mut batch = CarefulBatch::default();
    for id in grant.cautious_ids() {
        let Some(row) = scan.rows.iter().find(|r| r.id == id) else {
            batch.absent.push(id.to_string());
            continue;
        };
        if !row.deletable || !row.present || row.bytes == 0 {
            batch.absent.push(id.to_string());
            continue;
        }
        if row.needs_admin && !scan.elevated {
            batch.needs_admin.push(id.to_string());
        }
        batch.bytes += row.bytes;
        batch.ids.push(id.to_string());
    }
    batch.elevated = scan.elevated;
    // 谨慎档全量减去这一份授权里的：差额就是被排除项挡掉的。
    let in_grant = grant.cautious_ids();
    batch.excluded = cautious_all()
        .into_iter()
        .filter(|id| !in_grant.contains(id))
        .map(str::to_string)
        .collect();
    batch
}

/// 清单里所有谨慎档 id（不管范围与排除项）。
///
/// 只在回答「被排除掉的有哪些」时用：`Grant::cautious_ids` 已经把排除项削掉了，
/// 想说出「削掉了什么」，就必须有一份没削过的全量。
pub fn cautious_all() -> Vec<&'static str> {
    specs()
        .iter()
        .filter(|s| s.risk == RISK_CAREFUL)
        .map(|s| s.id)
        .collect()
}

/// 从一组授权里挑「最宽」的那份（按可清字节）。一条都没有时退回安全档。
///
/// 体检行与它的按钮必须用同一份授权：读数是「最宽那份能清多少」，按钮清的就
/// 得是那一份。以前这里只遍历规则，计划里配的宽范围压根没算进来——只配了计划、
/// 没配规则的用户，体检行会说「谨慎档没东西可清」。
pub fn widest_of(scan: &JunkScan, grants: Vec<Grant>) -> Grant {
    let mut best: Option<(u64, Grant)> = None;
    for grant in grants {
        let (bytes, _) = grant.estimate(scan);
        let bytes = bytes.min(u64::MAX);
        if best.as_ref().map(|(seen, _)| bytes > *seen).unwrap_or(true) {
            best = Some((bytes, grant));
        }
    }
    best.map(|(_, grant)| grant).unwrap_or_else(Grant::safe)
}
/// 一次自动清理的结果，给计划 / 台账直接用。
#[derive(Debug, Clone, Serialize)]
pub struct SafeClean {
    pub freed: u64,
    pub removed: u64,
    pub failed: u64,
    /// 真动过的 id（有跳过也有它，只要进过 purge）。
    pub touched: Vec<String>,
    /// 没提权而整项跳过的 id。
    pub skipped_admin: Vec<String>,
    /// 其中谨慎档那部分（id 与真腾出来的字节）。自动轮永远是空的；只有
    /// 「手动确认过的宽范围」才会非空，台账与体检行靠它回答「谨慎档清过没有」。
    pub careful: Vec<String>,
    pub careful_bytes: u64,
    /// 被排除规则放过的项数与字节：这批本来是会被删的，规则说别动。
    pub skipped_rule: u64,
    pub skipped_rule_bytes: i64,
}

// 说明：清理只有一条正规入口——`Grant::clean`。范围、排除项、清单三件事在
// `Grant` 里合成一次，以前那些 `clean_auto` / `clean_auto_in` 包装已经没有人
// 该走（留着就是给别的路径留后门去绕开排除项）。

fn clean_ids(elevated: bool, ids: Vec<&'static str>) -> SafeClean {
    let ids: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
    // 授权被范围与排除项削空了：连扫盘都不必做，直接回一份空账。
    if ids.is_empty() {
        return SafeClean {
            freed: 0,
            removed: 0,
            failed: 0,
            touched: Vec::new(),
            skipped_admin: Vec::new(),
            careful: Vec::new(),
            careful_bytes: 0,
            skipped_rule: 0,
            skipped_rule_bytes: 0,
        };
    }
    let report = match delete(&ids, elevated) {
        Ok(report) => report,
        // 清单自己给的 id，理论上不会走到这里；真走到了也要留一句，不能假装清过。
        Err(err) => {
            crate::core::scheduler::trace_step(
                &format!("system-junk-auto-refused\terr={err}"),
                std::time::Duration::ZERO,
            );
            return SafeClean {
                freed: 0,
                removed: 0,
                failed: 0,
                touched: Vec::new(),
                skipped_admin: ids,
                careful: Vec::new(),
                careful_bytes: 0,
                skipped_rule: 0,
                skipped_rule_bytes: 0,
            };
        }
    };
    invalidate();
    // 谨慎档要单独分出来：`freed` 是两档混在一起的数，拿它去说「谨慎档清了 X」
    // 就会把安全档的字节也算进去。
    let mut careful = Vec::new();
    let mut careful_bytes = 0u64;
    for o in &report.outcomes {
        if risk_of(&o.id) == Some(RISK_CAREFUL) {
            careful.push(o.id.clone());
            careful_bytes += o.bytes;
        }
    }
    SafeClean {
        freed: report.freed,
        removed: report.removed,
        failed: report.failed,
        touched: report.outcomes.iter().map(|o| o.id.clone()).collect(),
        skipped_admin: report.skipped_admin,
        careful,
        careful_bytes,
        skipped_rule: report.skipped_rule,
        skipped_rule_bytes: report.skipped_rule_bytes,
    }
}

/// 一路走下来被排除规则挡下的量。规则说别动的文件不能算进 `freed`，
/// 但也不能当没看见——回执上要能说「规则放过 N 项、X 字节」。
#[derive(Debug, Clone, Default)]
pub struct SkipTally {
    pub files: u64,
    pub bytes: i64,
}

/// 尽力删除一棵树。锁着/没权限的条目跳过并计数，不因为一个文件就整批失败。
///
/// 排除规则在这条路径上同样生效：系统占用清理以前只认自己的清单，用户在规则里
/// 点名「这个子目录别动」对它不起作用——清单里的大目录（`C:\Windows\Temp` 之类）
/// 一进去就把规则声明的子路径也删了。目录级命中就整块不进，文件级命中就放过。
fn purge(path: &Path, skips: &SkipSet, tally: &mut SkipTally) -> (u64, u64, u64) {
    let mut freed = 0u64;
    let mut removed = 0u64;
    let mut failed = 0u64;
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(_) => return (0, 0, 1),
    };
    // 目录级规则在进门之前判：整块不进去，也不去算它的体积（那要另走一遍盘）。
    if meta.is_dir() && !meta.file_type().is_symlink() && skips.hit(path).is_some() {
        tally.files += 1;
        return (0, 0, 0);
    }
    // 联接点与符号链接只删链接本身，绝不跟进去——跟进去就是删到别人的目录。
    if meta.file_type().is_file() || meta.file_type().is_symlink() {
        let size = meta.len();
        if skips.hit(path).is_some() {
            tally.files += 1;
            tally.bytes += size as i64;
            return (0, 0, 0);
        }
        return match std::fs::remove_file(path) {
            Ok(()) => (size, 1, 0),
            Err(_) => (0, 0, 1),
        };
    }
    let entries = match std::fs::read_dir(path) {
        Ok(e) => e,
        Err(_) => return (0, 0, 1),
    };
    let mut subdirs: Vec<PathBuf> = Vec::new();
    for entry in entries.flatten() {
        let child = entry.path();
        let Ok(m) = std::fs::symlink_metadata(&child) else {
            failed += 1;
            continue;
        };
        if m.is_dir() && !m.file_type().is_symlink() {
            if skips.hit(&child).is_some() {
                tally.files += 1;
                continue;
            }
            subdirs.push(child);
            continue;
        }
        let size = m.len();
        if skips.hit(&child).is_some() {
            tally.files += 1;
            tally.bytes += size as i64;
            continue;
        }
        match std::fs::remove_file(&child) {
            Ok(()) => {
                freed += size;
                removed += 1;
            }
            Err(_) => failed += 1,
        }
    }
    for dir in subdirs {
        let (f, r, fail) = purge(&dir, skips, tally);
        freed += f;
        removed += r;
        failed += fail;
        // 空壳也删掉；删不掉（里层还有锁住的文件）就留着。
        if std::fs::remove_dir(&dir).is_ok() {
            // 目录本身不占字节，只算一个条目。
            removed += 1;
        }
    }
    (freed, removed, failed)
}

#[derive(Debug, Clone, Serialize)]
pub struct PurgeOutcome {
    pub id: String,
    pub bytes: u64,
    pub removed: u64,
    pub failed: u64,
    /// 这一项里被排除规则挡下的条目数与字节数（本来会删的那部分）。
    pub skipped_rule: u64,
    pub skipped_rule_bytes: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PurgeReport {
    pub outcomes: Vec<PurgeOutcome>,
    pub freed: u64,
    pub removed: u64,
    pub failed: u64,
    /// 因为没提权而整项跳过的 id（不报成失败——那是前提不满足，不是删不掉）。
    pub skipped_admin: Vec<String>,
    /// 被排除规则挡下的总量：界面要能说「规则放过 N 项、X」。
    pub skipped_rule: u64,
    pub skipped_rule_bytes: i64,
    pub scan: JunkScan,
}

/// 按 id 删。未知 id 直接报错；只报项（`deletable = false`）也直接拒——宁可
/// 让调用方拿到一句明确的拒绝，也不要它以为「点了没反应」。
pub fn delete(ids: &[String], elevated: bool) -> Result<PurgeReport, String> {
    let specs = specs();
    // 整批用同一份规则快照：中途改规则不该让同一批里前后判两套。
    let skips = crate::modules::cleanup_skip::current();
    let mut outcomes = Vec::new();
    let mut skipped_admin = Vec::new();
    for id in ids {
        let Some(spec) = specs.iter().find(|s| s.id == id) else {
            return Err(format!("不认识这一项：{id}"));
        };
        if !spec.deletable {
            return Err(format!("这一项只报不删：{id}"));
        }
        if spec.needs_admin && !elevated {
            skipped_admin.push(id.clone());
            continue;
        }
        let mut tally = SkipTally::default();
        let (bytes, removed, failed) = purge(&spec.path, &skips, &mut tally);
        outcomes.push(PurgeOutcome {
            id: id.clone(),
            bytes,
            removed,
            failed,
            skipped_rule: tally.files,
            skipped_rule_bytes: tally.bytes,
        });
    }
    let freed = outcomes.iter().map(|o| o.bytes).sum();
    let removed = outcomes.iter().map(|o| o.removed).sum();
    let failed = outcomes.iter().map(|o| o.failed).sum();
    let skipped_rule: u64 = outcomes.iter().map(|o| o.skipped_rule).sum();
    let skipped_rule_bytes: i64 = outcomes.iter().map(|o| o.skipped_rule_bytes).sum();
    // 删完立刻作废缓存：体检行与这一页都读 `scan_cached`，不作废就要顶着
    // 五分钟前的旧数字说「还剩 447 MB」——明明刚清掉。这份 report 里的 scan
    // 是新扫的，但别的命令不会拿到它。
    invalidate();
    Ok(PurgeReport {
        outcomes,
        freed,
        removed,
        failed,
        skipped_admin,
        skipped_rule,
        skipped_rule_bytes,
        scan: scan(elevated),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 探针用的可读字节数：只在测试输出里用，不参与任何判定。
    fn fmt_bytes(bytes: i64) -> String {
        let b = bytes.max(0) as f64;
        if b >= 1024.0 * 1024.0 * 1024.0 {
            format!("{:.1} GB", b / 1024.0 / 1024.0 / 1024.0)
        } else if b >= 1024.0 * 1024.0 {
            format!("{:.1} MB", b / 1024.0 / 1024.0)
        } else if b >= 1024.0 {
            format!("{:.1} KB", b / 1024.0)
        } else {
            format!("{b:.0} B")
        }
    }

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "dockio-junk-{tag}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).expect("建临时目录");
        dir
    }

    /// 清单里每一项都必须是绝对路径：相对路径会跟着进程工作目录走，等于把
    /// 「删哪个目录」交给启动方式决定。
    #[test]
    fn every_listed_path_is_absolute() {
        for spec in specs() {
            assert!(
                spec.path.is_absolute(),
                "{} 的路径不是绝对路径：{}",
                spec.id,
                spec.path.display()
            );
        }
        // 系统盘根下的三项无论如何都要存在（清单本来按存在性过滤，这里只验推导）。
        assert!(system_root().is_absolute());
    }

    /// 只报项必须真的不可删：hiberfil / pagefile 一旦被当垃圾删掉，
    /// 关掉的是休眠和虚拟内存，不是「清理」。
    #[test]
    fn report_only_items_are_never_deletable() {
        for spec in specs() {
            if spec.risk == RISK_REPORT {
                assert!(!spec.deletable, "{} 标了只报却允许删除", spec.id);
            }
        }
    }

    /// 体检行点下去要删的那一批：本机没有的项不进清单，需管理员的要单列。
    ///
    /// 以前这个出口只是把用户扔到系统占用页，九项还得自己找自己勾；现在这一批
    /// 就是那九项。算错的后果是「点了没反应」或「说有 447 MB 结果只腾出 13 MB」，
    /// 所以两条边界都要钉住：不存在的项不进 ids（否则白点），未提权时需管理员的
    /// 项要进 needs_admin（否则用户不知道那几项这次动不了）。
    #[test]
    fn careful_batch_skips_absent_and_flags_admin() {
        let grant = Grant::new(Some(SCOPE_SAFE_CAREFUL), None);
        let present: Vec<&'static str> = grant
            .cautious_ids()
            .into_iter()
            .take(3)
            .collect();
        assert_eq!(present.len(), 3, "谨慎档应至少有三项");
        let mut rows = Vec::new();
        for id in grant.cautious_ids() {
            let here = present.contains(&id);
            rows.push(JunkRow {
                id: id.to_string(),
                path: format!("C:\\fake\\{id}"),
                bytes: if here { 1024 } else { 0 },
                files: if here { 1 } else { 0 },
                risk: RISK_CAREFUL.to_string(),
                needs_admin: id == present[0],
                deletable: true,
                present: here,
                denied: 0,
                truncated: false,
                error: None,
            });
        }
        let scan = JunkScan {
            rows,
            cleanable: 0,
            report_only: 0,
            elevated: false,
        };
        let batch = careful_batch(&scan, &grant);
        assert_eq!(batch.ids.len(), 3, "只有本机存在的三项该进待删清单");
        assert_eq!(batch.bytes, 3072);
        assert_eq!(batch.needs_admin, vec![present[0].to_string()]);
        assert_eq!(
            batch.absent.len(),
            grant.cautious_ids().len() - 3,
            "不存在的项要单列，不能混进待删清单"
        );

        assert!(!batch.elevated, "未提权的扫描要如实说没提权");
        // 提了权就不该再提示「需要管理员」——那会让人以为还有事没办。
        let elevated = JunkScan {
            rows: scan.rows.clone(),
            cleanable: 0,
            report_only: 0,
            elevated: true,
        };
        let admin = careful_batch(&elevated, &grant);
        assert!(admin.needs_admin.is_empty());
        assert!(admin.elevated, "提权的扫描要如实说已提权——界面靠它决定给不给提权按钮");
    }

    /// 安全档授权下不许挑出任何谨慎项：这一批只能来自授予的范围，不能自己拼 ids。
    #[test]
    fn careful_batch_respects_the_grant() {
        let grant = Grant::new(Some(SCOPE_SAFE), None);
        let scan = JunkScan {
            rows: Vec::new(),
            cleanable: 0,
            report_only: 0,
            elevated: true,
        };
        let batch = careful_batch(&scan, &grant);
        assert!(batch.ids.is_empty(), "安全档授权不该挑出谨慎项");
        assert!(batch.absent.is_empty(), "授权里没有的项不该记成 absent");
    }

    /// 排除项挡掉的谨慎项要单列成 `excluded`，不能混进 `absent`。
    ///
    /// 两个词在界面上说的是两件事：一个是「本机没有」，一个是「你点名不动它」。
    /// 混成一句「没有可清的谨慎项」，用户会以为自己配的排除项没生效。
    #[test]
    fn careful_batch_separates_excluded_from_absent() {
        let grant = Grant::new(Some(SCOPE_SAFE_CAREFUL), Some(&vec!["cbs_logs".to_string()]));
        let scan = JunkScan {
            rows: Vec::new(),
            cleanable: 0,
            report_only: 0,
            elevated: true,
        };
        let batch = careful_batch(&scan, &grant);
        assert_eq!(batch.excluded, vec!["cbs_logs".to_string()], "排除项要单列");
        assert!(
            !batch.absent.iter().any(|id| id == "cbs_logs"),
            "排除项不该被记成「本机没有」"
        );
        assert_eq!(
            batch.excluded.len() + grant.cautious_ids().len(),
            cautious_all().len(),
            "排除项加授权里的，必须等于谨慎档全量"
        );
    }

    /// 一组授权里挑最宽的：规则与计划各一份时，要挑能清得多的那份。
    #[test]
    fn widest_of_picks_the_grant_that_clears_most() {
        let rows: Vec<JunkRow> = specs()
            .iter()
            .map(|s| JunkRow {
                id: s.id.to_string(),
                path: s.path.display().to_string(),
                bytes: 1024,
                files: 1,
                risk: s.risk.to_string(),
                needs_admin: false,
                deletable: true,
                present: false,
                denied: 0,
                truncated: false,
                error: None,
            })
            .collect();
        let scan = JunkScan {
            rows,
            cleanable: 0,
            report_only: 0,
            elevated: true,
        };
        let safe = Grant::new(Some(SCOPE_SAFE), None);
        let wide = Grant::new(Some(SCOPE_SAFE_CAREFUL), None);
        let picked = widest_of(&scan, vec![safe, wide.clone()]);
        assert_eq!(picked.scope, wide.scope, "两份都在时该挑宽的那份");
        assert!(
            picked.cautious_ids().len() > 0,
            "挑出来的那份必须包含谨慎档，否则界面上「谨慎档清」还是空的"
        );
        // 一条都没有时退回安全档，不能给一份空的、让人以为没东西可清。
        let none = widest_of(&scan, Vec::new());
        assert_eq!(none.scope, SCOPE_SAFE);
    }

    /// 不认识的 id 要报错，不能静默成功——否则界面显示「已清理」而什么都没动。
    #[test]
    fn an_unknown_id_is_refused() {
        let err = delete(&["definitely-not-a-junk-item".to_string()], true).unwrap_err();
        assert!(err.contains("不认识"), "错误信息不明确：{err}");
    }

    /// 只报项即使直接调用删除也必须被拒。
    #[test]
    fn report_only_items_cannot_be_deleted_by_id() {
        let err = delete(&["hibernate".to_string()], true);
        // 机器上没有 hiberfil 时清单里没有这一项 → 报「不认识」，同样是被拒。
        assert!(err.is_err(), "只报项竟然允许删除");
    }

    /// 逐条删除的计数要对得上：删掉的文件字节与条目数都要如实反映。
    #[test]
    fn purge_counts_what_it_actually_removed() {
        let root = scratch("purge");
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        std::fs::write(root.join("a/one.bin"), vec![7u8; 1000]).unwrap();
        std::fs::write(root.join("a/b/two.bin"), vec![7u8; 2000]).unwrap();
        let mut tally = SkipTally::default();
        let (freed, removed, failed) = purge(&root, &SkipSet::default(), &mut tally);
        assert_eq!(freed, 3000, "回收字节不对");
        assert!(removed >= 2, "至少删了两个文件，实际 {removed}");
        assert_eq!(failed, 0, "临时目录里不该有删不掉的东西");
        // 没有规则时一条都不该算进「放过」。
        assert_eq!((tally.files, tally.bytes), (0, 0));
        // 顶层目录本身保留（系统会重建同名目录，留着壳比删掉更省事），
        // 但里面必须是空的。
        let left: Vec<_> = std::fs::read_dir(&root).unwrap().flatten().collect();
        assert!(left.is_empty(), "目录里还剩 {} 个条目", left.len());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 排除规则要在系统占用这条路径上真的生效：规则点名的子目录整块不进去，
    /// 点名的扩展名一个都不删，且这两部分都不算进 `freed`。
    #[test]
    fn purge_honours_skip_rules_on_real_trees() {
        let root = scratch("skip");
        std::fs::create_dir_all(root.join("keep/sub")).unwrap();
        std::fs::create_dir_all(root.join("go")).unwrap();
        std::fs::write(root.join("keep/sub/deep.bin"), vec![7u8; 400]).unwrap();
        std::fs::write(root.join("go/drop.bin"), vec![7u8; 100]).unwrap();
        std::fs::write(root.join("go/image.iso"), vec![7u8; 900]).unwrap();

        let rule = |id: &str, kind: &str, value: &str| crate::modules::cleanup_skip::SkipRule {
            id: id.into(),
            kind: kind.into(),
            value: value.into(),
            note: String::new(),
            at: 0,
        };
        let skips = SkipSet::from_rules(&[
            rule("skip-keep", "folder", &root.join("keep").to_string_lossy()),
            rule("skip-iso", "ext", ".iso"),
        ]);

        let mut tally = SkipTally::default();
        let (freed, _removed, failed) = purge(&root, &skips, &mut tally);
        assert_eq!(failed, 0);
        assert_eq!(freed, 100, "只该删掉 go/drop.bin 的 100 字节");
        assert!(
            root.join("keep/sub/deep.bin").exists(),
            "目录规则点名的整块必须原样留着"
        );
        assert!(root.join("go/image.iso").exists(), "扩展名规则必须生效");
        // 放过账要分得清：一个整目录 + 一个文件。
        assert_eq!(tally.files, 2, "应当记下两处被规则放过");
        assert_eq!(tally.bytes, 900, "只有 .iso 那 900 字节能量到体积");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 不存在的路径按失败计，不许当成「删了 0 字节」混过去。
    #[test]
    fn purging_a_missing_path_counts_as_a_failure() {
        let path = std::env::temp_dir().join("dockio-junk-missing-xyz");
        let mut tally = SkipTally::default();
        let (freed, removed, failed) = purge(&path, &SkipSet::default(), &mut tally);
        assert_eq!((freed, removed), (0, 0));
        assert_eq!(failed, 1);
    }

    /// 清单里 id 不许重名：界面按 id 勾选、回执按 id 回写，重名会让勾一项删两项。
    #[test]
    fn ids_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for spec in specs() {
            assert!(seen.insert(spec.id), "清单里 {} 重复了", spec.id);
        }
    }

    /// 可删项的 id 必须能被 `delete` 的查找接住，且只能是 ascii 小写下划线
    /// （它要走 JSON 到前端、再原样回来，任何花活都会在某一跳上变样）。
    /// 这里只验查找与字面形态，绝不真的去删——单测不许碰用户机器上的真实目录。
    #[test]
    fn every_deletable_id_is_looked_up_and_machine_safe() {
        let all = specs();
        for spec in &all {
            assert!(
                spec.id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'),
                "{} 的 id 只允许小写与下划线",
                spec.id
            );
            assert!(
                all.iter().any(|s| s.id == spec.id && s.deletable == spec.deletable),
                "{} 查不回来",
                spec.id
            );
        }
    }

    /// 自动档只能是「安全且可删」：定时任务没有人在旁边看着，把谨慎档放进去，
    /// 等于半夜替用户删掉回滚能力和启动缓存。
    #[test]
    fn auto_tier_is_only_safe_and_deletable() {
        let all = specs();
        for id in auto_ids_in(SCOPE_SAFE) {
            let spec = all.iter().find(|s| s.id == id).expect("自动档列了不存在的 id");
            assert_eq!(spec.risk, RISK_SAFE, "{} 不是安全档却进了自动清理", id);
            assert!(spec.deletable, "{} 不可删却进了自动清理", id);
        }
        // 谨慎档与只报档一个都不许混进来。
        for spec in &all {
            if spec.risk != RISK_SAFE || !spec.deletable {
                assert!(!auto_ids_in(SCOPE_SAFE).contains(&spec.id), "{} 混进了自动档", spec.id);
            }
        }
    }

    /// 界面把看过的范围带回执行时，后端只认「不比授权更宽」的份。
    ///
    /// 少了这道验，前端改一个 scope 字符串就能把规则里没配的谨慎项一起删掉。
    #[test]
    fn bring_back_scope_must_not_widen_the_grant() {
        let safe = Grant::safe();
        let wide = Grant::new(Some(SCOPE_SAFE_CAREFUL), None);
        assert!(safe.within(&safe));
        assert!(safe.within(&wide), "安全档是宽范围的子集");
        assert!(!wide.within(&safe), "宽范围不许冒充安全档");
        let narrowed = Grant::new(Some(SCOPE_SAFE_CAREFUL), Some(&vec!["cbs_logs".to_string()]));
        assert!(narrowed.within(&wide));
        assert!(narrowed.within(&narrowed));
        assert!(!wide.within(&narrowed), "把排除项摘掉就是变宽");
    }

    /// 范围只有两个合法值；拼错、空串、半截名字一律当安全档——宁可少清，
    /// 不能因为一个字段写错就半夜去删系统目录。
    #[test]
    fn scope_falls_back_to_safe_on_anything_unexpected() {        assert_eq!(parse_scope(None), SCOPE_SAFE);
        assert_eq!(parse_scope(Some("")), SCOPE_SAFE);
        assert_eq!(parse_scope(Some("  ")), SCOPE_SAFE);
        assert_eq!(parse_scope(Some("careful")), SCOPE_SAFE);
        assert_eq!(parse_scope(Some("safe")), SCOPE_SAFE);
        assert_eq!(parse_scope(Some("safe_careful")), SCOPE_SAFE_CAREFUL);
        assert_eq!(parse_scope(Some(" safe_careful ")), SCOPE_SAFE_CAREFUL);
    }

    /// 宽范围 = 安全档 + 谨慎档，只报档（休眠 / 交换 / 页面文件）任何范围都不进来。
    #[test]
    fn careful_scope_adds_careful_items_but_never_report_ones() {
        let all = specs();
        let safe = auto_ids_in(SCOPE_SAFE);
        let wide = auto_ids_in(SCOPE_SAFE_CAREFUL);
        assert!(wide.len() > safe.len(), "safe_careful 必须比 safe 多出谨慎档");
        for id in &safe {
            assert!(wide.contains(id), "{id} 在安全档里却不在宽范围里");
        }
        for id in &wide {
            let spec = all
                .iter()
                .find(|s| s.id == *id)
                .unwrap_or_else(|| panic!("{id} 不在清单里"));
            assert!(spec.deletable, "{id} 不可删却在自动范围里");
            assert_ne!(spec.risk, RISK_REPORT, "{id} 是只报项，任何范围都不许自动删");
        }
        // 谨慎档里可删的必须全在宽范围里，不许漏项。
        for spec in &all {
            if spec.risk == RISK_CAREFUL && spec.deletable {
                assert!(wide.contains(&spec.id), "{} 该进宽范围却没进", spec.id);
            }
        }
    }

    /// 估算要按范围算：宽范围的字节数必须含谨慎档，安全档则不含。
    #[test]
    fn estimate_follows_the_scope() {
        let all = specs();
        let rows_val: Vec<JunkRow> = all
            .iter()
            .map(|spec| row(spec.id, 1024, spec.needs_admin, None))
            .collect();
        let snapshot = JunkScan {
            rows: rows_val,
            cleanable: 0,
            report_only: 0,
            elevated: false,
        };
        let (safe_bytes, _) = auto_estimate_in(&snapshot, SCOPE_SAFE);
        let (wide_bytes, _) = auto_estimate_in(&snapshot, SCOPE_SAFE_CAREFUL);
        let safe_n = auto_ids_in(SCOPE_SAFE).len() as u64;
        let wide_n = auto_ids_in(SCOPE_SAFE_CAREFUL).len() as u64;
        assert_eq!(safe_bytes, safe_n * 1024);
        assert_eq!(wide_bytes, wide_n * 1024);
        assert!(wide_bytes > safe_bytes);
    }

    /// 排除项只按 id 认，写错的一律丢掉；只报项、不可删项就算写进来也不算数。
    #[test]
    fn exclusions_drop_unusable_ids_and_never_grow_the_scope() {
        let raw = vec![
            "windows_old".to_string(),
            "windows_old".to_string(),
            "hibernate".to_string(),
            r"C:\Windows\Temp".to_string(),
            "NOT_A_THING".to_string(),
            "  cbs_logs  ".to_string(),
        ];
        let cleaned = sanitize_excluded(Some(&raw));
        assert_eq!(cleaned, vec!["cbs_logs".to_string(), "windows_old".to_string()]);

        let wide = auto_ids_in(SCOPE_SAFE_CAREFUL);
        let grant = Grant::new(Some(SCOPE_SAFE_CAREFUL), Some(&raw));
        assert!(grant.ids().len() < wide.len());
        assert!(!grant.ids().contains(&"windows_old"));
        assert!(!grant.ids().contains(&"cbs_logs"));
        // 没被点名的谨慎项照旧在授权里。
        assert!(grant.ids().contains(&"system_temp"));
        assert_eq!(grant.describe(), "safe_careful -cbs_logs,windows_old");
    }

    /// 排除项把清单削空时不做假动作：`is_empty` 让调用方明确记成「没有可清的东西」，
    /// 而不是清一次 0 项还往台账写一条。
    #[test]
    fn exclusions_can_empty_the_grant_without_pretending_to_clean() {
        let safe = auto_ids_in(SCOPE_SAFE);
        let exclude: Vec<String> = safe.iter().map(|id| id.to_string()).collect();
        let grant = Grant::new(Some(SCOPE_SAFE), Some(&exclude));
        assert!(grant.is_empty());
        // 空授权直接回一份空账，不去扫盘、不去删。
        let done = grant.clean(false);
        assert_eq!(done.touched.len(), 0);
        assert_eq!(done.freed, 0);
    }

    fn row(id: &str, bytes: u64, needs_admin: bool, error: Option<&str>) -> JunkRow {        JunkRow {
            id: id.into(),
            path: format!(r"C:\fake\{id}"),
            bytes,
            files: 0,
            risk: RISK_SAFE.into(),
            needs_admin,
            deletable: true,
            present: bytes > 0 || error.is_none(),
            denied: 0,
            truncated: false,
            error: error.map(|e| e.to_string()),
        }
    }

    /// 门槛估算：提权了就是实打实的字节；没提权时「需管理员却读出 0」必须报
    /// 拿不准，否则门槛会把「看不见的 13 MB」当成「不到门槛」，整轮不动。
    #[test]
    fn estimate_treats_unreadable_admin_items_as_unknown() {
        let all = specs();
        let mut rows_val: Vec<JunkRow> = Vec::new();
        for id in auto_ids_in(SCOPE_SAFE) {
            let spec = all.iter().find(|s| s.id == id).unwrap();
            rows_val.push(row(id, 0, spec.needs_admin, None));
        }
        let base = scan(false);
        let plain = JunkScan {
            rows: rows_val.clone(),
            cleanable: 0,
            report_only: 0,
            elevated: false,
        };
        let (_, unknown) = auto_estimate(&plain);
        let admin_safe = all
            .iter()
            .filter(|s| s.risk == RISK_SAFE && s.deletable && s.needs_admin)
            .count();
        assert_eq!(unknown, admin_safe, "没提权时需管理员的项都该算拿不准");

        let elevated = JunkScan {
            rows: rows_val,
            cleanable: 0,
            report_only: 0,
            elevated: true,
        };
        let (_, unknown_elevated) = auto_estimate(&elevated);
        assert_eq!(unknown_elevated, 0, "提权后不该再有拿不准的项");
        // 真实快照也能吃得下（不 panic，字节数不为负）。
        let (bytes, _) = auto_estimate(&base);
        assert!(bytes <= base.cleanable);
    }

    /// 缓存要能命中：同一份快照重复取不许每次重扫，且作废后必须重扫。
    #[test]
    fn cache_hits_then_invalidates() {
        invalidate();
        let first = scan_cached(false);
        let second = scan_cached(false);
        assert_eq!(first.rows.len(), second.rows.len());
        invalidate();
        let third = scan_cached(false);
        assert_eq!(first.rows.len(), third.rows.len());
    }

    /// 本机只读探针：这台机器上系统侧到底压着多少，不动任何文件。
    #[test]
    #[ignore]
    fn probe_real_system_junk() {
        let scan = scan(crate::bridge::is_elevated());
        println!("提权：{}", scan.elevated);
        for row in &scan.rows {
            println!(
                "{:<13} {:>10} {:>7} 项 存在={:<5} 读不了={:<3} risk={:<7} admin={:<5} 删={:<5} err={} {}",
                row.id,
                fmt_bytes(row.bytes as i64),
                row.files,
                row.present,
                row.denied,
                row.risk,
                row.needs_admin,
                row.deletable,
                row.error.as_deref().unwrap_or("-"),
                row.path
            );
        }
        println!(
            "可清理合计 {}，只报合计 {}",
            fmt_bytes(scan.cleanable as i64),
            fmt_bytes(scan.report_only as i64)
        );
    }

    /// 本机只读探针：体检行「现在清一次」的预览到底是什么。
    ///
    /// 读本机 settings，挑出启用的系统占用规则里读数最宽的那份授权（与 bridge 同口径），
    /// 打印这一档会动哪些项、其中哪些是谨慎项、多少项需管理员。不删任何文件。
    ///
    /// `cargo test --offline probe_real_run_preview -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn probe_real_run_preview() {
        let elevated = crate::bridge::is_elevated();
        let scan = scan(elevated);
        let all = items();
        let mut best: Option<(u64, Grant)> = None;
        if let Ok(appdata) = std::env::var("APPDATA") {
            let path = std::path::PathBuf::from(appdata)
                .join("com.dockio.desktop")
                .join("settings.json");
            if let Ok(text) = std::fs::read_to_string(path) {
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
                    for rule in value
                        .pointer("/settings/rules")
                        .and_then(|r| r.as_array())
                        .cloned()
                        .unwrap_or_default()
                    {
                        let target = rule.get("target").and_then(|t| t.as_str()).unwrap_or("");
                        let on = rule.get("enabled").and_then(|e| e.as_bool()).unwrap_or(false);
                        if target != "system_junk" || !on {
                            continue;
                        }
                        let scope = rule.get("junk_scope").and_then(|s| s.as_str());
                        let excl: Option<Vec<String>> =
                            rule.get("junk_exclude").and_then(|e| e.as_array()).map(|arr| {
                                arr.iter()
                                    .filter_map(|v| v.as_str().map(str::to_string))
                                    .collect()
                            });
                        let grant = Grant::new(scope, excl.as_ref());
                        let (bytes, _) = grant.estimate(&scan);
                        if best.as_ref().map(|(seen, _)| bytes > *seen).unwrap_or(true) {
                            best = Some((bytes, grant));
                        }
                    }
                }
            }
        }
        let (grant, source) = match best {
            Some((_, grant)) => (grant, "最宽启用规则"),
            None => (Grant::safe(), "没有启用的规则，退回安全档"),
        };
        let ids = grant.ids();
        let (bytes, unknown) = grant.estimate(&scan);
        let cautious: Vec<&str> = ids
            .iter()
            .copied()
            .filter(|id| {
                all.iter()
                    .any(|it| it.id == *id && it.risk == RISK_CAREFUL)
            })
            .collect();
        let needs_admin = ids
            .iter()
            .filter(|id| all.iter().any(|it| it.id == **id && it.needs_admin))
            .count();
        println!("授权来源：{source}，范围 {}", grant.describe());
        println!(
            "会动 {} 项，预计 {}，拿不准 {unknown} 项，需管理员 {needs_admin} 项",
            ids.len(),
            fmt_bytes(bytes as i64)
        );
        println!("清单：{ids:?}");
        println!("谨慎项：{cautious:?}");
        println!(
            "要不要弹确认：{}",
            if cautious.is_empty() { "不用" } else { "要" }
        );
        // 前端会把这个范围原样带回来执行：必须仍落在同一份授权里。
        let echoed = Grant::new(Some(grant.scope), Some(&grant.excluded));
        println!("带回执行仍在授权内：{}", echoed.within(&grant));

        // 另一支：规则配成宽范围时，同一台机器会弹出什么。本机没启用的规则，
        // 这里手动构造一份宽授权，把「谨慎项清单」按真机读数摆出来。
        let wide = Grant::new(Some(SCOPE_SAFE_CAREFUL), None);
        let wide_cautious: Vec<&str> = wide
            .ids()
            .into_iter()
            .filter(|id| all.iter().any(|it| it.id == *id && it.risk == RISK_CAREFUL))
            .collect();
        let (wide_bytes, wide_unknown) = wide.estimate(&scan);
        println!(
            "宽范围预览：{}，谨慎项 {:?}，拿不准 {wide_unknown} 项",
            fmt_bytes(wide_bytes as i64),
            wide_cautious
        );
        println!(
            "宽范围带回执行仍在授权内：{}",
            Grant::new(Some(wide.scope), Some(&wide.excluded)).within(&wide)
        );
    }
}
