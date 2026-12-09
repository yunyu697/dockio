// F-03: Thumbnail / icon cache scan and controlled cleanup.
//
// Targets %LocalAppData%\Microsoft\Windows\Explorer\thumbcache_*.db and
// iconcache_*.db. Scan is read-only. Cleanup removes unlocked database
// files; files still held by explorer.exe are reported as locked and left
// in place. Releasing locked handles by restarting explorer is kept as a
// later, explicit option (it flashes the taskbar and desktop).

use serde::Serialize;
use std::fs;
use std::path::PathBuf;
use thiserror::Error;

/// One cached database file.
#[derive(Debug, Clone, Serialize)]
pub struct CacheEntry {
    pub name: String,
    pub size_bytes: i64,
}

/// Aggregated cache snapshot returned to the frontend.
#[derive(Debug, Clone, Serialize)]
pub struct ThumbnailCacheInfo {
    pub file_count: usize,
    pub size_bytes: i64,
    pub entries: Vec<CacheEntry>,
}

/// Outcome of a cleanup pass.
#[derive(Debug, Clone, Serialize)]
pub struct CleanupResult {
    pub freed_bytes: i64,
    pub removed_count: usize,
    pub locked_names: Vec<String>,
}

#[derive(Debug, Error)]
pub enum ThumbnailCacheError {
    #[error("LOCALAPPDATA unavailable: {0}")]
    Env(String),
    #[error("failed to read cache directory: {0}")]
    Io(String),
}

fn explorer_dir() -> Result<PathBuf, ThumbnailCacheError> {
    let local = std::env::var("LOCALAPPDATA")
        .map_err(|e| ThumbnailCacheError::Env(e.to_string()))?;
    Ok(PathBuf::from(local)
        .join("Microsoft")
        .join("Windows")
        .join("Explorer"))
}

fn is_target(name: &str) -> bool {
    name.ends_with(".db")
        && (name.starts_with("thumbcache_") || name.starts_with("iconcache_"))
}

/// Read-only scan of thumbnail / icon cache databases.
pub fn scan() -> Result<ThumbnailCacheInfo, ThumbnailCacheError> {
    let dir = explorer_dir()?;
    let mut entries = Vec::new();
    let mut size_bytes: i64 = 0;

    let read = fs::read_dir(&dir).map_err(|e| ThumbnailCacheError::Io(e.to_string()))?;
    for item in read.flatten() {
        let path = item.path();
        let name = item.file_name().to_string_lossy().to_string();
        if !is_target(&name) {
            continue;
        }
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        let len = meta.len() as i64;
        size_bytes += len;
        entries.push(CacheEntry { name, size_bytes: len });
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name));

    Ok(ThumbnailCacheInfo {
        file_count: entries.len(),
        size_bytes,
        entries,
    })
}

/// Delete unlocked cache databases. Locked files are skipped and reported;
/// the caller (UI / scheduler) decides whether to escalate to an
/// explorer-restart pass.
pub fn cleanup() -> Result<CleanupResult, ThumbnailCacheError> {
    let info = scan()?;
    let dir = explorer_dir()?;

    let mut freed_bytes: i64 = 0;
    let mut removed_count = 0;
    let mut locked_names = Vec::new();

    for entry in &info.entries {
        let path = dir.join(&entry.name);
        match fs::remove_file(&path) {
            Ok(_) => {
                freed_bytes += entry.size_bytes;
                removed_count += 1;
            }
            Err(_) => locked_names.push(entry.name.clone()),
        }
    }

    Ok(CleanupResult {
        freed_bytes,
        removed_count,
        locked_names,
    })
}
