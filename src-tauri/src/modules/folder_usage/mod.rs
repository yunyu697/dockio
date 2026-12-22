//! 一个目录到底占多大。
//!
//! 规则引擎要回答「某个目录是不是超过 5 GB 了」。已有的两条路都不合适：
//! `large_files` 是全盘扫描（60 秒预算、为了排行），`cleanup_plan::collect_old_files`
//! 只数够老的文件（不回答总量）。所以这里留一条最小的量尺：只累加文件长度，
//! 不记路径、不排序，带文件数与时间双预算。
//!
//! 两个预算不是保守，是必需的：这条量尺跑在后台调度线程里，用户可能把
//! `C:\Users` 整个点进来，不能让它把一轮巡检拖成几分钟。

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// 单个目录一次最多看这么多文件，够判断量级了。
pub const MAX_FILES: u64 = 200_000;
/// 单次测量的时间预算。到点就返回已看到的量，并标记 `truncated`。
pub const TIME_BUDGET: Duration = Duration::from_secs(20);
/// 缓存有效期：调度轮询是 5 分钟一轮，30 分钟可以让同一个目录最多量两次。
pub const CACHE_TTL_SECS: u64 = 1800;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct FolderUsage {
    pub path: String,
    /// 目录里所有文件长度之和。
    pub bytes: u64,
    pub files: u64,
    /// 撞到文件数或时间预算，读数只是下限。
    pub truncated: bool,
    /// 读不了的子目录数（权限不足、被别的进程锁住）。有缺口但读数仍然可用：
    /// 真机 `%LOCALAPPDATA%\Temp` 就常年有一两个读不了，判成整体失败等于这条量尺废掉。
    #[serde(default)]
    pub denied: u32,
    /// 整体失败的原因（路径不存在、根本不是目录）。只有这种才算没量成。
    pub error: Option<String>,
}

impl FolderUsage {
    /// 拿不到读数时用这个占位：调用方据此「跳过」，而不是当成 0 字节。
    pub fn failed(path: &str, err: impl Into<String>) -> Self {
        Self {
            path: path.to_string(),
            bytes: 0,
            files: 0,
            truncated: false,
            denied: 0,
            error: Some(err.into()),
        }
    }

    pub fn ok(&self) -> bool {
        self.error.is_none()
    }
}

/// 量一个目录。不跟符号链接/联接点：跟着走会绕回上层目录，把整块盘算进来。
pub fn measure(path: &str) -> FolderUsage {
    measure_with(path, MAX_FILES, TIME_BUDGET)
}

/// 预算可传入的版本，测试才能用小预算验证「到点就停」。
pub fn measure_with(path: &str, max_files: u64, budget: Duration) -> FolderUsage {
    let root = Path::new(path);
    if !root.is_dir() {
        return FolderUsage::failed(path, "不是目录或不存在");
    }
    let started = Instant::now();
    let mut usage = FolderUsage {
        path: path.to_string(),
        bytes: 0,
        files: 0,
        truncated: false,
        denied: 0,
        error: None,
    };
    let mut stack: Vec<std::path::PathBuf> = vec![root.to_path_buf()];
    let mut denied = 0u64;
    while let Some(dir) = stack.pop() {
        if started.elapsed() > budget || usage.files >= max_files {
            usage.truncated = true;
            break;
        }
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) => {
                // 权限不足在 Program Files、System Volume Information 里很常见。
                // 记一笔、跳过，不把整次测量判成失败。
                denied += 1;
                continue;
            }
        };
        for entry in entries.flatten() {
            if usage.files >= max_files || started.elapsed() > budget {
                usage.truncated = true;
                break;
            }
            let Ok(meta) = entry.metadata() else { continue };
            let ty = meta.file_type();
            if ty.is_symlink() {
                continue;
            }
            if ty.is_dir() {
                stack.push(entry.path());
            } else if ty.is_file() {
                usage.files += 1;
                usage.bytes = usage.bytes.saturating_add(meta.len());
            }
        }
    }
    if denied > 0 {
        // 有缺口不等于没量成：读数照给，缺口单独计数，界面自己决定怎么提示。
        usage.denied = denied.min(u32::MAX as u64) as u32;
    }
    usage
}

fn cache() -> &'static Mutex<HashMap<String, (Instant, FolderUsage)>> {
    static CACHE: OnceLock<Mutex<HashMap<String, (Instant, FolderUsage)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 带缓存地量。后台每 5 分钟一轮，真去走一遍 `D:\Apps` 要 2.7 秒；
/// 同一轮里多条规则点到同一个目录时也不该重复走。
pub fn measure_cached(path: &str, ttl: Duration) -> FolderUsage {
    let key = path.to_lowercase();
    if let Ok(guard) = cache().lock() {
        if let Some((at, usage)) = guard.get(&key) {
            if at.elapsed() < ttl {
                return usage.clone();
            }
        }
    }
    let usage = measure(path);
    if let Ok(mut guard) = cache().lock() {
        guard.insert(key, (Instant::now(), usage.clone()));
    }
    usage
}

/// 规则改过路径、或用户手动刷新时把缓存清掉。
pub fn forget(path: &str) {
    if let Ok(mut guard) = cache().lock() {
        guard.remove(&path.to_lowercase());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sandbox(tag: &str) -> std::path::PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("dockio-usage-{tag}-{stamp}"));
        std::fs::create_dir_all(&dir).expect("建测试目录");
        dir
    }

    fn write(dir: &Path, name: &str, bytes: usize) {
        std::fs::write(dir.join(name), vec![b'x'; bytes]).expect("写测试文件");
    }

    #[test]
    fn counts_files_including_nested_folders() {
        let dir = sandbox("nested");
        write(&dir, "a.bin", 1000);
        write(&dir, "b.bin", 500);
        let sub = dir.join("sub");
        std::fs::create_dir_all(&sub).expect("建子目录");
        write(&sub, "c.bin", 250);

        let usage = measure(&dir.to_string_lossy());
        assert!(usage.ok(), "{:?}", usage.error);
        assert_eq!(usage.files, 3);
        assert_eq!(usage.bytes, 1750);
        assert!(!usage.truncated);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn missing_path_is_a_failure_not_zero() {
        let usage = measure("C:\\definitely-not-here-dockio-usage");
        assert!(!usage.ok(), "不存在的目录必须报错，不能当成 0 字节");
        assert_eq!(usage.bytes, 0);
    }

    #[test]
    fn budget_stops_the_walk_and_says_so() {
        let dir = sandbox("budget");
        for i in 0..50 {
            write(&dir, &format!("f{i}.bin"), 10);
        }
        let usage = measure_with(&dir.to_string_lossy(), 5, Duration::from_secs(30));
        assert!(usage.truncated, "撞上文件数上限要标记");
        assert_eq!(usage.files, 5);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn cache_returns_the_first_reading_until_forgotten() {
        let dir = sandbox("cache");
        write(&dir, "a.bin", 400);
        let key = dir.to_string_lossy().to_string();
        forget(&key);
        let first = measure_cached(&key, Duration::from_secs(60));
        assert_eq!(first.bytes, 400);
        write(&dir, "b.bin", 600);
        let cached = measure_cached(&key, Duration::from_secs(60));
        assert_eq!(cached.bytes, 400, "有效期内要读缓存");
        forget(&key);
        let fresh = measure_cached(&key, Duration::from_secs(60));
        assert_eq!(fresh.bytes, 1000, "清掉缓存后才重新量");
        forget(&key);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 真机读数，不进常规回归：`cargo test --offline probe_real_folders -- --ignored --nocapture`
    ///
    /// 要的是两件事：① 规则页「量一下」在真实目录上几秒能出数；
    /// ② 预算截断真的会触发（大目录不该把界面卡死）。
    #[test]
    #[ignore]
    fn probe_real_folders() {
        let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
        let probes = [
            "D:\\Apps".to_string(),
            format!("{local}\\Temp"),
            "C:\\Windows\\System32".to_string(),
        ];
        for path in probes {
            if path.is_empty() || !std::path::Path::new(&path).exists() {
                println!("SKIP {path} (不存在)");
                continue;
            }
            let started = std::time::Instant::now();
            let u = measure(&path);
            println!(
                "{path}\t{} files\t{} bytes\ttruncated={}\tdenied={}\terr={:?}\t{} ms",
                u.files,
                u.bytes,
                u.truncated,
                u.denied,
                u.error,
                started.elapsed().as_millis()
            );
            assert!(u.ok(), "{path} 应该能量成");
            assert!(u.bytes > 0, "{path} 不该是 0 字节");
        }
    }
}
