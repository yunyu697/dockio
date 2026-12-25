// F-05: Temp file scan and controlled cleanup. Aggregates sizes under the user
// temp directory and the Windows temp directory.
//
// A full walk can touch hundreds of thousands of files, so the scan runs on
// a blocking thread and its result is cached. Readers take the cached snapshot
// without triggering a walk; an explicit refresh re-scans in the background.
//
// Cleanup is conservative: symlinks are skipped, files modified within the
// recent-age window are left alone (likely in use), and locked / inaccessible
// files are reported rather than forced. Only files are removed; empty
// directories are pruned best-effort.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::modules::cleanup_skip::SkipSet;

/// Top-level entries kept for the UI breakdown.
const MAX_ENTRIES: usize = 20;

/// 自动刷新只补「陈旧」快照。真机 2026-12-21：%TEMP% 17.2 万文件、36 GB，
/// 一次全量走盘要三分钟上下、把一个核吃满（全是 ZwCreateFile / ZwQueryDirectoryFile）。
/// 界面每次挂载都顺手重扫，等于每次开机都在后台烧一个核，而且用户什么都看不到。
/// 半小时内的快照直接拿来用，真要最新数字由用户按「重新统计」。
const SCAN_TTL: Duration = Duration::from_secs(30 * 60);

/// 同一时刻只许有一次走盘。界面里仪表盘和清理页可能同时挂载，
/// 两次并发全量扫描只会把时间翻倍。
static SCANNING: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TempEntry {
    pub name: String,
    pub size_bytes: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TempFilesInfo {
    pub size_bytes: i64,
    pub file_count: i64,
    pub entries: Vec<TempEntry>,
    /// 扫描时刻（Unix 秒）。0 表示来源不明（旧版快照）。
    #[serde(default)]
    pub measured_at: i64,
}

/// Outcome of a temp cleanup pass.
#[derive(Debug, Clone, Serialize)]
pub struct TempCleanupResult {
    pub freed_bytes: i64,
    pub removed_count: usize,
    /// Files held open or otherwise not deletable; left in place.
    pub locked_count: usize,
    /// Files skipped because they were modified within the recent-age window.
    pub skipped_age: usize,
    /// Other entries skipped: symlinks, directories, unreadable metadata.
    pub skipped_other: usize,
    /// 被排除规则放过的文件数（本来会被删、规则说别动的那部分）。
    pub skipped_rule: usize,
    /// 那部分文件占多少字节。它不在 `freed_bytes` 里，界面要能分开说。
    pub skipped_rule_bytes: i64,
}

impl Default for TempCleanupResult {
    fn default() -> Self {
        Self {
            freed_bytes: 0,
            removed_count: 0,
            locked_count: 0,
            skipped_age: 0,
            skipped_other: 0,
            skipped_rule: 0,
            skipped_rule_bytes: 0,
        }
    }
}

/// Files touched within this window are treated as in-use and left alone.
const MIN_AGE_SECS: u64 = 10 * 60;

/// Cached snapshot plus the time it was produced.
static CACHE: Mutex<Option<(Instant, TempFilesInfo)>> = Mutex::new(None);

fn user_temp() -> Option<PathBuf> {
    std::env::var("TEMP")
        .or_else(|_| std::env::var("TMP"))
        .ok()
        .map(PathBuf::from)
}

fn windows_temp() -> PathBuf {
    std::env::var("SystemRoot")
        .map(|r| PathBuf::from(r).join("Temp"))
        .unwrap_or_else(|_| PathBuf::from(r"C:\Windows\Temp"))
}

/// Recursively sum bytes and file count under one directory. Symlinks are
/// skipped to avoid following loops. Returns (bytes, files, top-level entries).
fn scan_dir(dir: &PathBuf) -> (i64, i64, Vec<TempEntry>) {
    let mut total: i64 = 0;
    let mut count: i64 = 0;
    let mut entries: Vec<TempEntry> = Vec::new();

    let Ok(read) = fs::read_dir(dir) else {
        return (0, 0, entries);
    };

    for item in read.flatten() {
        let path = item.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }

        let name = item.file_name().to_string_lossy().to_string();
        if meta.is_dir() {
            let (sub_total, sub_count, _) = scan_dir(&path);
            total += sub_total;
            count += sub_count;
            entries.push(TempEntry {
                name,
                size_bytes: sub_total,
            });
        } else if meta.is_file() {
            let len = meta.len() as i64;
            total += len;
            count += 1;
            entries.push(TempEntry { name, size_bytes: len });
        }
    }

    entries.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
    (total, count, entries)
}

/// 走盘线程降到「低于正常」优先级。
///
/// 快照有 TTL、界面有可见性门控，但「可见且快照过期」时仍然会真扫一次；真机
/// 36 GB / 17.2 万文件那一次要三分钟上下。正常优先级下它会和一个前台窗口抢
/// 时间片（内核态占 95%，风扇直接起飞），降一档之后重活只在空闲槽里跑。
#[cfg(windows)]
struct LowPriorityGuard(Option<i32>);

#[cfg(windows)]
impl LowPriorityGuard {
    fn new() -> Self {
        use windows::Win32::System::Threading::{
            GetCurrentThread, GetThreadPriority, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        unsafe {
            let thread = GetCurrentThread();
            let prev = GetThreadPriority(thread);
            if SetThreadPriority(thread, THREAD_PRIORITY_BELOW_NORMAL).is_ok() {
                Self(Some(prev))
            } else {
                Self(None)
            }
        }
    }
}

#[cfg(windows)]
impl Drop for LowPriorityGuard {
    fn drop(&mut self) {
        use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY};
        if let Some(prev) = self.0 {
            // THREAD_PRIORITY_ERROR_RETURN (0x7FFFFFFF) 不是可回写值。
            if prev != i32::MAX {
                unsafe {
                    let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY(prev));
                }
            }
        }
    }
}

#[cfg(not(windows))]
struct LowPriorityGuard;

#[cfg(not(windows))]
impl LowPriorityGuard {
    fn new() -> Self {
        Self
    }
}

fn scan_all() -> TempFilesInfo {
    let _low = LowPriorityGuard::new();
    let dirs: Vec<PathBuf> = user_temp()
        .into_iter()
        .chain(std::iter::once(windows_temp()))
        .collect();

    let mut size_bytes: i64 = 0;
    let mut file_count: i64 = 0;
    let mut all: Vec<TempEntry> = Vec::new();

    for dir in dirs {
        let (bytes, files, mut entries) = scan_dir(&dir);
        size_bytes += bytes;
        file_count += files;
        all.append(&mut entries);
    }

    all.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
    all.truncate(MAX_ENTRIES);

    TempFilesInfo {
        size_bytes,
        file_count,
        entries: all,
        measured_at: now_unix(),
    }
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 上次扫描结果的落盘副本。进程内缓存一重启就没了，而一次全量走盘要按分钟算，
/// 刚启动那阵卡片只能显示「加载中」。所以把上一次的结果留在盘上，新进程先拿它
/// 顶上（界面上标注扫描时刻），后台再扫一遍替换。
fn snapshot_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|dir| {
        PathBuf::from(dir)
            .join("com.dockio.desktop")
            .join("temp-files.json")
    })
}

fn load_snapshot() -> Option<TempFilesInfo> {
    let path = snapshot_path()?;
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str::<TempFilesInfo>(&text).ok()
}

fn save_snapshot(info: &TempFilesInfo) {
    let Some(path) = snapshot_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_string(info) {
        let _ = fs::write(path, text);
    }
}

/// Return the cached snapshot without walking the disk. Falls back to the
/// on-disk snapshot from the previous run; `None` only when there has never
/// been a completed scan.
pub fn cached() -> Option<TempFilesInfo> {
    if let Ok(cache) = CACHE.lock() {
        if let Some((_, info)) = cache.as_ref() {
            return Some(info.clone());
        }
    }
    let disk = load_snapshot()?;
    if let Ok(mut cache) = CACHE.lock() {
        *cache = Some((Instant::now(), disk.clone()));
    }
    Some(disk)
}

/// Re-scan the temp directories and store the result in the cache. Heavy:
/// callers must run this on a blocking thread.
pub fn refresh() -> TempFilesInfo {
    SCANNING.store(true, Ordering::Release);
    let info = scan_all();
    if let Ok(mut cache) = CACHE.lock() {
        *cache = Some((Instant::now(), info.clone()));
    }
    save_snapshot(&info);
    SCANNING.store(false, Ordering::Release);
    info
}

/// 快照年龄（秒）。`None` 表示还没有任何完成的扫描。
pub fn snapshot_age_secs() -> Option<i64> {
    let info = cached()?;
    if info.measured_at <= 0 {
        return None;
    }
    Some((now_unix() - info.measured_at).max(0))
}

/// 自动刷新入口。
///
/// `force = false`（界面自动）时：TTL 内的快照直接返回，不碰磁盘；已经有
/// 一条线程在走盘时也直接返回现有读数——两次并发全量扫描只会把时间翻倍。
/// `force = true` 只给用户按「重新统计」用。
pub fn refresh_if_stale(force: bool) -> Option<TempFilesInfo> {
    if !force {
        if let Some(age) = snapshot_age_secs() {
            if age < SCAN_TTL.as_secs() as i64 {
                return cached();
            }
        }
    }
    if SCANNING.swap(true, Ordering::AcqRel) {
        return cached();
    }
    let info = scan_all();
    if let Ok(mut cache) = CACHE.lock() {
        *cache = Some((Instant::now(), info.clone()));
    }
    save_snapshot(&info);
    SCANNING.store(false, Ordering::Release);
    Some(info)
}

/// Whether a file is old enough to be safe to remove. Missing/unknown mtimes
/// are treated as not-old-enough so we never delete something we cannot judge.
fn old_enough(meta: &fs::Metadata) -> bool {
    meta.modified()
        .ok()
        .and_then(|m| SystemTime::now().duration_since(m).ok())
        .map(|age| age.as_secs() >= MIN_AGE_SECS)
        .unwrap_or(false)
}

/// 递归删一个目录里够老、且没被排除规则挡下的文件，再尽力清空子目录。
///
/// 排除规则要在**这里**生效：临时文件是固定的两个根，用户能表达的「别动它」
/// 只有一条路径——在规则里点名某个子目录或某类文件。以前只在「目录目标」里
/// 认规则，同一个子目录配了规则，走临时文件这条路照样被删干净。
/// 清理时每删掉这么多文件回一次进度。
///
/// 17 万个文件逐条 emit 会把 IPC 堵死（界面反而卡）；250 个一次在真机上约
/// 几十毫秒到一两百毫秒，进度条足够连续，也不会把删除本身拖慢。
const PROGRESS_EVERY: usize = 250;

fn clean_dir<F>(
    dir: &PathBuf,
    result: &mut TempCleanupResult,
    skips: &SkipSet,
    removed_mark: &mut usize,
    tick: &mut F,
) where
    F: FnMut(i64, i64, i64, &std::path::Path),
{
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };

    let mut sub_dirs: Vec<PathBuf> = Vec::new();
    for item in read.flatten() {
        let path = item.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            result.skipped_other += 1;
            continue;
        };
        if meta.file_type().is_symlink() {
            result.skipped_other += 1;
            continue;
        }

        if meta.is_dir() {
            // 目录级规则在进门之前就判：整块不进去、也不参与空目录回收。
            if skips.hit(&path).is_some() {
                result.skipped_rule += 1;
                continue;
            }
            sub_dirs.push(path);
            continue;
        }
        if !meta.is_file() {
            result.skipped_other += 1;
            continue;
        }

        if !old_enough(&meta) {
            result.skipped_age += 1;
            continue;
        }

        // 年龄线先判：只有「本来会被删」的文件才记进放过账，否则这条数会虚高。
        if skips.hit(&path).is_some() {
            result.skipped_rule += 1;
            result.skipped_rule_bytes += meta.len() as i64;
            continue;
        }

        let len = meta.len() as i64;
        match fs::remove_file(&path) {
            Ok(_) => {
                result.freed_bytes += len;
                result.removed_count += 1;
                *removed_mark += 1;
                if *removed_mark % PROGRESS_EVERY == 0 {
                    tick(
                        result.removed_count as i64,
                        result.locked_count as i64,
                        result.freed_bytes,
                        dir,
                    );
                }
            }
            Err(_) => result.locked_count += 1,
        }
    }

    for sub in sub_dirs {
        clean_dir(&sub, result, skips, removed_mark, tick);
        // Only succeeds when the directory is now empty; ignore otherwise.
        let _ = fs::remove_dir(&sub);
    }
}

/// Safely clear eligible files under the temp directories, then refresh the
/// cached snapshot. Heavy: callers must run this on a blocking thread.
pub fn cleanup() -> TempCleanupResult {
    cleanup_with_progress(|_, _, _, _| {})
}

/// 同上，但每删掉 `PROGRESS_EVERY` 个文件回一次进度：
/// `(已删, 占用中, 已释放字节, 当前所在目录)`。
///
/// 临时文件这一项最慢（真机 17.2 万文件），过去只能看着按钮变灰等——
/// 界面既不知道在清哪一层目录，也不知道还要多久。进度从删除这一侧回，
/// 比前端按下后自己转圈诚实：数字只有真删掉才涨。
pub fn cleanup_with_progress<F>(mut tick: F) -> TempCleanupResult
where
    F: FnMut(i64, i64, i64, &std::path::Path),
{
    let mut result = TempCleanupResult::default();
    // 整趟用同一份规则快照：中途改规则不该让同一趟里前后判两套。
    let skips = crate::modules::cleanup_skip::current();
    let mut removed_mark = 0usize;

    if let Some(user) = user_temp() {
        clean_dir(&user, &mut result, &skips, &mut removed_mark, &mut tick);
    }
    clean_dir(
        &windows_temp(),
        &mut result,
        &skips,
        &mut removed_mark,
        &mut tick,
    );

    refresh();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::cleanup_skip::SkipRule;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "dockio-temp-{tag}-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).expect("建临时目录");
        dir
    }

    /// 排除规则点名的子目录：临时文件清理不许进去，也不许把它的壳删掉。
    ///
    /// 这条以前是空白：规则只在「目录目标」那条路径上生效，同一个子目录配了
    /// 「别动」，走临时文件这条路照样被清干净——用户配了规则却看着文件消失。
    #[test]
    fn rule_named_subdirectory_is_never_entered() {
        let root = scratch("keep");
        fs::create_dir_all(root.join("keep/inner")).unwrap();
        fs::write(root.join("keep/inner/deep.bin"), vec![7u8; 10]).unwrap();
        fs::write(root.join("plain.bin"), vec![7u8; 10]).unwrap();

        let skips = SkipSet::from_rules(&[SkipRule {
            id: "skip-keep".into(),
            kind: "folder".into(),
            value: root.join("keep").to_string_lossy().to_string(),
            note: String::new(),
            at: 0,
        }]);

        let mut result = TempCleanupResult::default();
        let mut mark = 0usize;
        clean_dir(&root, &mut result, &skips, &mut mark, &mut |_, _, _, _| {});

        assert!(
            root.join("keep/inner/deep.bin").exists(),
            "规则点名的目录必须原样留着"
        );
        assert_eq!(result.skipped_rule, 1, "应当记下这一处被规则放过");
        assert_eq!(result.removed_count, 0, "两个文件都是新的，一个也不该删");
        let _ = fs::remove_dir_all(&root);
    }

    /// 没有规则时不许凭空报「放过」：这条账会被回执引用，虚报就是假账。
    #[test]
    fn no_rules_means_no_skip_accounting() {
        let root = scratch("norule");
        fs::write(root.join("a.bin"), vec![7u8; 10]).unwrap();
        let mut result = TempCleanupResult::default();
        let mut mark = 0usize;
        clean_dir(
            &root,
            &mut result,
            &SkipSet::default(),
            &mut mark,
            &mut |_, _, _, _| {},
        );
        assert_eq!((result.skipped_rule, result.skipped_rule_bytes), (0, 0));
        let _ = fs::remove_dir_all(&root);
    }
}
