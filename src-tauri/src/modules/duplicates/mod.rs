// Duplicate file finder: two-pass, read-only. First walk the personal folders
// and bucket files by size; only files whose size appears more than once are
// hashed with SHA-256, then grouped again by digest. Size-only matches are not
// reported as duplicates, so same-size-but-different-content files stay out.
// Nothing is deleted or moved.

use crate::modules::file_hash;
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

/// Hard cap on files visited, so an oversized tree cannot run forever.
const MAX_SCANNED_FILES: u64 = 50_000;
/// Largest number of duplicate groups surfaced to the UI.
const MAX_GROUPS: usize = 100;
/// Largest number of paths listed per duplicate group.
const MAX_FILES_PER_GROUP: usize = 20;

#[derive(Debug, Clone, Serialize)]
pub struct DuplicateEntry {
    pub name: String,
    pub path: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct DuplicateGroup {
    pub hash: String,
    pub size_bytes: u64,
    pub entries: Vec<DuplicateEntry>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DuplicatesResult {
    pub threshold_bytes: u64,
    pub scanned_files: u64,
    pub groups: Vec<DuplicateGroup>,
}

struct Candidate {
    name: String,
    path: PathBuf,
    size: u64,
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

/// Find duplicate files above `threshold_bytes`. Heavy: callers must run this
/// on a blocking thread.
pub fn find(threshold_bytes: u64) -> DuplicatesResult {
    // Pass 1: collect candidates and bucket them by size.
    let mut by_size: HashMap<u64, Vec<Candidate>> = HashMap::new();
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
            let size = meta.len();
            if size >= threshold_bytes {
                by_size.entry(size).or_default().push(Candidate {
                    name: item.file_name().to_string_lossy().to_string(),
                    path,
                    size,
                });
            }
            if scanned >= MAX_SCANNED_FILES {
                break;
            }
        }
    }

    // Pass 2: hash only size buckets with more than one file, then re-group by
    // (size, digest). A digest match on equal size means identical content.
    let mut by_digest: HashMap<(u64, String), Vec<Candidate>> = HashMap::new();
    for candidates in by_size.into_values().filter(|v| v.len() > 1) {
        for c in candidates {
            let Some(hash) = file_hash::sha256_hex(&c.path) else {
                continue;
            };
            by_digest.entry((c.size, hash)).or_default().push(c);
        }
    }

    let mut groups: Vec<DuplicateGroup> = Vec::new();
    for ((size, hash), mut entries) in by_digest {
        if entries.len() < 2 {
            continue;
        }
        entries.truncate(MAX_FILES_PER_GROUP);
        groups.push(DuplicateGroup {
            hash,
            size_bytes: size,
            entries: entries
                .into_iter()
                .map(|c| DuplicateEntry {
                    name: c.name,
                    path: c.path.to_string_lossy().to_string(),
                    size_bytes: c.size,
                })
                .collect(),
        });
    }

    // Largest reclaimable space first: size times the extra copies.
    groups.sort_by(|a, b| {
        let a_extra = a.size_bytes * (a.entries.len() as u64 - 1);
        let b_extra = b.size_bytes * (b.entries.len() as u64 - 1);
        b_extra.cmp(&a_extra)
    });
    groups.truncate(MAX_GROUPS);

    DuplicatesResult {
        threshold_bytes,
        scanned_files: scanned,
        groups,
    }
}
