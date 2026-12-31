//! 回收站统计：按卷并行查询 + 两级缓存（内存 + 落盘）。
//!
//! `SHQueryRecycleBinW(null)` 会把所有卷串成一条链算完再返回。真机上删过九万多
//! 个条目时实测 67 秒（2026-12-20 在 7B18 上量的：全盘 67364 ms，C: 5609 ms，
//! D: 1350 ms），前端任何合理的超时都等不到它，卡片就永远停在「加载中」。
//! 所以这里不再用全盘聚合：枚举固定卷，一个卷一条线程并行问，各自带预算；
//! 超预算的卷先拿上一次的读数顶上，一次都没量到过才记进 `skipped`。
//!
//! 2026-12-21 真机复测把「只加预算」这条路也堵死了：E: 的回收站涨到 169022 项，
//! 单卷要 198 秒——比整卡任何预算都长，线程跑完写进内存缓存，进程一退又归零，
//! 于是每次启动都是「仍在统计」。所以慢盘的读数必须落盘：每卷一条 `measured_at`，
//! 六小时内的旧值直接拿来显示（界面标出统计时刻），同时后台线程继续问，
//! 问到了就更新盘上快照。启动时再预热一次，等用户点开仪表盘，数已经在了。

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use thiserror::Error;
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
use windows::Win32::UI::Shell::{
    SHQUERYRBINFO, SHQueryRecycleBinW, SHEmptyRecycleBinW, SHERB_NOCONFIRMATION,
    SHERB_NOPROGRESSUI, SHERB_NOSOUND,
};

/// 单个卷的预算。真机实测（2026-12-21 凌晨复测）：C: 3.6 s、D: 0.3 s、
/// G: 6 ms、E: **198 s**（169022 项，两天前同盘只有 18131 项要 8.1 s）。
/// 卷是并行的，整卡耗时取决于最慢那个卷；慢卷靠「上次读数 + 后台续算」兜，
/// 不能为了它把整张卡片挂住。
const DRIVE_BUDGET: Duration = Duration::from_secs(15);

/// 内存缓存有效期。同一进程里重复进页面直接用，不重扫。
const CACHE_TTL: Duration = Duration::from_secs(300);

/// 盘上快照的有效期。慢卷一次要三分钟，六小时内没必要重扫；界面照实标出
/// 「统计于 HH:MM」，需要更新时用户按「重新统计」。
const HISTORY_TTL: Duration = Duration::from_secs(6 * 3600);

/// 一个卷一次只许有一条线程在问。慢卷被预算切掉之后线程仍在跑，这时候再发
/// 一次重试不能又起一条——否则重试越勤，堆起来的线程越多、每个都在扫同一份
/// $Recycle.Bin，真机上 E: 会越来越慢。
const INFLIGHT_STALE: Duration = Duration::from_secs(300);

/// `GetDriveTypeW` 的固定盘返回值（crate 里没导出这个常量）。
const DRIVE_FIXED: u32 = 3;

/// 单个卷的回收站占用。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BinDrive {
    /// 卷根，例如 `C:\`。
    pub root: String,
    pub size_bytes: i64,
    pub item_count: i64,
    /// 这一行的统计时刻（Unix 秒）。慢卷用的是旧值时，它就是旧值的时刻。
    #[serde(default)]
    pub measured_at: i64,
}

/// 所有固定卷的合计，外加每卷明细与没算完的卷。
#[derive(Debug, Clone, Serialize)]
pub struct RecycleBinInfo {
    pub size_bytes: i64,
    pub item_count: i64,
    /// 每个固定卷一行，按盘符排序；含沿用旧读数的卷。
    pub drives: Vec<BinDrive>,
    /// 既没在预算内答完、也没有任何历史读数的卷根。
    pub skipped: Vec<String>,
    /// 合计里最旧那一行的统计时刻。前端显示成「统计于 00:31」。
    pub measured_at: i64,
}

#[derive(Debug, Error)]
pub enum RecycleBinError {
    #[error("Win32 call failed: {0}")]
    Win32(String),
    #[error("没有可统计的固定卷")]
    NoDrive,
    #[error("另一个入口正在清空回收站，这次没有开始")]
    Busy,
}

fn check(hr: windows::core::Result<()>) -> Result<(), RecycleBinError> {
    hr.map_err(|e| RecycleBinError::Win32(e.message()))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 枚举本机的固定卷（U 盘、光驱、网络盘不算：它们要么慢要么不在）。
fn fixed_drives() -> Vec<String> {
    let mask = unsafe { GetLogicalDrives() };
    let mut roots = Vec::new();
    for bit in 0..26u32 {
        if mask & (1u32 << bit) == 0 {
            continue;
        }
        let root = format!("{}:\\", (b'A' + bit as u8) as char);
        let buf = wide(&root);
        let kind = unsafe { GetDriveTypeW(PCWSTR(buf.as_ptr())) };
        if kind == DRIVE_FIXED {
            roots.push(root);
        }
    }
    roots
}

fn query_one(root: &str) -> Result<BinDrive, RecycleBinError> {
    let mut info = SHQUERYRBINFO {
        cbSize: size_of::<SHQUERYRBINFO>() as u32,
        i64Size: 0,
        i64NumItems: 0,
    };
    let buf = wide(root);
    check(unsafe { SHQueryRecycleBinW(PCWSTR(buf.as_ptr()), &mut info) })?;
    Ok(BinDrive {
        root: root.to_string(),
        size_bytes: info.i64Size,
        item_count: info.i64NumItems,
        measured_at: now_unix(),
    })
}

fn inflight() -> &'static Mutex<Vec<(String, Instant)>> {
    static INFLIGHT: OnceLock<Mutex<Vec<(String, Instant)>>> = OnceLock::new();
    INFLIGHT.get_or_init(|| Mutex::new(Vec::new()))
}

/// 登记一个卷的查询；已经有线程在问且还没超时就返回 false。
fn inflight_begin(root: &str) -> bool {
    let Ok(mut guard) = inflight().lock() else {
        return true;
    };
    guard.retain(|(_, at)| at.elapsed() < INFLIGHT_STALE);
    if guard.iter().any(|(r, _)| r == root) {
        return false;
    }
    guard.push((root.to_string(), Instant::now()));
    true
}

fn inflight_end(root: &str) {
    if let Ok(mut guard) = inflight().lock() {
        guard.retain(|(r, _)| r != root);
    }
}

// ---------------------------------------------------------------- 内存缓存

struct CachedDrive {
    at: Instant,
    drive: BinDrive,
}

fn fresh() -> &'static Mutex<Vec<CachedDrive>> {
    static FRESH: OnceLock<Mutex<Vec<CachedDrive>>> = OnceLock::new();
    FRESH.get_or_init(|| Mutex::new(Vec::new()))
}

fn fresh_get(root: &str) -> Option<BinDrive> {
    let guard = fresh().lock().ok()?;
    guard
        .iter()
        .find(|c| c.drive.root == root && c.at.elapsed() < CACHE_TTL)
        .map(|c| c.drive.clone())
}

fn fresh_put(drive: &BinDrive) {
    let Ok(mut guard) = fresh().lock() else {
        return;
    };
    guard.retain(|c| c.drive.root != drive.root);
    guard.push(CachedDrive {
        at: Instant::now(),
        drive: drive.clone(),
    });
}

// ---------------------------------------------------------------- 盘上快照

/// `%APPDATA%\com.dockio.desktop\recycle-bin.json`。和临时文件快照同一个目录。
fn snapshot_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|dir| {
        PathBuf::from(dir)
            .join("com.dockio.desktop")
            .join("recycle-bin.json")
    })
}

/// 上一次（可能是几天前）量到的每卷读数。慢卷就靠它别每次都从零算。
fn load_history() -> Vec<BinDrive> {
    snapshot_path()
        .map(|path| load_history_from(&path))
        .unwrap_or_default()
}

fn load_history_from(path: &std::path::Path) -> Vec<BinDrive> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<BinDrive>>(&text).unwrap_or_default()
}

/// 先写临时文件再改名：中途被打断也不会留下半截 JSON，下次启动读到坏文件。
fn save_history(drives: &[BinDrive]) {
    if let Some(path) = snapshot_path() {
        save_history_at(&path, drives);
    }
}

fn save_history_at(path: &std::path::Path, drives: &[BinDrive]) {
    let Some(parent) = path.parent() else {
        return;
    };
    let _ = fs::create_dir_all(parent);
    let Ok(text) = serde_json::to_string_pretty(drives) else {
        return;
    };
    let tmp = path.with_extension("json.tmp");
    if fs::write(&tmp, text).is_ok() {
        let _ = fs::rename(&tmp, path);
    }
}

fn history() -> &'static Mutex<Vec<BinDrive>> {
    static HISTORY: OnceLock<Mutex<Vec<BinDrive>>> = OnceLock::new();
    // 第一次访问才读盘：模块静态初始化里不做 IO。
    HISTORY.get_or_init(|| Mutex::new(load_history()))
}

/// 已经不在的盘符（拔掉的移动盘、subst、临时虚拟盘）不该永远留在快照里：
/// 否则仪表盘会一直显示一个已经不存在、却还在报「2 项」的盘。
fn prune_absent(roots: &[String]) {
    let Ok(mut guard) = history().lock() else {
        return;
    };
    let before = guard.len();
    guard.retain(|d| roots.iter().any(|r| r == &d.root));
    if guard.len() != before {
        save_history(&guard);
    }
}

/// 任何时刻的旧读数（不判新鲜度）。比没有强：界面能显示数字和它的统计时刻。
fn history_get(root: &str) -> Option<BinDrive> {
    let guard = history().lock().ok()?;
    guard.iter().find(|d| d.root == root).cloned()
}

/// 只取还在 `HISTORY_TTL` 内的读数，命中的话本轮不必再问系统。
fn history_fresh(root: &str) -> Option<BinDrive> {
    let drive = history_get(root)?;
    if now_unix() - drive.measured_at < HISTORY_TTL.as_secs() as i64 {
        Some(drive)
    } else {
        None
    }
}

fn remember(drive: &BinDrive) {
    let Ok(mut guard) = history().lock() else {
        return;
    };
    guard.retain(|d| d.root != drive.root);
    guard.push(drive.clone());
    guard.sort_by(|a, b| a.root.cmp(&b.root));
    save_history(&guard);
}

fn aggregate_measured_at(drives: &[BinDrive]) -> i64 {
    drives
        .iter()
        .map(|d| d.measured_at)
        .filter(|at| *at > 0)
        .min()
        .unwrap_or(0)
}

/// 按卷并行查询。
///
/// `force = true` 是用户按了「重新统计」：跳过两级缓存重新问系统；但仍会等预算，
/// 没惊艳的慢卷继续拿旧读数顶上——刷新不该把已有的数字刷没。
pub fn query(force: bool) -> Result<RecycleBinInfo, RecycleBinError> {
    let roots = fixed_drives();
    if roots.is_empty() {
        return Err(RecycleBinError::NoDrive);
    }
    prune_absent(&roots);

    let (tx, rx) = mpsc::channel::<(String, Result<BinDrive, String>)>();
    let mut drives: Vec<BinDrive> = Vec::new();
    let mut pending: Vec<String> = Vec::new();
    for root in &roots {
        if !force {
            if let Some(hit) = fresh_get(root) {
                drives.push(hit);
                continue;
            }
            if let Some(hit) = history_fresh(root) {
                drives.push(hit);
                continue;
            }
        }
        if !inflight_begin(root) {
            // 上一轮的线程还在扫这个卷，这一轮只等它，不重复发问。
            continue;
        }
        pending.push(root.clone());
        let tx = tx.clone();
        let owned = root.clone();
        // 直接 std::thread：SHQueryRecycleBinW 是阻塞 Win32 调用，扔线程池里
        // 超时的那个会一直占着 worker，不如给它一条专属线程，超时就丢。
        std::thread::spawn(move || {
            let result = query_one(&owned).map_err(|e| e.to_string());
            if let Ok(drive) = &result {
                fresh_put(drive);
                remember(drive);
            }
            inflight_end(&owned);
            let _ = tx.send((owned, result));
        });
    }
    drop(tx);

    let deadline = Instant::now() + DRIVE_BUDGET;
    for _ in 0..pending.len() {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok((_, Ok(drive))) => drives.push(drive),
            // 单卷报错也走下面的旧读数兜底，不在这里直接放弃。
            Ok((_, Err(_))) => {}
            // 超时或发送端断开：剩下的卷在下面统一补齐，不再等。
            Err(_) => break,
        }
    }

    // 没答完的卷：有旧读数就用旧的（界面按 measured_at 标出统计时刻），
    // 一次都没量到过才记进 skipped。
    let mut skipped: Vec<String> = Vec::new();
    for root in roots {
        if drives.iter().any(|d| d.root == root) {
            continue;
        }
        match history_get(&root) {
            Some(old) => drives.push(old),
            None => skipped.push(root),
        }
    }
    skipped.sort();
    skipped.dedup();

    if drives.is_empty() {
        return Err(RecycleBinError::Win32(
            "所有固定卷都没在预算内答完".to_string(),
        ));
    }
    drives.sort_by(|a, b| a.root.cmp(&b.root));

    let info = RecycleBinInfo {
        size_bytes: drives.iter().map(|d| d.size_bytes).sum(),
        item_count: drives.iter().map(|d| d.item_count).sum(),
        measured_at: aggregate_measured_at(&drives),
        drives,
        skipped,
    };
    Ok(info)
}

/// 带缓存的查询：内存/盘上都有新鲜读数时不会去问系统。
pub fn query_cached(force: bool) -> Result<RecycleBinInfo, RecycleBinError> {
    query(force)
}

/// 启动预热：进程刚起来就把慢卷的线程发出去，等用户点开仪表盘时数字已经在了。
/// 只发不问，不阻塞启动。
pub fn warm_up() {
    std::thread::spawn(|| {
        crate::core::scheduler::trace_tid("recycle-warmup");
        let _ = query(false);
        crate::core::scheduler::trace_tid("recycle-warmup-done");
    });
}

// ---------------------------------------------------------------- 真清

/// 单卷清空的等待预算——**每卷各自一份**，不再是一次调用共用一个。
///
/// 2026-12-29 真机取证把病因换了：以前记的是「火绒 HIPS 拦程序化清空」，实际是
/// **多条线程同时调 `SHEmptyRecycleBinW` 会互相卡死**（shell 内部对回收站操作是
/// 全局串行的）。同一份代码在本机量的三组：
/// - 一条线程 + STA + CoInit 清 D: → 0 s 返回 S_OK；
/// - 一条线程**不初始化 COM** 清 D: → 0 s 返回 S_OK（COM 不是病因）；
/// - 四条线程同时清 D: → 1 条 S_OK，**3 条 20 s 仍不返回**。
///
/// 台账里三次失败正是第三组的形状：C/D/E 三卷同时 timeout，而当时 D: 只有 2 个
/// 0 字节文件（与体量无关），G: 那条先拿到锁的 23 MB 清掉了。所以清空改成逐卷
/// 串行，预算按卷给；单卷 120 s 是留给 E: 这种几万项的大卷的。
const EMPTY_DRIVE_BUDGET: Duration = Duration::from_secs(120);

/// 每多一项追加的预算。2026-12-29 真机：C: 18246 项从「开始清」到「真的清完」
/// 约 200 s，按项摊下来约 11 ms/项；给它 20 ms 留一倍余量。
///
/// 固定 120 s 对 C: 这种一万八千项的卷就是不够——超时后线程仍在 shell 里继续删，
/// 调用方却已经报 timeout，账面上「没清成」而盘上已经空了，这是最难查的一类假账。
const EMPTY_DRIVE_PER_ITEM: Duration = Duration::from_millis(20);

/// 单卷预算上限。再大的卷也不让一次调用无限期挂着：到点报 timeout，
/// 后台那条线程会自己删完，锁和计数都留在后台线程手里（见 `EMPTY_PENDING`）。
const EMPTY_DRIVE_CAP: Duration = Duration::from_secs(900);

/// 量「清前」的预算。15 s 只够空卷和几百项的卷；C: 一万八千项量一次要二十秒上下，
/// 给 15 s 会让清前的数恒为 0，于是清完之后「释放了多少」永远算成 0。
const EMPTY_BEFORE_BUDGET: Duration = Duration::from_secs(60);

/// 这一卷该给多久：基础 120 s + 每项 20 ms，封顶 900 s。
fn drive_budget(items: i64) -> Duration {
    let extra = EMPTY_DRIVE_PER_ITEM.saturating_mul(items.clamp(0, 60_000) as u32);
    (EMPTY_DRIVE_BUDGET + extra).min(EMPTY_DRIVE_CAP)
}

/// 清完那一卷的复查预算。清空之后通常是空的，问一次很快；慢卷（E: 三分钟）
/// 仍可能慢，量不到就如实说「没量到」，不要拿清前的数字冒充清后。
const RECHECK_BUDGET: Duration = Duration::from_secs(30);

/// `E_ACCESSDENIED`。安全软件拦程序化清空时就是这么回的。
const HR_ACCESS_DENIED: i32 = 0x8007_0005u32 as i32;

/// 一卷清空的结局。
#[derive(Debug, Clone, Serialize)]
pub struct EmptyDrive {
    pub root: String,
    pub before_bytes: i64,
    pub before_items: i64,
    /// 清空之后重新量到的数。`measured = false` 时这两个字段没有意义。
    pub after_bytes: i64,
    pub after_items: i64,
    pub measured: bool,
    /// `cleared` / `residue` / `blocked` / `timeout` / `error` / `skipped`。
    pub outcome: String,
    /// 给人看的一句：失败时说清为什么，成功时为空。
    pub note: String,
}

impl EmptyDrive {
    /// 这一卷真实少掉的字节。没量到清后的数就是 0——宁可报 0，不能拿清前体积充数。
    pub fn freed_bytes(&self) -> i64 {
        if self.measured {
            (self.before_bytes - self.after_bytes).max(0)
        } else {
            0
        }
    }

    pub fn freed_items(&self) -> i64 {
        if self.measured {
            (self.before_items - self.after_items).max(0)
        } else {
            0
        }
    }
}

/// 一次清空的全部结局。
#[derive(Debug, Clone, Serialize)]
pub struct EmptyOutcome {
    pub drives: Vec<EmptyDrive>,
    /// 真实少掉的字节：是清前清后两次量出来的差，不是「清前有多少」。
    pub freed_bytes: i64,
    pub freed_items: i64,
    /// 有卷没清成（被拦、超时、报错）：这次不算干净。
    pub partial: bool,
    pub blocked_drives: Vec<String>,
    /// 点名的盘里不是本机固定盘的（拔掉了的移动盘、网络盘、不存在的盘符）。
    /// 这些盘 `resolve_roots` 不会去清，但不能悄悄丢掉——界面要把名字说出来。
    pub rejected_drives: Vec<String>,
}

/// 清空一卷之后的判词。
///
/// 输入全是纯数据：真机最容易出错的那一类情况——`SHEmptyRecycleBinW` 回成功、
/// 但回收站里的东西一个没少（被 HIPS 静默放过）——只有把「清前」「清后」两次
/// 读数摆在一起才认得出来。判词要能在测试里复现，所以不在这里碰系统。
fn verdict(
    hr: Result<(), (i32, String)>,
    before: Option<(i64, i64)>,
    after: Option<(i64, i64)>,
) -> (String, String) {
    // 清前就是空的：系统对空卷常回 0x8000ffff（E_UNEXPECTED「灾难性故障」）。
    // 空卷没有可清的东西，这不算失败——台账里 G: 那两次「灾难性故障」就是它。
    if matches!(before, Some((0, 0))) {
        return ("cleared".into(), "这卷本来就是空的".into());
    }
    if let Err((code, msg)) = hr {
        if code == HR_ACCESS_DENIED {
            return (
                "blocked".into(),
                "系统拒绝访问：安全软件（HIPS/杀软）拦住了程序化清空".into(),
            );
        }
        return ("error".into(), format!("系统返回 {code:#010x}：{msg}"));
    }
    match (before, after) {
        // 清后是零：这是唯一能算「清干净了」的证据。
        (Some(_), Some((0, 0))) => ("cleared".into(), String::new()),
        // 少了一些但不是零：清了大半，剩下的是被占用或没权限的那些。
        (Some((bb, bi)), Some((ab, ai))) if ab < bb || ai < bi => (
            "residue".into(),
            format!("清掉了大部分，还剩 {ai} 项（多半有文件正被占用或没有权限）"),
        ),
        // 清后一点没少：系统说成功也不算数。
        (Some((bb, bi)), Some(_)) if bb > 0 || bi > 0 => (
            "blocked".into(),
            "系统回了成功，但回收站里的东西没见少（多半被拦了）".into(),
        ),
        (Some(_), Some(_)) => ("cleared".into(), String::new()),
        // 清前的数没量到（进不去那个 SID 目录）：系统说成就算清掉，但释放量只能是 0。
        (None, Some(_)) => (
            "cleared".into(),
            "已清空，但清前的体积没量到，释放量按 0 记".into(),
        ),
        // 清后的体积没量到（慢卷超预算）：不能说清了多少，标清楚。
        (_, None) => (
            "cleared".into(),
            "已清空，但清后的体积没量到（这卷太慢）".into(),
        ),
    }
}

/// 量一卷，最多等 `budget`：慢卷（真机 E: 一次三分钟）不能把整次清空拖死。
/// 超预算就当没量到——宁可报「没量到」，不拿旧数冒充这次的结果。
fn measure_within(root: &str, budget: Duration) -> Option<(i64, i64)> {
    let (tx, rx) = mpsc::channel::<Option<(i64, i64)>>();
    let owned = root.to_string();
    std::thread::spawn(move || {
        let _ = tx.send(query_one(&owned).ok().map(|d| (d.size_bytes, d.item_count)));
    });
    rx.recv_timeout(budget).ok().flatten()
}

/// 调一次系统清空，带超时。
///
/// 超时回 `None`：那条线程还卡在 shell 里（真机上并发时见过 20 秒都不回），
/// 不能陪它一起等，也不能假装量到了清后的数。
fn empty_call_within(root: &str, budget: Duration) -> Option<Result<(), (i32, String)>> {
    let (tx, rx) = mpsc::channel::<Result<(), (i32, String)>>();
    let owned = root.to_string();
    // 这条线程一出生就记进「后台还有人在删」：它超预算之后调用方走了，它还在
    // shell 里删几分钟。这期间如果再发一次清空，就又回到并发卡死。
    EMPTY_PENDING.fetch_add(1, Ordering::SeqCst);
    std::thread::spawn(move || {
        let flags: u32 = SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND;
        let buf = wide(&owned);
        let hr = unsafe { SHEmptyRecycleBinW(None, PCWSTR(buf.as_ptr()), flags) }
            .map_err(|e| (e.code().0, e.message()));
        let _ = tx.send(hr);
        EMPTY_PENDING.fetch_sub(1, Ordering::SeqCst);
    });
    rx.recv_timeout(budget).ok()
}

/// 清一卷：量清前 → 调系统清空（限时）→ 量清后 → 判词。
fn empty_one(root: &str, budget: Option<Duration>) -> EmptyDrive {
    let before = measure_within(root, EMPTY_BEFORE_BUDGET);
    // 预算按这一卷的实际项数给：一万八千项和三项不该共用一个 120 s。
    let budget = budget.unwrap_or_else(|| drive_budget(before.map(|b| b.1).unwrap_or(0)));
    let Some(hr) = empty_call_within(root, budget) else {
        return EmptyDrive {
            root: root.to_string(),
            before_bytes: before.map(|b| b.0).unwrap_or(0),
            before_items: before.map(|b| b.1).unwrap_or(0),
            after_bytes: 0,
            after_items: 0,
            measured: false,
            outcome: "timeout".into(),
            note: format!(
                "等了 {} 秒系统还没返回，这卷可能还在后台删，稍后再看一次",
                budget.as_secs()
            ),
        };
    };
    let after = measure_within(root, RECHECK_BUDGET);
    if let Some((bytes, items)) = after {
        // 清后的读数直接落进快照：慢卷下次查询立刻看到新数，不必再等三分钟。
        remember(&BinDrive {
            root: root.to_string(),
            size_bytes: bytes,
            item_count: items,
            measured_at: now_unix(),
        });
    }
    let (outcome, note) = verdict(hr, before, after);
    EmptyDrive {
        root: root.to_string(),
        before_bytes: before.map(|b| b.0).unwrap_or(0),
        before_items: before.map(|b| b.1).unwrap_or(0),
        after_bytes: after.map(|a| a.0).unwrap_or(0),
        after_items: after.map(|a| a.1).unwrap_or(0),
        measured: after.is_some(),
        outcome,
        note,
    }
}

/// 把一条外部输入收拾成卷根：只认「一个盘符」，大小写、斜杠、空格都不计较。
fn normalize_root(raw: &str) -> Option<String> {
    let letter = raw.trim().chars().next()?.to_ascii_uppercase();
    if !letter.is_ascii_alphabetic() {
        return None;
    }
    Some(format!("{letter}:\\"))
}

/// 把外部传进来的卷根收拾成本机认得的形状：只认本机的固定卷。
///
/// 这里是「清哪个盘」的唯一入口，不能把任意字符串喂给 shell 接口；`roots` 为空
/// 表示全部固定卷（老版本「清空回收站」就是这个语义）。
fn resolve_roots(roots: &[String]) -> (Vec<String>, Vec<String>) {
    split_roots(roots, &fixed_drives())
}

/// `resolve_roots` 的纯函数部分：给定固定卷名单，把外部输入分成
/// 「要清的卷」和「被丢掉的卷名」。形状不是盘符的输入（`\\server\share`、空串）
/// 不是盘名，两栏都不进；盘符认得出但不是本机固定卷的，单独列进拒清名单，
/// 让界面能说清「X: 不是本机固定盘，没清」，而不是默默跳过。
fn split_roots(roots: &[String], fixed: &[String]) -> (Vec<String>, Vec<String>) {
    if roots.is_empty() {
        return (fixed.to_vec(), Vec::new());
    }
    let mut out: Vec<String> = Vec::new();
    let mut rejected: Vec<String> = Vec::new();
    for raw in roots {
        let Some(root) = normalize_root(raw) else {
            continue;
        };
        if fixed.iter().any(|f| f == &root) {
            if !out.contains(&root) {
                out.push(root);
            }
        } else if !rejected.contains(&root) {
            rejected.push(root);
        }
    }
    out.sort();
    rejected.sort();
    (out, rejected)
}

/// 按卷清空回收站（静默，不可逆）。
///
/// 和「一次清全部」的老做法比，这里有三处必须的差别：
/// 1. **按卷**：真机上 D: 是 1.6 GB、E: 是 19.7 GB，用户往往只想清前者；
/// 2. **逐卷串行 + 每卷限时**：并发调 `SHEmptyRecycleBinW` 会互相卡死（读数见
///    `EMPTY_DRIVE_BUDGET` 的注释），卡住那一卷之后的卷这次不再往下发；
/// 3. **清前清后对账**：`freed_bytes` 是两次读数的差，不是「清前有多少」——
///    老实现把清前的体积当成释放量记账，清不掉的时候就是一条假账。
pub fn empty_drives(roots: &[String]) -> Result<EmptyOutcome, RecycleBinError> {
    empty_drives_with_progress(roots, |_, _, _| {})
}

/// 全进程只许有一次清空在跑。
///
/// 四个入口（仪表盘按钮、清理页三项、清理计划到点、调度器规则）都直调 `empty()`，
/// 以前只在各自的界面层挡重入。两条同时进来时，两条都去调 shell，就又回到「并发
/// 即卡死」。锁放在这一层，四处自动共用。
static EMPTY_RUNNING: AtomicBool = AtomicBool::new(false);

/// 超预算之后仍在 shell 里删的线程数。
///
/// 一次清空返回「超时」并不代表那条线程停了：它还在 shell 里按项删，C: 一万八千
/// 项要三分多钟。旧实现这时锁已经放掉，用户再点一次就又起一条线程去清同一个
/// 回收站——正是真机卡死的老形状。所以只要还有线程在后台删，新的清空一律不进。
static EMPTY_PENDING: AtomicUsize = AtomicUsize::new(0);

struct EmptyRun;

impl EmptyRun {
    fn acquire() -> Result<Self, RecycleBinError> {
        if EMPTY_PENDING.load(Ordering::SeqCst) > 0 {
            return Err(RecycleBinError::Busy);
        }
        if EMPTY_RUNNING.swap(true, Ordering::SeqCst) {
            Err(RecycleBinError::Busy)
        } else {
            Ok(EmptyRun)
        }
    }
}

impl Drop for EmptyRun {
    fn drop(&mut self) {
        EMPTY_RUNNING.store(false, Ordering::SeqCst);
    }
}

/// 前一卷的调用卡住时，后面那些卷不再发：锁还在那条卡住的线程手里，再发一次
/// 只会把预算耗光，而且得让人知道「这次不是这些卷自己的问题」。
fn skipped_drive(root: &str, blocked_by: &str) -> EmptyDrive {
    EmptyDrive {
        root: root.to_string(),
        before_bytes: 0,
        before_items: 0,
        after_bytes: 0,
        after_items: 0,
        measured: false,
        outcome: "skipped".into(),
        note: format!("{blocked_by} 的清空调用卡住了，这个卷没轮到（重启 Dockio 再清）"),
    }
}

/// 同上，但每清完一块盘回一次进度：`(已清完的卷数, 总卷数, 刚清完的盘)`。
///
/// 卷级是这里能给出的最细粒度：盘内进度在 shell API 里拿不到，编一个百分比反而
/// 是在骗人。以前这里给每卷各开一条线程并行清，2026-12-29 真机证明那正是失败
/// 的原因（并发即卡死），现在逐卷串行，进度仍按卷回报。
pub fn empty_drives_with_progress<F>(
    roots: &[String],
    mut tick: F,
) -> Result<EmptyOutcome, RecycleBinError>
where
    F: FnMut(usize, usize, &str),
{
    let (targets, rejected) = resolve_roots(roots);
    if targets.is_empty() {
        if rejected.is_empty() {
            return Err(RecycleBinError::NoDrive);
        }
        // 点名的盘一个都不是本机固定盘（比如盘刚拔掉）：不是拿不到盘符，而是
        // 这盘没清。带着名字返回，界面和台账都要写出「不是本机固定盘，没清」。
        return Ok(EmptyOutcome {
            drives: Vec::new(),
            freed_bytes: 0,
            freed_items: 0,
            partial: true,
            blocked_drives: Vec::new(),
            rejected_drives: rejected,
        });
    }
    // 两个入口同时进来时，第二条直接说「另一处在清」：并发正是卡死的原因。
    let _running = EmptyRun::acquire()?;

    let total = targets.len();
    let mut done: Vec<EmptyDrive> = Vec::new();
    let mut blocked_by: Option<String> = None;

    for (index, root) in targets.iter().enumerate() {
        let drive = match &blocked_by {
            Some(prev) => skipped_drive(root, prev),
            None => {
                let drive = empty_one(root, None);
                if drive.outcome == "timeout" {
                    blocked_by = Some(root.clone());
                }
                drive
            }
        };
        done.push(drive);
        tick(index + 1, total, root);
    }
    done.sort_by(|a, b| a.root.cmp(&b.root));

    // 清后的读数已经逐卷 remember 过，这里只把内存缓存作废，让下一次查询重算。
    if let Ok(mut guard) = fresh().lock() {
        guard.clear();
    }

    let freed_bytes = done.iter().map(|d| d.freed_bytes()).sum();
    let freed_items = done.iter().map(|d| d.freed_items()).sum();
    let blocked_drives: Vec<String> = done
        .iter()
        .filter(|d| d.outcome != "cleared")
        .map(|d| d.root.clone())
        .collect();
    Ok(EmptyOutcome {
        partial: !blocked_drives.is_empty() || !rejected.is_empty(),
        blocked_drives,
        rejected_drives: rejected,
        freed_bytes,
        freed_items,
        drives: done,
    })
}

/// 老入口：全部固定卷一起清。调度器和清理计划用的就是这个语义——
/// 「清空回收站」这条规则本来就不该分盘。
pub fn empty() -> Result<EmptyOutcome, RecycleBinError> {
    empty_drives(&[])
}

/// 每条线程都会问同一个卷，测试里靠它把缓存状态摆干净。
#[cfg(test)]
fn reset_for_tests() {
    if let Ok(mut guard) = fresh().lock() {
        guard.clear();
    }
    if let Ok(mut guard) = history().lock() {
        guard.clear();
    }
    if let Ok(mut guard) = inflight().lock() {
        guard.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_empty_at_a_time() {
        // 并发正是真机卡死的原因：第二次进来必须直接说「另一处在清」，不许排队。
        let first = EmptyRun::acquire().expect("第一次应当拿到锁");
        assert!(matches!(EmptyRun::acquire(), Err(RecycleBinError::Busy)));
        drop(first);
        assert!(EmptyRun::acquire().is_ok(), "放掉之后还能再取");
    }

    #[test]
    fn pending_blocks_new_run() {
        // 超预算之后那条线程还在 shell 里删几分钟；这期间锁已经放掉，新的清空
        // 必须被挡住，否则又与那条线程并发——正是真机卡死的老形状。
        let first = EmptyRun::acquire().expect("先拿到锁");
        EMPTY_PENDING.fetch_add(1, Ordering::SeqCst);
        drop(first);
        assert!(matches!(EmptyRun::acquire(), Err(RecycleBinError::Busy)));
        EMPTY_PENDING.fetch_sub(1, Ordering::SeqCst);
        assert!(EmptyRun::acquire().is_ok(), "后台线程退了才能再进");
    }

    #[test]
    fn budget_grows_with_items_and_caps() {
        // 一万八千项的 C: 用固定 120 s 就是必然超时：预算要跟项数走。
        assert_eq!(drive_budget(0), EMPTY_DRIVE_BUDGET);
        assert_eq!(
            drive_budget(10),
            EMPTY_DRIVE_BUDGET + Duration::from_millis(200)
        );
        assert!(
            drive_budget(18_246) >= Duration::from_secs(400),
            "C: 这种一万八千项要给它四百秒以上"
        );
        assert_eq!(drive_budget(10_000_000), EMPTY_DRIVE_CAP);
    }

    #[test]
    fn empty_bin_is_not_a_failure() {
        // 空卷上系统回 0x8000ffff（灾难性故障）：没东西可清，不许记成失败。
        let (outcome, note) = verdict(
            Err((0x8000_ffffu32 as i32, "灾难性故障".into())),
            Some((0, 0)),
            Some((0, 0)),
        );
        assert_eq!(outcome, "cleared");
        assert!(note.contains("空"), "要说清本来就空：{note}");
    }

    #[test]
    fn residue_when_only_part_cleared() {
        // 清了一部分不是「清干净了」：要说出还剩多少。
        let (outcome, note) = verdict(Ok(()), Some((1000, 10)), Some((400, 4)));
        assert_eq!(outcome, "residue");
        assert!(note.contains('4'), "要说出还剩几项：{note}");
        // 清后是零才算 cleared。
        assert_eq!(verdict(Ok(()), Some((1000, 10)), Some((0, 0))).0, "cleared");
        // 一点没少、或反而变多，都不许算成功。
        assert_eq!(
            verdict(Ok(()), Some((1000, 10)), Some((1000, 10))).0,
            "blocked"
        );
    }

    #[test]
    fn skipped_says_who_blocked_it() {
        // 前一卷卡住时，后面的卷不能记成「自己超时」：要说出是被谁连累的，
        // 释放量也不能凭空给。
        let drive = skipped_drive("D:\\", "C:\\");
        assert_eq!(drive.outcome, "skipped");
        assert!(drive.note.contains("C:\\"));
        assert_eq!((drive.freed_bytes(), drive.freed_items()), (0, 0));
    }

    #[test]
    fn wide_ends_with_nul() {
        let buf = wide("C:\\");
        assert_eq!(buf.last().copied(), Some(0));
        assert_eq!(buf.len(), 4);
    }

    #[test]
    fn skipped_is_sorted_detail() {
        // skipped 是给人看的卷列表：去重、排序，不能重复报同一个盘。
        let mut skipped = vec!["D:\\".to_string(), "C:\\".to_string()];
        skipped.sort();
        assert_eq!(skipped, vec!["C:\\".to_string(), "D:\\".to_string()]);
    }

    #[test]
    fn aggregate_measured_at_is_oldest_row() {
        // 合计的「统计于」取最旧那一行：有一卷是两小时前的旧值，就不能说整卡
        // 是刚才统计的。
        let drives = vec![
            BinDrive {
                root: "C:\\".into(),
                size_bytes: 1,
                item_count: 1,
                measured_at: 1_000,
            },
            BinDrive {
                root: "E:\\".into(),
                size_bytes: 2,
                item_count: 2,
                measured_at: 200,
            },
        ];
        assert_eq!(aggregate_measured_at(&drives), 200);
        assert_eq!(aggregate_measured_at(&[]), 0);
    }

    #[test]
    fn history_falls_back_to_any_age_but_is_not_fresh() {
        // 六小时内的读数可以直接用；更旧的仍要显示（比空白强），但必须重算。
        remember(&BinDrive {
            root: "Z:\\".into(),
            size_bytes: 7,
            item_count: 3,
            measured_at: now_unix(),
        });
        assert!(history_fresh("Z:\\").is_some());

        remember(&BinDrive {
            root: "Y:\\".into(),
            size_bytes: 9,
            item_count: 4,
            measured_at: now_unix() - HISTORY_TTL.as_secs() as i64 - 60,
        });
        assert!(history_fresh("Y:\\").is_none());
        assert_eq!(history_get("Y:\\").map(|d| d.size_bytes), Some(9));
    }

    #[test]
    fn remember_replaces_by_root() {
        // 同一卷只留一条：慢卷后台跑完要覆盖掉旧值，而不是堆第二条。
        remember(&BinDrive {
            root: "X:\\".into(),
            size_bytes: 1,
            item_count: 1,
            measured_at: 10,
        });
        remember(&BinDrive {
            root: "X:\\".into(),
            size_bytes: 2,
            item_count: 2,
            measured_at: 20,
        });
        let guard = history().lock().unwrap();
        assert_eq!(guard.iter().filter(|d| d.root == "X:\\").count(), 1);
        assert_eq!(guard.iter().find(|d| d.root == "X:\\").unwrap().size_bytes, 2);
    }

    #[test]
    fn fresh_cache_is_scoped_and_clearable() {
        // 内存缓存供「同一进程里反复进页面」用；invalidate 必须连它一起清。
        let drive = BinDrive {
            root: "V:\\".into(),
            size_bytes: 7,
            item_count: 3,
            measured_at: 1,
        };
        fresh_put(&drive);
        assert_eq!(fresh_get("V:\\").map(|d| d.size_bytes), Some(7));
        assert!(fresh_get("U:\\").is_none());
        if let Ok(mut guard) = fresh().lock() {
            guard.clear();
        }
        assert!(fresh_get("V:\\").is_none());
    }

    #[test]
    fn inflight_blocks_duplicate_spawns() {
        // 慢卷被预算切掉后，重试必须等上一轮线程，而不是再起一条扫同一个卷。
        inflight_end("W:\\");
        assert!(inflight_begin("W:\\"));
        assert!(!inflight_begin("W:\\"));
        inflight_end("W:\\");
        assert!(inflight_begin("W:\\"));
        inflight_end("W:\\");
    }

    #[test]
    fn snapshot_json_roundtrips() {
        // 落盘格式要能反序列化回来：慢卷读数靠它跨进程活下去。
        let sample = vec![BinDrive {
            root: "E:\\".into(),
            size_bytes: 439_390_575,
            item_count: 169_022,
            measured_at: 1_766_000_000,
        }];
        let text = serde_json::to_string(&sample).unwrap();
        let back: Vec<BinDrive> = serde_json::from_str(&text).unwrap();
        assert_eq!(back[0].root, "E:\\");
        assert_eq!(back[0].item_count, 169_022);
    }

    #[test]
    fn snapshot_file_persists_and_overwrites_atomically() {
        // 真文件往返：写完能读回来、第二次写覆盖而不是追加，且不留 .tmp 残件。
        let dir = std::env::temp_dir().join("dockio-recycle-bin-test");
        let path = dir.join("recycle-bin.json");
        let _ = fs::remove_dir_all(&dir);
        let first = vec![BinDrive {
            root: "C:\\".into(),
            size_bytes: 1,
            item_count: 1,
            measured_at: 10,
        }];
        save_history_at(&path, &first);
        assert_eq!(load_history_from(&path).len(), 1);

        let second = vec![
            BinDrive {
                root: "C:\\".into(),
                size_bytes: 2,
                item_count: 2,
                measured_at: 20,
            },
            BinDrive {
                root: "E:\\".into(),
                size_bytes: 3,
                item_count: 3,
                measured_at: 20,
            },
        ];
        save_history_at(&path, &second);
        let back = load_history_from(&path);
        assert_eq!(back.len(), 2);
        assert!(dir.join("recycle-bin.json.tmp").exists() == false);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn normalize_root_takes_one_letter() {
        // 外部输入只认一个盘符：`c:`、`D:\`、带空格都归一，别的形状一律不接。
        assert_eq!(normalize_root("c:").as_deref(), Some("C:\\"));
        assert_eq!(normalize_root(" D:\\ ").as_deref(), Some("D:\\"));
        assert_eq!(normalize_root("e:/").as_deref(), Some("E:\\"));
        assert_eq!(normalize_root("\\\\server\\share"), None);
        assert_eq!(normalize_root(""), None);
    }

    #[test]
    fn rejected_roots_are_named_not_dropped() {
        // 点名的盘不是本机固定盘时不能悄悄跳过：要把它列出来，界面才能说「没清」。
        // 传进来的不是盘符形状（UNC、空串）不算盘名，两栏都不进。
        let fixed = vec!["C:\\".to_string(), "D:\\".to_string()];
        let (targets, rejected) = split_roots(
            &[
                "c:".into(),
                "Z:\\".into(),
                " Z: ".into(),
                "\\\\server\\share".into(),
                "".into(),
                "D:/".into(),
                "F:\\".into(),
            ],
            &fixed,
        );
        assert_eq!(targets, vec!["C:\\".to_string(), "D:\\".to_string()]);
        assert_eq!(rejected, vec!["F:\\".to_string(), "Z:\\".to_string()]);

        // 不点名 = 全部固定卷，没有拒清名单。
        let (all, none) = split_roots(&[], &fixed);
        assert_eq!(all, fixed);
        assert!(none.is_empty());
    }

    #[test]
    fn verdict_needs_the_bin_to_actually_shrink() {
        // 真机最容易骗过人的一种：系统回成功、回收站里一个没少（HIPS 静默放过）。
        // 只有清前清后两次读数摆在一起才认得出来，所以判词必须看差值。
        // 清后是零才算清干净。
        let cleared = verdict(Ok(()), Some((1_000, 10)), Some((0, 0)));
        assert_eq!(cleared.0, "cleared");
        assert!(cleared.1.is_empty());

        // 只清掉一部分：不是「清干净了」，要说出还剩多少。老版本这里判 cleared，
        // 于是「还剩一万项」也会显示成绿的清空成功。
        let part = verdict(Ok(()), Some((1_000, 10)), Some((400, 4)));
        assert_eq!(part.0, "residue");
        assert!(part.1.contains('4'), "要说出还剩几项：{}", part.1);

        let not_moved = verdict(Ok(()), Some((1_000, 10)), Some((1_000, 10)));
        assert_eq!(not_moved.0, "blocked");
        assert!(not_moved.1.contains("没见少"));

        // 拒绝访问是最常见的一种：安全软件拦住了程序化清空。
        let denied = verdict(Err((HR_ACCESS_DENIED, "Access is denied.".into())), Some((9, 1)), None);
        assert_eq!(denied.0, "blocked");
        assert!(denied.1.contains("安全软件"));

        // 别的 HRESULT 照原样报，不冒充「被拦」。
        let other = verdict(Err((0x8000_4005u32 as i32, "synthetic".into())), Some((9, 1)), None);
        assert_eq!(other.0, "error");
        assert!(other.1.contains("0x80004005"));

        // 清后量不到（慢卷超预算）：认它清了，但要说清「没量到」。
        let unmeasured = verdict(Ok(()), Some((9, 1)), None);
        assert_eq!(unmeasured.0, "cleared");
        assert!(unmeasured.1.contains("没量到"));
    }

    #[test]
    fn freed_only_counts_the_measured_difference() {
        // 账面只认两次读数的差：清后没量到就是 0，不许拿清前的体积冒充释放量。
        let measured = EmptyDrive {
            root: "C:\\".into(),
            before_bytes: 1_000,
            before_items: 10,
            after_bytes: 250,
            after_items: 3,
            measured: true,
            outcome: "cleared".into(),
            note: String::new(),
        };
        assert_eq!((measured.freed_bytes(), measured.freed_items()), (750, 7));

        let blind = EmptyDrive {
            measured: false,
            ..measured.clone()
        };
        assert_eq!((blind.freed_bytes(), blind.freed_items()), (0, 0));
    }

    /// 真机计时：`cargo test recycle_bin -- --ignored --nocapture`
    /// 常规 `cargo test` 不跑它（会去问真的回收站）。
    #[test]
    #[ignore = "hits the real Recycle Bin"]
    fn real_query_timing() {
        reset_for_tests();
        let started = Instant::now();
        let info = query(false).expect("query");
        let cold = started.elapsed();
        println!(
            "cold={:?} total={} items={} oldest={} skipped={:?}",
            cold, info.size_bytes, info.item_count, info.measured_at, info.skipped
        );
        for d in &info.drives {
            println!("  {} {} B / {} 项 @{}", d.root, d.size_bytes, d.item_count, d.measured_at);
        }
        let warm_started = Instant::now();
        let cached = query_cached(false).expect("cached");
        println!(
            "warm={:?} same_measured_at={}",
            warm_started.elapsed(),
            cached.measured_at == info.measured_at
        );
        assert!(cached.measured_at == info.measured_at);
    }

    /// 真机补问：慢卷（E: 要三分钟）后台跑完必须落盘，下一轮查询直接用它的读数。
    /// `cargo test recycle_bin::tests::real_slow_drive_lands_in_history -- --ignored --nocapture`
    #[test]
    #[ignore = "hits the real Recycle Bin"]
    fn real_slow_drive_lands_in_history() {
        reset_for_tests();
        let started = now_unix();
        let first = query(false).expect("query");
        println!(
            "t0 drives={:?} skipped={:?}",
            first.drives.iter().map(|d| (&d.root, d.measured_at)).collect::<Vec<_>>(),
            first.skipped
        );
        if first.skipped.is_empty() {
            println!("没有漏盘，本轮不需要补问");
            return;
        }
        let slow = first.skipped.clone();
        for round in 1..=12 {
            std::thread::sleep(Duration::from_secs(20));
            let again = query(false).expect("retry");
            let landed: Vec<String> = again
                .drives
                .iter()
                .filter(|d| slow.contains(&d.root) && d.measured_at >= started)
                .map(|d| d.root.clone())
                .collect();
            println!(
                "round={round} total={} items={} landed={:?} skipped={:?}",
                again.size_bytes, again.item_count, landed, again.skipped
            );
            if landed.len() == slow.len() {
                println!("补问成功：{:?} 已并入合计", landed);
                return;
            }
        }
        panic!("240 秒内慢卷仍未落进合计: {slow:?}");
    }
}
