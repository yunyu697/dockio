// File hash verification: stream a file through SHA-256 without loading it
// whole into memory. Read-only — the file is never modified. Paths are entered
// by the user (a native file-picker plugin is not bundled), so every read
// failure is surfaced as a structured result instead of a panic.

use serde::Serialize;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Read;
use std::path::Path;

/// Outcome of hashing one file.
#[derive(Debug, Clone, Serialize)]
pub struct FileHashResult {
    /// Path as entered by the user.
    pub path: String,
    /// Algorithm used (`sha256`).
    pub algorithm: String,
    /// Lowercase hex digest; empty when `ok` is false.
    pub hash: String,
    /// File size in bytes, when metadata was readable.
    pub size_bytes: u64,
    /// Whether the file was hashed successfully.
    pub ok: bool,
    /// Human-readable error when not ok; empty on success.
    pub error: String,
}

fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{:02x}", b));
    }
    out
}

/// Stream a file through SHA-256 and return the lowercase hex digest.
/// Returns `None` when the file cannot be opened or read. Shared by other
/// modules that need content hashes without a full `FileHashResult`.
pub fn sha256_hex(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Some(to_hex(&hasher.finalize()))
}

/// Stream-hash a file. Unsupported algorithms and any I/O failure are captured
/// in the returned structure rather than propagated as an Err.
pub fn compute(raw_path: &str, algorithm: &str) -> FileHashResult {
    let path = raw_path.trim().to_string();
    let algorithm = algorithm.trim().to_lowercase();

    if algorithm != "sha256" {
        return FileHashResult {
            path,
            algorithm,
            hash: String::new(),
            size_bytes: 0,
            ok: false,
            error: "unsupported algorithm".into(),
        };
    }
    if path.is_empty() {
        return FileHashResult {
            path,
            algorithm: algorithm.clone(),
            hash: String::new(),
            size_bytes: 0,
            ok: false,
            error: "path is empty".into(),
        };
    }

    let entry = FileHashResult {
        path: path.clone(),
        algorithm: algorithm.clone(),
        hash: String::new(),
        size_bytes: 0,
        ok: false,
        error: String::new(),
    };

    let p = Path::new(&path);
    let meta = match std::fs::metadata(p) {
        Ok(m) => m,
        Err(e) => {
            return FileHashResult {
                error: e.to_string(),
                ..entry
            };
        }
    };
    if meta.is_dir() {
        return FileHashResult {
            error: "path is a directory".into(),
            ..entry
        };
    }

    let mut file = match File::open(p) {
        Ok(f) => f,
        Err(e) => {
            return FileHashResult {
                error: e.to_string(),
                ..entry
            };
        }
    };

    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => hasher.update(&buf[..n]),
            Err(e) => {
                return FileHashResult {
                    error: e.to_string(),
                    ..entry
                };
            }
        }
    }

    let digest = hasher.finalize();
    FileHashResult {
        size_bytes: meta.len(),
        hash: to_hex(&digest),
        ok: true,
        ..entry
    }
}
