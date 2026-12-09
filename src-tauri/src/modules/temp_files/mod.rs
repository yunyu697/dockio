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

use serde::Serialize;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Instant, SystemTime};

/// Top-level entries kept for the UI breakdown.
const MAX_ENTRIES: usize = 20;

#[derive(Debug, Clone, Serialize)]
pub struct TempEntry {
    pub name: String,
    pub size_bytes: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TempFilesInfo {
    pub size_bytes: i64,
    pub file_count: i64,
    pub entries: Vec<TempEntry>,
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
}

impl Default for TempCleanupResult {
    fn default() -> Self {
        Self {
            freed_bytes: 0,
            removed_count: 0,
            locked_count: 0,
            skipped_age: 0,
            skipped_other: 0,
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

fn scan_all() -> TempFilesInfo {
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
    }
}

/// Return the cached snapshot without walking the disk. `None` until the first
/// background refresh completes.
pub fn cached() -> Option<TempFilesInfo> {
    CACHE
        .lock()
        .ok()
        .and_then(|c| c.as_ref().map(|(_, info)| info.clone()))
}

/// Re-scan the temp directories and store the result in the cache. Heavy:
/// callers must run this on a blocking thread.
pub fn refresh() -> TempFilesInfo {
    let info = scan_all();
    if let Ok(mut cache) = CACHE.lock() {
        *cache = Some((Instant::now(), info.clone()));
    }
    info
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

/// Recursively remove eligible files under one directory, then prune empty
/// subdirectories best-effort. The root directory itself is never removed.
fn clean_dir(dir: &PathBuf, result: &mut TempCleanupResult) {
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

        let len = meta.len() as i64;
        match fs::remove_file(&path) {
            Ok(_) => {
                result.freed_bytes += len;
                result.removed_count += 1;
            }
            Err(_) => result.locked_count += 1,
        }
    }

    for sub in sub_dirs {
        clean_dir(&sub, result);
        // Only succeeds when the directory is now empty; ignore otherwise.
        let _ = fs::remove_dir(&sub);
    }
}

/// Safely clear eligible files under the temp directories, then refresh the
/// cached snapshot. Heavy: callers must run this on a blocking thread.
pub fn cleanup() -> TempCleanupResult {
    let mut result = TempCleanupResult::default();

    if let Some(user) = user_temp() {
        clean_dir(&user, &mut result);
    }
    clean_dir(&windows_temp(), &mut result);

    refresh();
    result
}
