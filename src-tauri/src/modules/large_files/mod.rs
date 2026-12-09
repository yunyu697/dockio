// Large file scan: walk the user's common personal folders and list files at
// or above a size threshold. Read-only — files are only stat'ed, never opened
// for writing or removed. Symlinks are skipped to avoid loops, inaccessible
// entries are ignored, and a hard file-count cap keeps the walk bounded.

use serde::Serialize;
use std::fs;
use std::path::PathBuf;
use std::time::SystemTime;

/// Largest number of qualifying files surfaced to the UI.
const MAX_ENTRIES: usize = 200;
/// Hard cap on files visited, so an oversized tree cannot run forever.
const MAX_SCANNED_FILES: u64 = 50_000;

#[derive(Debug, Clone, Serialize)]
pub struct LargeFile {
    pub name: String,
    pub path: String,
    pub size_bytes: u64,
    /// Last-modified time as epoch milliseconds; 0 when unknown.
    pub modified_ms: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct LargeFilesResult {
    pub threshold_bytes: u64,
    pub scanned_files: u64,
    pub entries: Vec<LargeFile>,
}

fn modified_ms(meta: &fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Standard personal folders under the user profile; missing ones are dropped.
fn personal_roots() -> Vec<PathBuf> {
    let home = match std::env::var("USERPROFILE") {
        Ok(h) => PathBuf::from(h),
        Err(_) => return Vec::new(),
    };
    ["Desktop", "Documents", "Downloads", "Pictures", "Videos"]
        .iter()
        .map(|sub| home.join(sub))
        .filter(|p| p.is_dir())
        .collect()
}

/// Walk the personal folders and collect files at or above `threshold_bytes`.
/// Heavy: callers must run this on a blocking thread.
pub fn scan(threshold_bytes: u64) -> LargeFilesResult {
    let mut entries: Vec<LargeFile> = Vec::new();
    let mut scanned: u64 = 0;
    let mut stack: Vec<PathBuf> = personal_roots();

    while let Some(dir) = stack.pop() {
        if scanned >= MAX_SCANNED_FILES {
            break;
        }
        let Ok(read) = fs::read_dir(&dir) else {
            continue;
        };
        for item in read.flatten() {
            let path = item.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                stack.push(path);
                continue;
            }
            if !meta.is_file() {
                continue;
            }

            scanned += 1;
            let len = meta.len();
            if len >= threshold_bytes {
                entries.push(LargeFile {
                    name: item.file_name().to_string_lossy().to_string(),
                    path: path.to_string_lossy().to_string(),
                    size_bytes: len,
                    modified_ms: modified_ms(&meta),
                });
            }
            if scanned >= MAX_SCANNED_FILES {
                break;
            }
        }
    }

    entries.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
    entries.truncate(MAX_ENTRIES);

    LargeFilesResult {
        threshold_bytes,
        scanned_files: scanned,
        entries,
    }
}
