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

/// 清空后让两级缓存和盘上快照一起作废：清空之后旧数字全错。
pub fn invalidate() {
    if let Ok(mut guard) = fresh().lock() {
        guard.clear();
    }
    if let Some(path) = snapshot_path() {
        let _ = fs::remove_file(path);
    }
    if let Ok(mut guard) = history().lock() {
        guard.clear();
    }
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

/// 清空回收站（静默）。返回清空前的快照，供界面报「释放了多少」。
pub fn empty() -> Result<RecycleBinInfo, RecycleBinError> {
    let before = query_cached(false)?;

    let flags: u32 = SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND;
    check(unsafe { SHEmptyRecycleBinW(None, PCWSTR::null(), flags) })?;
    invalidate();

    Ok(before)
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
