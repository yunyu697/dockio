// Large file scan v2: pick the roots, a size floor and an age floor, walk them
// once, and hand the UI the biggest hits plus which subfolder they live in.
//
// Why this is not a simple `read_dir` loop any more: on a real machine the
// answer to "what is eating my disk" is spread over several drives (a full D:
// here, a packed user folder there), and the interesting files are usually the
// ones nobody touched for a year. The old version could only look at five
// personal folders under the user profile, had no age dimension, and could not
// be stopped — so it could not answer the question it was named after.
//
// Read-only: entries are stat'ed, never opened for writing or deleted. System
// directories are skipped, symlinks are not followed, and a time budget plus a
// file cap keep the walk bounded.
//
// Cancellation and progress follow the disk-usage module: the scan runs on a
// blocking thread, pushes `large-files:progress` while it walks and
// `large-files:done` when it stops, so the view can re-attach after a remount.

use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use tauri::{AppHandle, Emitter, State};

/// Hits handed to the UI. Beyond this the list stops being readable anyway.
const MAX_ENTRIES: usize = 400;
/// Files we are willing to stat in one scan.
const MAX_FILES: u64 = 1_500_000;
/// Wall-clock budget: a scan that runs longer than this is answering a question
/// the user already stopped caring about.
const TIME_BUDGET: Duration = Duration::from_secs(60);
/// Progress cadence.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);
/// Directories that never belong in a "what is eating my disk" answer.
const SKIP_NAMES: [&str; 10] = [
    "System Volume Information",
    "$Recycle.Bin",
    "$WinREAgent",
    "Config.Msi",
    "Recovery",
    "$SysReset",
    "Windows",
    "Program Files",
    "Program Files (x86)",
    "ProgramData",
];
/// Files the OS owns and the user cannot act on. Listing a 39 GB pagefile.sys as
/// "the biggest thing on your disk" is technically true and completely useless.
const SKIP_FILES: [&str; 3] = ["pagefile.sys", "hiberfil.sys", "swapfile.sys"];
const DAY_MS: i64 = 86_400_000;

/// Why the walk ended. Mirrors `disk_usage::StopReason` so the UI can word the
/// two the same way: a manual stop is not a cap and must not read like one.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    None,
    Cancelled,
    Files,
    Time,
}

#[derive(Debug, Clone, Serialize)]
pub struct LargeFile {
    pub name: String,
    pub path: String,
    pub size_bytes: u64,
    /// Last-modified time as epoch milliseconds; 0 when unknown.
    pub modified_ms: i64,
    /// Whole days since the last write; 0 when the time is unknown.
    pub age_days: u32,
    /// First path component under the scanned root, `""` for files sitting
    /// directly in it. The UI labels the empty case itself.
    pub group: String,
}

/// One subfolder's share of the hits, largest first.
#[derive(Debug, Clone, Serialize)]
pub struct GroupBytes {
    pub label: String,
    pub bytes: u64,
    pub count: u32,
}

/// A folder in the size tree. `bytes` counts everything below it (all files, not
/// only hits) so the numbers answer "what is inside this folder", not "how much
/// of it happened to be big". `direct_*` is what sits immediately in the folder;
/// `children` is already pruned, so the UI can show the leftover as one row.
#[derive(Debug, Clone, Serialize)]
pub struct DirNode {
    pub path: String,
    pub label: String,
    /// 1 = a folder directly under a scanned root.
    pub depth: u32,
    pub bytes: u64,
    pub files: u64,
    pub direct_bytes: u64,
    pub direct_files: u64,
    /// How much of `bytes` is above the threshold — i.e. what the user can act on
    /// right here. A folder can be huge and still have nothing worth deleting.
    pub hit_bytes: u64,
    pub hit_count: u64,
    pub children: Vec<DirNode>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LargeFilesResult {
    pub roots: Vec<String>,
    pub threshold_bytes: u64,
    /// 0 means "any age".
    pub older_days: u32,
    pub scanned_files: u64,
    pub matched: u64,
    pub bytes: u64,
    /// Directories we were not allowed to read.
    pub denied: u32,
    pub stop_reason: StopReason,
    pub elapsed_ms: u64,
    /// True when hits exist beyond what `entries` carries.
    pub truncated: bool,
    pub groups: Vec<GroupBytes>,
    pub entries: Vec<LargeFile>,
    /// Size tree of every scanned file, so "124 GB of Users" can be opened up
    /// instead of guessed at.
    pub tree: Vec<DirNode>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct ScanProgress {
    pub scanned: u64,
    pub matched: u64,
    pub bytes: u64,
    pub current: String,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScanStatus {
    pub running: bool,
    pub roots: Vec<String>,
    pub progress: ScanProgress,
    pub finished: bool,
    pub stop_reason: StopReason,
    /// The last finished answer, so leaving the page and coming back does not
    /// throw away a scan the user just waited 30 seconds for.
    pub result: Option<LargeFilesResult>,
}

/// A pickable scan root: a drive letter or one of the user's folders.
#[derive(Debug, Clone, Serialize)]
pub struct RootEntry {
    pub path: String,
    pub label: String,
    /// `drive` or `folder` — the view shows the two differently.
    pub kind: String,
}

/// Shared between the scanner thread and every command.
pub struct LargeFilesState {
    result: Arc<Mutex<Option<LargeFilesResult>>>,
    progress: Arc<Mutex<ScanProgress>>,
    cancel: Arc<Mutex<Arc<AtomicBool>>>,
    running: Arc<AtomicBool>,
}

impl Default for LargeFilesState {
    fn default() -> Self {
        Self {
            result: Arc::new(Mutex::new(None)),
            progress: Arc::new(Mutex::new(ScanProgress::default())),
            cancel: Arc::new(Mutex::new(Arc::new(AtomicBool::new(false)))),
            running: Arc::new(AtomicBool::new(false)),
        }
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn modified_ms(meta: &fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Whole days since `modified_ms`. Unknown times report 0 rather than a huge
/// number: "we do not know" must not read as "ancient".
fn age_days(modified_ms: i64, now: i64) -> u32 {
    if modified_ms <= 0 || now <= modified_ms {
        return 0;
    }
    ((now - modified_ms) / DAY_MS) as u32
}

/// Does one file qualify? `older_days == 0` means any age.
fn qualifies(size: u64, modified_ms: i64, min_bytes: u64, older_days: u32, now: i64) -> bool {
    if size < min_bytes {
        return false;
    }
    if older_days == 0 {
        return true;
    }
    // An unknown timestamp cannot prove the file is old, so it does not pass an
    // age filter — the alternative would surface freshly written files as "old".
    modified_ms > 0 && age_days(modified_ms, now) >= older_days
}

/// First path component of `path` under `root`, `""` when it sits directly in
/// the root. Both come from the same walk, so a byte-prefix strip is enough and
/// avoids re-parsing on every hit.
fn group_of(root: &Path, path: &Path) -> String {
    let rel = match path.strip_prefix(root) {
        Ok(rel) => rel,
        Err(_) => return String::new(),
    };
    let mut parts = rel.components();
    match (parts.next(), parts.next()) {
        // A file in the root has exactly one component: itself.
        (Some(_), None) => String::new(),
        (Some(first), Some(_)) => first.as_os_str().to_string_lossy().to_string(),
        _ => String::new(),
    }
}

fn skip_dir(name: &str) -> bool {
    SKIP_NAMES.iter().any(|s| s.eq_ignore_ascii_case(name))
}

/// Shared with the cleanup plans: a folder the product must never walk into or
/// delete from, however the caller got there. Returns the offending name so the
/// caller can say which layer stopped it.
pub(crate) fn protected_dir_name(path: &Path) -> Option<String> {
    let mut walked = PathBuf::new();
    for component in path.components() {
        walked.push(component);
        let name = walked
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        if !name.is_empty() && skip_dir(&name) {
            return Some(name);
        }
    }
    None
}

/// True for a bare drive root such as `D:\` — a plan must never be pointed at a
/// whole volume, there is nothing to protect it from itself.
pub(crate) fn is_volume_root(path: &Path) -> bool {
    path.parent().is_none()
}

// --------------------------------------------------------------------- purge
//
// Scan tells you what is big; this is the part that lets you do something about
// it. Deletion here is irreversible on purpose: files go through `remove_file`,
// nothing goes through the recycle bin, and every path is re-checked against the
// same guards the scanner uses. A list of 100 hits from a disk-wide scan is
// exactly the list where one wrong row costs someone their work.

#[derive(Debug, Clone, Serialize)]
pub struct PurgeFailure {
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct PurgeReport {
    pub deleted: u32,
    pub freed_bytes: u64,
    /// Written as sentences the UI can show after a summary line: they are rare
    /// and each one needs its own reason, so they do not go through i18n keys.
    pub failed: Vec<PurgeFailure>,
}

/// One deletion permission check. Fails with a reason meant for the user.
fn purge_guard(path: &Path) -> Result<u64, String> {
    let text = path.to_string_lossy().to_string();
    if text.trim().is_empty() {
        return Err("路径为空".into());
    }
    if !path.is_absolute() {
        return Err("不是绝对路径".into());
    }
    // 盘符根、以及路径中任何一层系统目录都拒绝——扫描时跳过它们，删除时更不能碰。
    let mut walked = PathBuf::new();
    for component in path.components() {
        walked.push(component);
        let name = walked
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        if !name.is_empty() && skip_dir(&name) {
            return Err(format!("{name} 是系统目录，拒绝删除"));
        }
    }
    if let Some(name) = path.file_name().map(|n| n.to_string_lossy().to_string()) {
        if SKIP_FILES.iter().any(|s| name.eq_ignore_ascii_case(s)) {
            return Err(format!("{name} 由系统管理，拒绝删除"));
        }
    }

    let meta = fs::symlink_metadata(path).map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound => "文件已经不存在了".to_string(),
        _ => format!("读不到这个文件：{err}"),
    })?;
    if meta.file_type().is_symlink() {
        return Err("这是符号链接，拒绝删除".into());
    }
    if !meta.is_file() {
        return Err("只能删除文件，不能删除目录".into());
    }
    Ok(meta.len())
}

/// Delete the given files, one by one. Partial success is normal (a file can be
/// locked by another program), so the report keeps going and lists what failed.
pub fn purge(paths: &[String]) -> PurgeReport {
    let mut report = PurgeReport::default();
    for raw in paths {
        let path = Path::new(raw.trim());
        let size = match purge_guard(path) {
            Ok(size) => size,
            Err(reason) => {
                report.failed.push(PurgeFailure {
                    path: raw.clone(),
                    reason,
                });
                continue;
            }
        };
        match fs::remove_file(path) {
            Ok(()) => {
                report.deleted += 1;
                report.freed_bytes = report.freed_bytes.saturating_add(size);
            }
            Err(err) => report.failed.push(PurgeFailure {
                path: raw.clone(),
                reason: format!("删除失败：{err}"),
            }),
        }
    }
    report
}

/// Where the file sits, for the shell to select it. Read-only: it opens Explorer
/// and nothing else.
pub fn reveal(path: &str) -> Result<(), String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("路径为空".into());
    }
    let target = Path::new(trimmed);
    if !target.exists() {
        return Err("文件已经不存在了".into());
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer.exe")
            .arg(format!("/select,{trimmed}"))
            .spawn()
            .map_err(|err| format!("打不开资源管理器：{err}"))?;
        return Ok(());
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err("当前系统不支持定位文件".into())
    }
}

/// Open a folder in Explorer. Read-only in spirit — the folder tree needs an exit
/// ("go look at it") just as much as the hit list does.
pub fn open_dir(path: &str) -> Result<(), String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("路径为空".into());
    }
    let target = Path::new(trimmed);
    match std::fs::metadata(target) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err("这不是一个文件夹".into()),
        Err(_) => return Err("文件夹已经不存在了".into()),
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer.exe")
            .arg(trimmed)
            .spawn()
            .map_err(|err| format!("打不开资源管理器：{err}"))?;
        return Ok(());
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err("当前系统不支持打开文件夹".into())
    }
}

/// One pass over `roots`. Heavy — callers must run this off the main thread.
///
/// `on_progress` is called at most every `PROGRESS_EVERY` while walking.
pub fn scan_roots(
    roots: Vec<PathBuf>,
    min_bytes: u64,
    older_days: u32,
    cancel: Arc<AtomicBool>,
    on_progress: impl Fn(ScanProgress),
) -> LargeFilesResult {
    let started = Instant::now();
    let now = now_ms();
    let mut entries: Vec<LargeFile> = Vec::new();
    let mut groups: HashMap<String, (u64, u32)> = HashMap::new();
    // 每个目录的累计体积（不含该目录自身的文件名）：扫描时就地累加到各层祖先，
    // 这样「Users 里有 124 GB」下面每一层都是全量数字，不是只统计命中项的残差。
    let mut tree_totals: HashMap<PathBuf, TreeTotal> = HashMap::new();
    let mut scanned: u64 = 0;
    let mut matched: u64 = 0;
    let mut bytes: u64 = 0;
    let mut denied: u32 = 0;
    let mut stop = StopReason::None;
    let mut last_progress = Instant::now();

    'outer: for root in &roots {
        let mut stack: Vec<PathBuf> = vec![root.clone()];
        while let Some(dir) = stack.pop() {
            if cancel.load(Ordering::SeqCst) {
                stop = StopReason::Cancelled;
                break 'outer;
            }
            if started.elapsed() >= TIME_BUDGET {
                stop = StopReason::Time;
                break 'outer;
            }
            let read = match fs::read_dir(&dir) {
                Ok(read) => read,
                Err(err) => {
                    // A folder that vanished mid-walk is not a permission problem; only real
                    // denials (ACL / in use) belong in the count the UI reports.
                    if err.kind() != std::io::ErrorKind::NotFound {
                        denied += 1;
                    }
                    continue;
                }
            };
            for item in read.flatten() {
                let path = item.path();
                // file_type()/metadata() reuse what read_dir already fetched from the OS,
                // so a walk of 30k files is one enumeration per folder, not one stat per file.
                let Ok(kind) = item.file_type() else {
                    continue;
                };
                if kind.is_symlink() {
                    continue;
                }
                if kind.is_dir() {
                    let name = item.file_name().to_string_lossy().to_string();
                    if !skip_dir(&name) {
                        stack.push(path);
                    }
                    continue;
                }
                if !kind.is_file() {
                    continue;
                }
                let name = item.file_name().to_string_lossy().to_string();
                if SKIP_FILES.iter().any(|s| name.eq_ignore_ascii_case(s)) {
                    continue;
                }
                let Ok(meta) = item.metadata() else {
                    continue;
                };

                scanned += 1;
                let size = meta.len();
                let modified = modified_ms(&meta);
                let hit = qualifies(size, modified, min_bytes, older_days, now);
                // 目录体积累加先做：不管这个文件够不够大，它都占着所在目录的空间。
                add_to_tree(&mut tree_totals, root, &path, size, hit);
                if hit {
                    let group = group_of(root, &path);
                    matched += 1;
                    bytes = bytes.saturating_add(size);
                    let slot = groups.entry(group.clone()).or_insert((0, 0));
                    slot.0 = slot.0.saturating_add(size);
                    slot.1 += 1;
                    entries.push(LargeFile {
                        name: item.file_name().to_string_lossy().to_string(),
                        path: path.to_string_lossy().to_string(),
                        size_bytes: size,
                        modified_ms: modified,
                        age_days: age_days(modified, now),
                        group,
                    });
                }

                if last_progress.elapsed() >= PROGRESS_EVERY {
                    last_progress = Instant::now();
                    on_progress(ScanProgress {
                        scanned,
                        matched,
                        bytes,
                        current: path.to_string_lossy().to_string(),
                        elapsed_ms: started.elapsed().as_millis() as u64,
                    });
                }
                if scanned >= MAX_FILES {
                    stop = StopReason::Files;
                    break 'outer;
                }
            }
        }
    }

    // Biggest first, path as the tie-break so the order is stable across runs.
    entries.sort_by(|a, b| {
        b.size_bytes
            .cmp(&a.size_bytes)
            .then_with(|| a.path.cmp(&b.path))
    });
    let truncated = entries.len() > MAX_ENTRIES;
    entries.truncate(MAX_ENTRIES);

    let mut group_rows: Vec<GroupBytes> = groups
        .into_iter()
        .map(|(label, (bytes, count))| GroupBytes {
            label,
            bytes,
            count,
        })
        .collect();
    group_rows.sort_by(|a, b| {
        b.bytes
            .cmp(&a.bytes)
            .then_with(|| a.label.cmp(&b.label))
    });
    group_rows.truncate(12);

    let tree = build_tree(&tree_totals, &roots);

    LargeFilesResult {
        roots: roots
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect(),
        threshold_bytes: min_bytes,
        older_days,
        scanned_files: scanned,
        matched,
        bytes,
        denied,
        stop_reason: stop,
        elapsed_ms: started.elapsed().as_millis() as u64,
        truncated,
        groups: group_rows,
        entries,
        tree,
    }
}

// ------------------------------------------------------------------ size tree

/// How deep the size tree goes. Five levels is "drive → user → folder → project
/// → build"; past that the answer is a file name, which the list above already
/// gives you.
const MAX_TREE_DEPTH: usize = 5;
/// Nodes kept after pruning. The tree exists to point at the few folders that
/// matter, not to mirror the filesystem.
const MAX_TREE_NODES: usize = 1500;

/// Running totals for one folder while the walk is going. `hit_*` tracks the part
/// that also passed the size/age threshold, so the tree can tell "big" from
/// "big and actionable" without a second pass.
#[derive(Debug, Clone, Copy, Default)]
struct TreeTotal {
    bytes: u64,
    files: u64,
    hit_bytes: u64,
    hit_files: u64,
}

impl TreeTotal {
    fn add(&mut self, size: u64, hit: bool) {
        self.bytes = self.bytes.saturating_add(size);
        self.files += 1;
        if hit {
            self.hit_bytes = self.hit_bytes.saturating_add(size);
            self.hit_files += 1;
        }
    }
}

/// Add one file's size to its root and to every folder between them, up to
/// `MAX_TREE_DEPTH`. The root is always credited — otherwise a drive holding only
/// top-level files would have no node at all.
fn add_to_tree(totals: &mut HashMap<PathBuf, TreeTotal>, root: &Path, file: &Path, size: u64, hit: bool) {
    let Ok(rel) = file.strip_prefix(root) else {
        return;
    };
    let slots = rel.components().count().saturating_sub(1);
    let mut walked = root.to_path_buf();
    for component in rel.components().take(slots.min(MAX_TREE_DEPTH)) {
        walked.push(component);
        totals.entry(walked.clone()).or_default().add(size, hit);
    }
    // Files sitting directly in the root still count for the root itself.
    totals.entry(root.to_path_buf()).or_default().add(size, hit);
}

/// Turn the flat totals into nested nodes, then drop the tail that would only
/// clutter the view. Parents keep their true totals; the pruned part shows up in
fn build_tree(totals: &HashMap<PathBuf, TreeTotal>, roots: &[PathBuf]) -> Vec<DirNode> {
    if totals.is_empty() {
        return Vec::new();
    }
    let total_bytes: u64 = roots
        .iter()
        .filter_map(|root| totals.get(root))
        .map(|slot| slot.bytes)
        .sum();
    // Prune so the biggest few hundred folders survive: below 1/500 of everything
    // scanned, a folder cannot be the answer to "what is eating my disk", and
    // there can be tens of thousands of them.
    let floor = (total_bytes / 500).max(64 * 1024 * 1024);

    // path -> (totals, depth under its root, parent). A root itself is depth 0.
    let mut by_path: HashMap<PathBuf, (TreeTotal, u32, PathBuf)> = HashMap::new();
    for (path, slot) in totals {
        let Some(root) = roots.iter().find(|root| path.starts_with(root)) else {
            continue;
        };
        let rel = match path.strip_prefix(root) {
            Ok(rel) => rel,
            Err(_) => continue,
        };
        let count = rel.components().count() as u32;
        let mut parent = root.clone();
        for component in rel.components().take(count.saturating_sub(1) as usize) {
            parent.push(component);
        }
        by_path.insert(
            path.clone(),
            (*slot, count.min(MAX_TREE_DEPTH as u32), parent),
        );
    }

    let mut children: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
    for (path, (_, _, parent)) in &by_path {
        // 根节点的父目录算出来就是它自己，别把它挂成自己的子节点。
        if parent != path && !parent.as_os_str().is_empty() && by_path.contains_key(parent) {
            children.entry(parent.clone()).or_default().push(path.clone());
        }
    }

    fn label_of(path: &Path) -> String {
        path.file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| path.to_string_lossy().to_string())
    }

    fn build_node(
        path: &Path,
        by_path: &HashMap<PathBuf, (TreeTotal, u32, PathBuf)>,
        children: &HashMap<PathBuf, Vec<PathBuf>>,
        floor: u64,
        budget: &mut usize,
    ) -> DirNode {
        let (slot, depth, _) = by_path[path];
        let mut list: Vec<DirNode> = Vec::new();
        let mut child_bytes = 0u64;
        let mut child_files = 0u64;
        let mut kids = children.get(path).cloned().unwrap_or_default();
        kids.sort_by(|a, b| by_path[b].0.bytes.cmp(&by_path[a].0.bytes).then_with(|| a.cmp(b)));
        for kid in kids {
            let (kid_slot, kid_depth, _) = by_path[&kid];
            child_bytes = child_bytes.saturating_add(kid_slot.bytes);
            child_files = child_files.saturating_add(kid_slot.files);
            // 根下一层永远保留：哪怕它很小，「这块盘里就这点东西」也是答案。
            if *budget > 0 && (kid_depth <= 1 || kid_slot.bytes >= floor) {
                *budget -= 1;
                list.push(build_node(&kid, by_path, children, floor, budget));
            }
        }
        DirNode {
            path: path.to_string_lossy().to_string(),
            label: label_of(path),
            depth,
            bytes: slot.bytes,
            files: slot.files,
            direct_bytes: slot.bytes.saturating_sub(child_bytes),
            direct_files: slot.files.saturating_sub(child_files),
            hit_bytes: slot.hit_bytes,
            hit_count: slot.hit_files,
            children: list,
        }
    }

    let mut top: Vec<DirNode> = Vec::new();
    let mut budget = MAX_TREE_NODES;
    for root in roots {
        let Some((slot, _, _)) = by_path.get(root) else {
            continue;
        };
        // 用户扫的就是这个根，再小也得给一个节点——把空结果报成「盘是空的」是本末倒置。
        if slot.bytes == 0 || budget == 0 {
            continue;
        }
        budget -= 1;
        top.push(build_node(root, &by_path, &children, floor, &mut budget));
    }
    top.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
    top
}

/// Fixed drives plus the user's personal folders, as pickable roots.
pub fn roots() -> Vec<RootEntry> {
    let mut out = Vec::new();
    if let Ok(home) = std::env::var("USERPROFILE") {
        let home = PathBuf::from(home);
        for sub in ["Desktop", "Documents", "Downloads", "Pictures", "Videos"] {
            let path = home.join(sub);
            if path.is_dir() {
                out.push(RootEntry {
                    path: path.to_string_lossy().to_string(),
                    label: sub.to_string(),
                    kind: "folder".into(),
                });
            }
        }
    }
    for letter in b'A'..=b'Z' {
        let ch = letter as char;
        let root = format!("{ch}:\\");
        let Ok(meta) = fs::metadata(&root) else {
            continue;
        };
        if meta.is_dir() {
            out.push(RootEntry {
                path: root,
                label: format!("{ch}:"),
                kind: "drive".into(),
            });
        }
    }
    out
}

// ------------------------------------------------------------------ commands

/// Start a scan over `roots`. Returns immediately; completion arrives as
/// `large-files:done`, live counters as `large-files:progress`.
#[tauri::command]
pub async fn large_files_scan(
    app: AppHandle,
    state: State<'_, LargeFilesState>,
    roots: Vec<String>,
    min_bytes: u64,
    older_days: u32,
) -> Result<(), String> {
    if state.running.swap(true, Ordering::SeqCst) {
        // A code, not a sentence: the view re-attaches instead of translating it.
        return Err("busy".into());
    }
    let paths: Vec<PathBuf> = roots.iter().map(PathBuf::from).collect();
    if paths.is_empty() || paths.iter().any(|p| !p.is_dir()) {
        state.running.store(false, Ordering::SeqCst);
        return Err("not_a_dir".into());
    }

    let flag = Arc::new(AtomicBool::new(false));
    {
        let mut guard = state.cancel.lock().map_err(|e| e.to_string())?;
        *guard = flag.clone();
    }
    {
        let mut progress = state.progress.lock().map_err(|e| e.to_string())?;
        *progress = ScanProgress::default();
    }
    {
        let mut result = state.result.lock().map_err(|e| e.to_string())?;
        *result = None;
    }

    let shared_result = state.result.clone();
    let shared_progress = state.progress.clone();
    let running = state.running.clone();
    let root_list = paths.clone();

    tauri::async_runtime::spawn_blocking(move || {
        let app_progress = app.clone();
        let progress_sink = shared_progress.clone();
        let out = scan_roots(root_list, min_bytes, older_days, flag, move |p| {
            if let Ok(mut guard) = progress_sink.lock() {
                *guard = p.clone();
            }
            let _ = app_progress.emit("large-files:progress", &p);
        });

        if let Ok(mut guard) = shared_progress.lock() {
            guard.scanned = out.scanned_files;
            guard.matched = out.matched;
            guard.bytes = out.bytes;
            guard.elapsed_ms = out.elapsed_ms;
        }
        if let Ok(mut guard) = shared_result.lock() {
            *guard = Some(out.clone());
        }
        running.store(false, Ordering::SeqCst);
        let _ = app.emit("large-files:done", &out);
    });

    Ok(())
}

/// Whatever the backend is doing right now, so a remounted view can re-attach.
#[tauri::command]
pub fn large_files_status(state: State<'_, LargeFilesState>) -> Result<ScanStatus, String> {
    let progress = state
        .progress
        .lock()
        .map_err(|e| e.to_string())?
        .clone();
    let guard = state.result.lock().map_err(|e| e.to_string())?;
    let (finished, stop, roots, last) = match guard.as_ref() {
        Some(result) => (
            true,
            result.stop_reason,
            result.roots.clone(),
            Some(result.clone()),
        ),
        None => (false, StopReason::None, Vec::new(), None),
    };
    Ok(ScanStatus {
        running: state.running.load(Ordering::SeqCst),
        roots,
        progress,
        finished,
        stop_reason: stop,
        result: last,
    })
}

#[tauri::command]
pub fn large_files_cancel(state: State<'_, LargeFilesState>) -> Result<(), String> {
    let guard = state.cancel.lock().map_err(|e| e.to_string())?;
    guard.store(true, Ordering::SeqCst);
    Ok(())
}

#[tauri::command]
pub fn large_files_roots() -> Vec<RootEntry> {
    roots()
}

/// Delete the selected hits, for real. Nothing is moved to the recycle bin and
/// nothing is renamed: after this returns the bytes are either free or the file
/// is listed under `failed` with the reason it survived.
#[tauri::command]
pub fn large_files_purge(app: AppHandle, paths: Vec<String>) -> Result<PurgeReport, String> {
    if paths.is_empty() {
        return Err("nothing_selected".into());
    }
    if paths.len() > MAX_ENTRIES {
        // The UI only ever selects from one result page, so this is a bad caller,
        // not a big clean-up.
        return Err("too_many".into());
    }
    let report = purge(&paths);
    // Every deletion leaves a line in the cleanup ledger: this is the only place
    // where files disappear without a plan behind them.
    if report.deleted > 0 {
        let note = format!("彻底删除 {} 个文件（未进回收站）", report.deleted);
        crate::modules::cleanup_log::record_one(
            &app,
            "large_files",
            report.freed_bytes as i64,
            true,
            &note,
        );
    }
    if !report.failed.is_empty() {
        let note = format!(
            "{} 个文件没删掉：{}",
            report.failed.len(),
            report.failed[0].reason
        );
        crate::modules::cleanup_log::record_one(&app, "large_files", 0, false, &note);
    }
    Ok(report)
}

/// Open Explorer with the file selected. Read-only.
#[tauri::command]
pub fn large_files_reveal(path: String) -> Result<(), String> {
    reveal(&path)
}

#[tauri::command]
pub fn large_files_open_dir(path: String) -> Result<(), String> {
    open_dir(&path)
}
#[cfg(test)]
mod tests {
    use super::*;

    fn ms_days_ago(days: i64) -> i64 {
        now_ms() - days * DAY_MS
    }

    #[test]
    fn age_is_whole_days_and_unknown_reports_zero() {
        assert_eq!(age_days(0, now_ms()), 0);
        assert_eq!(age_days(now_ms() + 5_000, now_ms()), 0);
        assert_eq!(age_days(ms_days_ago(10), now_ms()), 10);
    }

    #[test]
    fn zero_days_means_any_age() {
        let now = now_ms();
        assert!(qualifies(10, ms_days_ago(0), 10, 0, now));
        assert!(qualifies(10, 0, 10, 0, now));
    }

    #[test]
    fn an_age_filter_never_passes_an_unknown_timestamp() {
        let now = now_ms();
        assert!(!qualifies(10, 0, 10, 180, now));
        assert!(!qualifies(10, ms_days_ago(179), 10, 180, now));
        assert!(qualifies(10, ms_days_ago(180), 10, 180, now));
    }

    #[test]
    fn size_floor_is_inclusive() {
        let now = now_ms();
        assert!(!qualifies(99, ms_days_ago(1), 100, 0, now));
        assert!(qualifies(100, ms_days_ago(1), 100, 0, now));
    }

    #[test]
    fn group_is_the_first_folder_under_the_root() {
        let root = Path::new("D:\\");
        assert_eq!(group_of(root, Path::new("D:\\Users\\a\\b\\c.bin")), "Users");
        assert_eq!(group_of(root, Path::new("D:\\top.bin")), "");
        let folder = Path::new("C:\\Users\\t\\Downloads");
        assert_eq!(
            group_of(folder, Path::new("C:\\Users\\t\\Downloads\\x\\y.zip")),
            "x"
        );
        assert_eq!(group_of(folder, Path::new("C:\\Users\\t\\Downloads\\y.zip")), "");
    }

    #[test]
    fn system_directories_are_skipped() {
        assert!(skip_dir("Windows"));
        assert!(skip_dir("$RECYCLE.BIN"));
        assert!(skip_dir("Program Files (x86)"));
        assert!(!skip_dir("Users"));
    }

    // ------------------------------------------------------------- purge guards

    #[test]
    fn purge_refuses_system_paths_and_directories() {
        // A drive root is not a file and must never be a delete target.
        assert!(purge_guard(Path::new("D:\\")).is_err());
        // Anything inside a skipped system folder is off limits even if it exists.
        assert!(purge_guard(Path::new("C:\\Windows\\System32\\kernel32.dll")).is_err());
        assert!(purge_guard(Path::new(
            "C:\\Program Files\\Some App\\big.bin"
        ))
        .is_err());
        assert!(purge_guard(Path::new("D:\\$RECYCLE.BIN\\S-1-5-21\\x.bin")).is_err());
        // System-owned files are refused by name.
        assert!(purge_guard(Path::new("D:\\pagefile.sys")).is_err());
        // Relative paths never reach the filesystem.
        assert!(purge_guard(Path::new("some\\relative.bin")).is_err());
    }

    #[test]
    fn purge_deletes_files_and_reports_partial_failure() {
        let root = std::env::temp_dir().join(format!("dockio-lf-purge-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("mkdir");
        let keep_a = root.join("a.bin");
        let keep_b = root.join("b.bin");
        fs::write(&keep_a, vec![b'x'; 4096]).expect("write");
        fs::write(&keep_b, vec![b'x'; 1024]).expect("write");
        // A directory is a refusal, not a crash.
        let dir = root.join("folder");
        fs::create_dir_all(&dir).expect("mkdir folder");

        let report = purge(&[
            keep_a.to_string_lossy().to_string(),
            keep_b.to_string_lossy().to_string(),
            dir.to_string_lossy().to_string(),
            root.join("gone.bin").to_string_lossy().to_string(),
        ]);

        assert_eq!(report.deleted, 2);
        assert_eq!(report.freed_bytes, 5120);
        assert_eq!(report.failed.len(), 2);
        assert!(!keep_a.exists() && !keep_b.exists(), "files are really gone");
        assert!(dir.exists(), "a directory is never removed by a file purge");
        assert!(report
            .failed
            .iter()
            .any(|f| f.reason.contains("只能删除文件")));
        assert!(report
            .failed
            .iter()
            .any(|f| f.reason.contains("已经不存在")));

        // Running it twice: nothing left to delete, everything explains itself.
        let again = purge(&[keep_a.to_string_lossy().to_string()]);
        assert_eq!(again.deleted, 0);
        assert_eq!(again.freed_bytes, 0);
        assert_eq!(again.failed.len(), 1);

        let _ = fs::remove_dir_all(&root);
    }

    // ------------------------------------------------------------- size tree

    #[test]
    fn tree_covers_every_file_not_only_hits() {
        let root = std::env::temp_dir().join(format!("dockio-lf-tree-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("big").join("deep")).expect("mkdir");
        fs::create_dir_all(root.join("small").join("deeper")).expect("mkdir");
        fs::write(root.join("top.bin"), vec![b'a'; 1000]).expect("write");
        fs::write(root.join("big").join("x.bin"), vec![b'a'; 3000]).expect("write");
        fs::write(
            root.join("big").join("deep").join("y.bin"),
            vec![b'a'; 5000],
        )
        .expect("write");
        fs::write(
            root.join("small").join("deeper").join("z.bin"),
            vec![b'a'; 10],
        )
        .expect("write");

        // A threshold nothing can pass: the tree still has to describe the disk.
        let out = scan_roots(
            vec![root.clone()],
            1u64 << 40,
            0,
            Arc::new(AtomicBool::new(false)),
            |_| {},
        );
        assert_eq!(out.matched, 0);
        assert_eq!(out.tree.len(), 1, "one scanned root, one node");
        let node = &out.tree[0];
        assert_eq!(node.bytes, 9010, "counts every file below, hit or not");
        assert_eq!(node.files, 4);
        assert_eq!(node.hit_count, 0, "nothing reached the threshold");
        assert_eq!(node.hit_bytes, 0);
        assert_eq!(node.direct_bytes, 1000, "what sits right in the root");
        assert_eq!(node.depth, 0);
        assert_eq!(node.children.len(), 2, "depth 1 is always kept");
        assert_eq!(node.children[0].label, "big");
        assert_eq!(node.children[0].bytes, 8000);
        assert_eq!(node.children[0].direct_bytes, 3000);
        // Its own subfolder is below the pruning floor, so it becomes the gap
        // between 8000 and 3000 — the UI shows that gap instead of a fake zero.
        assert!(node.children[0].children.is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn tree_prunes_small_folders_but_keeps_big_branches() {
        const GB: u64 = 1024 * 1024 * 1024;
        let root = PathBuf::from("D:\\scan");
        let mut totals: HashMap<PathBuf, TreeTotal> = HashMap::new();
        totals.entry(root.clone()).or_default().add(40 * GB, false);
        totals.entry(root.join("Users")).or_default().add(30 * GB, false);
        totals
            .entry(root.join("Users").join("Videos"))
            .or_default()
            .add(25 * GB, false);
        totals
            .entry(root.join("Users").join("Notes"))
            .or_default()
            .add(1_000_000, false);
        totals.entry(root.join("Apps")).or_default().add(9 * GB, false);

        let tree = build_tree(&totals, &[root]);
        assert_eq!(tree.len(), 1);
        let top = &tree[0];
        assert_eq!(top.bytes, 40 * GB);
        assert_eq!(top.direct_bytes, 1 * GB, "1 GB sits straight in the root");
        assert_eq!(top.children.len(), 2);
        assert_eq!(top.children[0].label, "Users");
        assert_eq!(top.children[0].children.len(), 1, "25 GB branch survives");
        assert_eq!(top.children[0].children[0].label, "Videos");
        // 1 MB folder is dropped; the parent's gap still accounts for it.
        assert_eq!(
            top.children[0].bytes - top.children[0].children[0].bytes,
            5 * GB
        );
    }

    #[test]
    fn tree_depth_is_capped() {
        const GB: u64 = 1024 * 1024 * 1024;
        let root = PathBuf::from("D:\\scan");
        let mut deep = root.clone();
        for level in 1..=8 {
            deep.push(format!("l{level}"));
        }
        let mut totals: HashMap<PathBuf, TreeTotal> = HashMap::new();
        totals.entry(root.clone()).or_default().add(10 * GB, false);
        totals.entry(deep).or_default().add(10 * GB, true);

        // Walking this file must credit ancestors only up to MAX_TREE_DEPTH.
        let mut walked: HashMap<PathBuf, TreeTotal> = HashMap::new();
        add_to_tree(
            &mut walked,
            &root,
            Path::new(&root.join("a").join("b").join("c").join("d").join("e").join("f").join("g").join("file.bin")),
            1,
            true,
        );
        // Root + at most MAX_TREE_DEPTH folders below it, however deep the file sits.
        assert_eq!(
            walked.len(),
            MAX_TREE_DEPTH + 1,
            "no unbounded ancestor chain"
        );
        assert!(walked.contains_key(&root), "the root is always credited");
        assert!(walked.contains_key(&root.join("a")));
        assert!(
            !walked.contains_key(&root.join("a").join("b").join("c").join("d").join("e").join("f")),
            "depth beyond the cap must not be credited"
        );
        let _ = build_tree(&totals, &[root]);
    }

    #[test]
    fn tree_separates_hits_from_bulk() {
        // A folder can be huge and still hold nothing worth deleting. The tree has
        // to say both numbers, otherwise "Trae-CN 92 GB" reads as "92 GB to delete".
        let root = std::env::temp_dir().join(format!("dockio-lf-hit-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("bulk").join("chunks")).expect("mkdir");
        fs::create_dir_all(root.join("keep")).expect("mkdir");
        for index in 0..4 {
            fs::write(root.join("bulk").join(format!("c{index}.bin")), vec![b'a'; 3000])
                .expect("write");
        }
        fs::write(root.join("bulk").join("chunks").join("one.bin"), vec![b'a'; 3000])
            .expect("write");
        fs::write(root.join("keep").join("note.txt"), vec![b'a'; 100]).expect("write");

        // Threshold 2.5 KB with no age floor: the four c*.bin and one.bin count,
        // the 100-byte note does not.
        let out = scan_roots(
            vec![root.clone()],
            2500,
            0,
            Arc::new(AtomicBool::new(false)),
            |_| {},
        );
        assert_eq!(out.matched, 5, "four chunks files plus the nested one");
        let top = &out.tree[0];
        assert_eq!(top.files, 6);
        assert_eq!(top.hit_count, 5);
        assert_eq!(top.hit_bytes, 15_000, "5 files × 3000 bytes");

        let bulk = top
            .children
            .iter()
            .find(|node| node.label == "bulk")
            .expect("bulk folder");
        assert_eq!(bulk.files, 5, "everything below, hits or not");
        assert_eq!(bulk.hit_count, 5);
        let keep = top
            .children
            .iter()
            .find(|node| node.label == "keep")
            .expect("keep folder");
        assert_eq!(keep.files, 1);
        assert_eq!(keep.hit_count, 0, "a note below the threshold is not a hit");
        assert_eq!(keep.hit_bytes, 0);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn open_dir_refuses_files_and_missing_paths() {
        let root = std::env::temp_dir().join(format!("dockio-lf-open-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("mkdir");
        let file = root.join("plain.txt");
        fs::write(&file, b"x").expect("write");

        assert_eq!(open_dir("").unwrap_err(), "路径为空");
        assert_eq!(
            open_dir(&root.join("gone").to_string_lossy()).unwrap_err(),
            "文件夹已经不存在了"
        );
        // 不真的去开资源管理器：这里只承诺「不是目录就拒」。
        assert_eq!(
            open_dir(&file.to_string_lossy()).unwrap_err(),
            "这不是一个文件夹"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn pagefile_style_system_files_never_show_up() {
        // On a whole-drive scan pagefile.sys is always the largest hit and always
        // unactionable, so it must not reach the list.
        let root = std::env::temp_dir().join(format!("dockio-lf-sys-{}", std::process::id()));
        fs::create_dir_all(&root).expect("mkdir");
        fs::write(root.join("pagefile.sys"), vec![b'a'; 4096]).expect("write");
        fs::write(root.join("PAGEFILE.SYS"), vec![b'a'; 4096]).expect("write");
        fs::write(root.join("hiberfil.sys"), vec![b'a'; 4096]).expect("write");
        fs::write(root.join("real.iso"), vec![b'a'; 4096]).expect("write");

        let out = scan_roots(
            vec![root.clone()],
            1024,
            0,
            Arc::new(AtomicBool::new(false)),
            |_| {},
        );
        assert_eq!(out.matched, 1, "only the file the user can act on counts");
        assert_eq!(out.entries[0].name, "real.iso");
        assert_eq!(out.scanned_files, 1, "skipped files are not even counted");

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn walk_respects_the_size_floor_and_sorts_desc() {
        let root = std::env::temp_dir().join(format!("dockio-lf-{}", std::process::id()));
        let inner = root.join("sub");
        fs::create_dir_all(&inner).expect("mkdir");
        fs::write(root.join("small.txt"), vec![b'a'; 10]).expect("write");
        fs::write(inner.join("big.bin"), vec![b'a'; 2048]).expect("write");

        let out = scan_roots(
            vec![root.clone()],
            1024,
            0,
            Arc::new(AtomicBool::new(false)),
            |_| {},
        );
        assert_eq!(out.matched, 1);
        assert_eq!(out.entries.len(), 1);
        assert_eq!(out.entries[0].name, "big.bin");
        assert_eq!(out.entries[0].group, "sub");
        assert_eq!(out.groups[0].label, "sub");
        assert!(!out.truncated);
        assert_eq!(out.stop_reason, StopReason::None);
        // Unreadable/absent roots are counted, not fatal.
        let missing = scan_roots(
            vec![root.join("nope")],
            1024,
            0,
            Arc::new(AtomicBool::new(false)),
            |_| {},
        );
        assert_eq!(missing.matched, 0);
        assert_eq!(missing.denied, 0, "a missing root has no entries to deny");

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn cancel_stops_the_walk() {
        let out = scan_roots(
            vec![std::env::temp_dir()],
            0,
            0,
            Arc::new(AtomicBool::new(true)),
            |_| {},
        );
        assert_eq!(out.stop_reason, StopReason::Cancelled);
        assert_eq!(out.matched, 0);
    }

    #[test]
    fn empty_root_list_is_an_empty_answer() {
        let out = scan_roots(vec![], 0, 0, Arc::new(AtomicBool::new(false)), |_| {});
        assert_eq!(out.scanned_files, 0);
        assert!(out.entries.is_empty());
        assert_eq!(out.stop_reason, StopReason::None);
    }

    /// Reads files the way the view asks for them, against this machine.
    /// `DOCKIO_LF_ROOT` + `DOCKIO_LF_MIN_MB` + `DOCKIO_LF_DAYS` point it at another drive/threshold.
    #[test]
    #[ignore]
    fn probe_real_large_files() {
        let target = std::env::var("DOCKIO_LF_ROOT")
            .or_else(|_| std::env::var("USERPROFILE"))
            .unwrap_or_default();
        let min_mb: u64 = std::env::var("DOCKIO_LF_MIN_MB")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(256);
        let days: u32 = std::env::var("DOCKIO_LF_DAYS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(180);
        let root = PathBuf::from(&target);
        let out = scan_roots(
            vec![root],
            min_mb * 1024 * 1024,
            days,
            Arc::new(AtomicBool::new(false)),
            |_| {},
        );
        println!(
            "根 {} 门槛 {}MB 年龄 {} 天 → 扫描 {} 个 / 命中 {} 个 / {} 字节 / 读取被拒 {} / 停止 {:?} / {} ms",
            out.roots.join(","),
            min_mb,
            days,
            out.scanned_files,
            out.matched,
            out.bytes,
            out.denied,
            out.stop_reason,
            out.elapsed_ms
        );
        println!("截断 {}", out.truncated);
        for group in &out.groups {
            println!("分组 {} {} 字节 {}", group.label, group.bytes, group.count);
        }
        for entry in out.entries.iter().take(10) {
            println!(
                "  {} {} 字节 {} 天 {}",
                entry.path, entry.size_bytes, entry.age_days, entry.group
            );
        }

        fn count(nodes: &[DirNode]) -> usize {
            nodes.iter().map(|n| 1 + count(&n.children)).sum()
        }
        fn show(nodes: &[DirNode], indent: usize) {
            for node in nodes {
                println!(
                    "{}{} {} 字节 {} 个（直属 {} 字节 {} 个；命中 {} 个 {} 字节）",
                    "  ".repeat(indent),
                    node.label,
                    node.bytes,
                    node.files,
                    node.direct_bytes,
                    node.direct_files,
                    node.hit_count,
                    node.hit_bytes
                );
                show(&node.children, indent + 1);
            }
        }
        println!("树节点 {} 个，顶层 {} 个", count(&out.tree), out.tree.len());
        let tree_bytes: u64 = out.tree.iter().map(|n| n.bytes).sum();
        println!(
            "树合计 {} 字节（命中合计 {} 字节，全盘文件应远大于命中）",
            tree_bytes, out.bytes
        );
        show(&out.tree, 0);
    }
}
