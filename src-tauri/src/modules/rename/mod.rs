// Batch rename. `list_dir` lists a folder's direct children for the dry-run
// preview; `apply` performs the safe subset of planned renames.
//
// Safety model: only plans the front-end marked `ok` are sent in. The backend
// re-validates each item before touching disk: the source must exist, the
// target must not already exist (Windows `fs::rename` does not overwrite, and
// we reject the case up front), and source/target live in the same folder.
// Conflicting or unchanged entries are never sent here. Nothing is deleted or
// moved across folders.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize)]
pub struct RenameEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size_bytes: u64,
}

/// One planned rename, produced by the front-end preview for an `ok` item.
#[derive(Debug, Clone, Deserialize)]
pub struct RenamePlan {
    pub old_path: String,
    pub new_name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RenameFailure {
    pub old_name: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RenameOutcome {
    pub renamed: u32,
    pub skipped: u32,
    pub failures: Vec<RenameFailure>,
}

/// List the direct children of a directory. Symlinks are skipped; inaccessible
/// entries are ignored. Read-only.
pub fn list_dir(dir: &str) -> Result<Vec<RenameEntry>, String> {
    let p = Path::new(dir.trim());
    if !p.is_dir() {
        return Err("not a directory".into());
    }

    let read = fs::read_dir(p).map_err(|e| e.to_string())?;
    let mut entries = Vec::new();
    for item in read.flatten() {
        let path = item.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        entries.push(RenameEntry {
            name: item.file_name().to_string_lossy().to_string(),
            path: path.to_string_lossy().to_string(),
            is_dir: meta.is_dir(),
            size_bytes: if meta.is_file() { meta.len() } else { 0 },
        });
    }

    entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(entries)
}

/// Apply the planned renames. Each item is independently validated; a failed
/// item is recorded in `failures` and does not abort the rest of the batch.
pub fn apply(plans: &[RenamePlan]) -> Result<RenameOutcome, String> {
    let mut renamed = 0u32;
    let mut skipped = 0u32;
    let mut failures = Vec::new();

    for plan in plans {
        let old = Path::new(&plan.old_path);
        let Some(parent) = old.parent() else {
            skipped += 1;
            failures.push(RenameFailure {
                old_name: plan.old_path.clone(),
                reason: "no parent directory".into(),
            });
            continue;
        };
        let new_name = plan.new_name.trim();
        if new_name.is_empty() || new_name.contains(['\\', '/']) {
            skipped += 1;
            failures.push(RenameFailure {
                old_name: old.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                reason: "invalid target name".into(),
            });
            continue;
        }
        let new_path = parent.join(new_name);

        if !old.exists() {
            skipped += 1;
            failures.push(RenameFailure {
                old_name: old.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                reason: "source no longer exists".into(),
            });
            continue;
        }
        if new_path.exists() {
            skipped += 1;
            failures.push(RenameFailure {
                old_name: old.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                reason: "target already exists; not overwritten".into(),
            });
            continue;
        }

        match fs::rename(old, &new_path) {
            Ok(_) => renamed += 1,
            Err(e) => {
                skipped += 1;
                failures.push(RenameFailure {
                    old_name: old.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                    reason: e.to_string(),
                });
            }
        }
    }

    Ok(RenameOutcome { renamed, skipped, failures })
}
