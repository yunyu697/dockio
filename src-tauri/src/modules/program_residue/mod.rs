// Program residue: what an uninstalled application leaves behind.
//
// Windows uninstallers routinely leave their install directory, their AppData /
// ProgramData folders, Start-menu and desktop shortcuts, and sometimes their
// Uninstall registration key. This module finds those leftovers for one program
// and can delete them irreversibly (no recycle bin — the product's rule is that
// a delete is a delete).
//
// Two rules keep it from becoming a shredder:
//   1. A candidate only counts when its name relates to the program's name
//      (case/space/punctuation insensitive, either direction, with a length
//      floor so short names don't match half the disk).
//   2. `erase` re-checks that relation and refuses protected roots, drive roots
//      and anything that is no longer there.

use serde::Serialize;
use std::path::{Path, PathBuf};

/// One leftover candidate.
#[derive(Debug, Clone, Serialize)]
pub struct ResidueItem {
    /// dir | file | registry
    pub kind: String,
    /// Absolute path, or `HKLM\SOFTWARE\...\Uninstall\<key>` for registry keys.
    pub path: String,
    /// Bytes on disk (0 for registry keys: a key's size is not a disk-space figure).
    pub bytes: i64,
    /// Why it was picked: which root it was found under.
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ResidueScan {
    pub program: String,
    pub install_location: String,
    pub items: Vec<ResidueItem>,
    /// How many directory entries were inspected — proof the scan actually ran.
    pub scanned_entries: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct ResidueErase {
    pub path: String,
    pub freed_bytes: i64,
}

/// Lowercase alphanumerics only: "Docker Desktop" == "docker-desktop" == "DockerDesktop".
pub(crate) fn norm(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// Name relation used by both scan and erase.
///
/// Equal after normalisation, or one is a prefix of the other with at least 5
/// characters in the shorter side. 5 is the floor that keeps "Docker" matching
/// "Docker Desktop" while "App" does not match "Apple".
pub(crate) fn related(candidate: &str, program: &str) -> bool {
    let a = norm(candidate);
    let b = norm(program);
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a == b {
        return true;
    }
    let (short, long) = if a.len() <= b.len() { (&a, &b) } else { (&b, &a) };
    short.chars().count() >= 5 && long.starts_with(short.as_str())
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from).filter(|p| p.exists())
}

/// Recursive size with an entry cap, so a giant unrelated folder cannot stall the scan.
fn dir_bytes(path: &Path) -> i64 {
    const CAP: usize = 200_000;
    let mut total: i64 = 0;
    let mut seen: usize = 0;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            seen += 1;
            if seen > CAP {
                return total;
            }
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                stack.push(entry.path());
            } else {
                total += meta.len() as i64;
            }
        }
    }
    total
}

/// Top-level folders under a root whose name relates to the program.
fn folders_under(root: &Path, program: &str, reason: &str, out: &mut Vec<ResidueItem>) -> usize {
    let Ok(entries) = std::fs::read_dir(root) else {
        return 0;
    };
    let mut inspected = 0usize;
    for entry in entries.flatten() {
        inspected += 1;
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if related(&name, program) {
            out.push(ResidueItem {
                kind: "dir".into(),
                path: entry.path().display().to_string(),
                bytes: dir_bytes(&entry.path()),
                reason: reason.into(),
            });
        }
    }
    inspected
}

/// `.lnk` files (and one folder level) under a Start-menu / desktop root.
fn shortcuts_under(root: &Path, program: &str, reason: &str, out: &mut Vec<ResidueItem>) -> usize {
    let Ok(entries) = std::fs::read_dir(root) else {
        return 0;
    };
    let mut inspected = 0usize;
    for entry in entries.flatten() {
        inspected += 1;
        let name = entry.file_name().to_string_lossy().to_string();
        let is_lnk = name.to_lowercase().ends_with(".lnk");
        let stem = name.trim_end_matches(".lnk");
        if !related(stem, program) {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_dir() {
            out.push(ResidueItem {
                kind: "dir".into(),
                path: entry.path().display().to_string(),
                bytes: dir_bytes(&entry.path()),
                reason: reason.into(),
            });
        } else if is_lnk {
            out.push(ResidueItem {
                kind: "file".into(),
                path: entry.path().display().to_string(),
                bytes: meta.len() as i64,
                reason: reason.into(),
            });
        }
    }
    inspected
}

/// Scan everything an uninstalled program can leave behind.
///
/// `install_location` is the path the registry recorded; it is checked first and
/// reported even when its name no longer relates (the vendor may have installed
/// into a differently named folder).
pub fn scan(program_name: &str, install_location: &str, own_id: &str) -> ResidueScan {
    let mut items: Vec<ResidueItem> = Vec::new();
    let mut inspected = 0usize;

    // 1. 注册表里登记的安装目录。它是首选证据，名字不像也算。
    let install = install_location.trim().trim_matches('"');
    if !install.is_empty() {
        let path = Path::new(install);
        if path.is_dir() {
            items.push(ResidueItem {
                kind: "dir".into(),
                path: install.to_string(),
                bytes: dir_bytes(path),
                reason: "install_location".into(),
            });
        }
    }

    // 2. 各用户/系统数据目录下的同名目录。
    let appdata_roots: [(&str, Option<PathBuf>); 5] = [
        ("%LOCALAPPDATA%", env_path("LOCALAPPDATA")),
        (
            "%LOCALAPPDATA%\\Programs",
            env_path("LOCALAPPDATA").map(|p| p.join("Programs")),
        ),
        ("%APPDATA%", env_path("APPDATA")),
        ("%PROGRAMDATA%", env_path("PROGRAMDATA")),
        (
            "%LOCALAPPDATA%\\Packages",
            env_path("LOCALAPPDATA").map(|p| p.join("Packages")),
        ),
    ];
    for (label, root) in appdata_roots.iter() {
        if let Some(root) = root {
            inspected += folders_under(root, program_name, label, &mut items);
        }
    }

    // 3. Program Files 下的残留目录（卸载器常把空壳留下）。
    for var in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(root) = env_path(var) {
            inspected += folders_under(&root, program_name, var, &mut items);
        }
    }

    // 4. 开始菜单与桌面快捷方式。
    let menus: [(&str, Option<PathBuf>); 2] = [
        (
            "%PROGRAMDATA%\\..\\Start Menu",
            env_path("PROGRAMDATA").map(|p| {
                p.join("Microsoft")
                    .join("Windows")
                    .join("Start Menu")
                    .join("Programs")
            }),
        ),
        (
            "%APPDATA%\\Start Menu",
            env_path("APPDATA").map(|p| {
                p.join("Microsoft")
                    .join("Windows")
                    .join("Start Menu")
                    .join("Programs")
            }),
        ),
    ];
    for (label, root) in menus.iter() {
        if let Some(root) = root {
            inspected += shortcuts_under(root, program_name, label, &mut items);
        }
    }
    let desktops: [(&str, Option<PathBuf>); 2] = [
        ("%USERPROFILE%\\Desktop", env_path("USERPROFILE").map(|p| p.join("Desktop"))),
        ("%PUBLIC%\\Desktop", env_path("PUBLIC").map(|p| p.join("Desktop"))),
    ];
    for (label, root) in desktops.iter() {
        if let Some(root) = root {
            inspected += shortcuts_under(root, program_name, label, &mut items);
        }
    }

    // 5. 还留在 Uninstall 键里的同名登记。
    for key in crate::modules::installed_programs::registry_leftovers(program_name, own_id) {
        items.push(ResidueItem {
            kind: "registry".into(),
            path: key.path,
            bytes: 0,
            reason: format!("uninstall key: {}", key.display_name),
        });
    }

    items.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
    items.dedup_by(|a, b| a.kind == b.kind && a.path.eq_ignore_ascii_case(&b.path));

    // 去掉被父目录包住的条目：`C:\Program Files\Docker` 已经包含了
    // `C:\Program Files\Docker\Docker`，列表里两条都留会让体积重复计算，
    // 也让用户以为要删两次。按路径由浅到深保留最外层。
    items = drop_nested(items);

    ResidueScan {
        program: program_name.to_string(),
        install_location: install.to_string(),
        items,
        scanned_entries: inspected,
    }
}

/// Keep only the shallowest entry among entries that contain each other.
fn drop_nested(items: Vec<ResidueItem>) -> Vec<ResidueItem> {
    let mut dirs: Vec<String> = Vec::new();
    let mut kept: Vec<ResidueItem> = Vec::new();
    // 先按路径深度排，父目录一定先于子目录出现。
    let mut sorted = items;
    sorted.sort_by_key(|i| i.path.matches('\\').count());
    for item in sorted {
        let lower = item.path.to_lowercase();
        let nested = dirs.iter().any(|parent| {
            lower.len() > parent.len()
                && lower.starts_with(parent)
                && lower.as_bytes()[parent.len()] == b'\\'
        });
        if nested {
            continue;
        }
        if item.kind == "dir" {
            dirs.push(lower);
        }
        kept.push(item);
    }
    kept.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
    kept
}

/// Roots and exact paths that must never be deleted through this page.
fn protected(path: &Path) -> bool {
    let text = path.to_string_lossy().to_lowercase();
    let trimmed = text.trim_end_matches('\\');
    // 盘符根。
    if trimmed.len() <= 2 && trimmed.ends_with(':') {
        return true;
    }
    const GUARDED: &[&str] = &[
        "systemroot",
        "windir",
        "programfiles",
        "programfiles(x86)",
        "programdata",
        "localappdata",
        "appdata",
        "userprofile",
        "public",
        "temp",
        "tmp",
    ];
    for var in GUARDED {
        if let Some(base) = std::env::var_os(var) {
            let base = base.to_string_lossy().to_lowercase();
            let base = base.trim_end_matches('\\');
            if !base.is_empty() && trimmed == base {
                return true;
            }
        }
    }
    // 桌面 / 开始菜单本身（不是其中的快捷方式）。
    if trimmed.ends_with("\\desktop") || trimmed.ends_with("\\start menu") {
        return true;
    }
    false
}

fn file_name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// Delete one leftover. Irreversible by design: directories go through
/// `remove_dir_all`, files through `remove_file`, registry keys through
/// `RegDeleteTreeW` — none of them touch the recycle bin.
pub fn erase(kind: &str, path: &str, program_name: &str) -> Result<ResidueErase, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("路径是空的".into());
    }

    if kind == "registry" {
        crate::modules::installed_programs::delete_uninstall_key(trimmed, program_name)?;
        return Ok(ResidueErase {
            path: trimmed.to_string(),
            freed_bytes: 0,
        });
    }

    let target = Path::new(trimmed);
    if protected(target) {
        return Err(format!("{trimmed} 是受保护的系统位置，拒绝删除"));
    }
    // 先判名字关系，再看是否存在：路径传错时给出的理由要直接说是名字不对。
    if !related(&file_name_of(target), program_name) {
        return Err(format!(
            "{} 的名字和「{program_name}」无关，拒绝删除",
            file_name_of(target)
        ));
    }
    if !target.exists() {
        return Err(format!("{trimmed} 已经不存在了"));
    }

    let before = if target.is_dir() {
        dir_bytes(target)
    } else {
        std::fs::metadata(target).map(|m| m.len() as i64).unwrap_or(0)
    };

    let result = if target.is_dir() {
        std::fs::remove_dir_all(target)
    } else {
        std::fs::remove_file(target)
    };
    result.map_err(|err| format!("删除失败：{err}"))?;

    Ok(ResidueErase {
        path: trimmed.to_string(),
        freed_bytes: before,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalises_names_across_separators() {
        assert_eq!(norm("Docker Desktop"), "dockerdesktop");
        assert_eq!(norm("docker-desktop"), "dockerdesktop");
        assert_eq!(norm("Visual Studio Code"), norm("VisualStudioCode"));
    }

    #[test]
    fn relates_prefixes_with_length_floor() {
        assert!(related("Docker", "Docker Desktop"));
        assert!(related("Docker Desktop", "Docker"));
        assert!(related("Google", "Google Chrome"));
        assert!(related("WeChatWork", "WeChat"));
        // 前缀之外不算相关：Chrome 不等于 Google Chrome 的前缀。
        assert!(!related("Chrome", "Google Chrome"));
        // 太短的名字不做前缀匹配，否则 "App" 会命中半个磁盘。
        assert!(!related("App", "Apple"));
        assert!(!related("", "Docker"));
        assert!(!related("Steam", "Docker Desktop"));
    }

    #[test]
    fn refuses_protected_roots() {
        let local = std::env::var_os("LOCALAPPDATA").expect("LOCALAPPDATA");
        assert!(protected(Path::new(&local)));
        assert!(protected(Path::new(r"C:\")));
        assert!(!protected(Path::new(r"C:\Users\me\AppData\Local\Docker")));
    }

    #[test]
    fn erases_are_name_checked() {
        let err = erase("dir", r"C:\Windows", "Docker Desktop").unwrap_err();
        assert!(err.contains("受保护"), "{err}");
        let err = erase("dir", r"D:\not-there\Steam", "Docker Desktop").unwrap_err();
        assert!(err.contains("无关"), "{err}");
        let err = erase("dir", r"D:\not-there\Docker", "Docker Desktop").unwrap_err();
        assert!(err.contains("不存在"), "{err}");
    }

    /// 真机只读取证：界面上「检查残留」拿到的就是这份清单。
    /// `cargo test --offline program_residue::tests::real_machine -- --ignored --nocapture`
    #[test]
    #[ignore = "需要真机已安装的程序"]
    fn real_machine_scan() {        let scan = scan("Docker Desktop", r"C:\Program Files\Docker\Docker", "");
        println!(
            "program={} install={} scanned_entries={} items={}",
            scan.program,
            scan.install_location,
            scan.scanned_entries,
            scan.items.len()
        );
        for item in &scan.items {
            println!("  [{:>8}] {:>12}  {}  ({})", item.kind, item.bytes, item.path, item.reason);
        }
        assert!(scan.scanned_entries > 0, "至少扫过一些目录");
    }
}
