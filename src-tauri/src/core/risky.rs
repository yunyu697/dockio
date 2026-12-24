//! 结束一个进程之前，先分清它会不会弄丢别人的东西。
//!
//! 「腾出一个文件」「让出一个端口」这类话把动作说轻了：结束一个 `chrome.exe` 是关掉
//! 用户开着的十几个标签页，结束 `winword.exe` 可能丢掉一份没保存的文档。这三个入口
//! （清理计划结束占用、端口占用页、系统占用页）都要说同一句话，所以名单只能有一份。

/// 结束它可能弄丢东西的进程：编辑器、浏览器、Office、设计/播放工具。
pub const RISKY_PROCESSES: &[&str] = &[
    "notepad.exe",
    "notepad++.exe",
    "code.exe",
    "devenv.exe",
    "idea64.exe",
    "sublime_text.exe",
    "winword.exe",
    "excel.exe",
    "powerpnt.exe",
    "wps.exe",
    "et.exe",
    "acrobat.exe",
    "acrord32.exe",
    "chrome.exe",
    "msedge.exe",
    "firefox.exe",
    "brave.exe",
    "opera.exe",
    "360se.exe",
    "qqbrowser.exe",
    "photoshop.exe",
    "illustrator.exe",
    "obs64.exe",
    "vlc.exe",
];

/// 只看文件名：进程表里给的是裸名字，但调用方手里也可能是一个完整路径。
///
/// 先取最后一段再比，是因为「路径形态的名字」在未来某个入口迟早会出现（比如占用者
/// 从一个带路径的句柄反查出来）。比对本身是精确相等，不做包含判断——`notchrome.exe`
/// 不是浏览器，`chrome` 少了后缀也不算。
pub fn is_risky_process(name: &str) -> bool {
    let trimmed = name.trim();
    let base = trimmed
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(trimmed)
        .trim();
    let lower = base.to_ascii_lowercase();
    RISKY_PROCESSES.iter().any(|p| *p == lower)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn risky_processes_are_recognized() {
        assert!(is_risky_process("chrome.exe"));
        assert!(is_risky_process("CHROME.EXE"));
        assert!(is_risky_process("  WinWord.exe  "));
        assert!(!is_risky_process("svchost.exe"));
        assert!(!is_risky_process("explorer.exe"));
        assert!(!is_risky_process(""));
    }

    /// 带路径的名字也要认出来：调用方给什么形态，这里都得对上。
    #[test]
    fn a_full_path_still_names_the_same_process() {
        assert!(is_risky_process(r"C:\Program Files\Google\Chrome\chrome.exe"));
        assert!(is_risky_process("C:/Program Files/Microsoft VS Code/Code.exe"));
    }

    /// 精确相等，不做包含：名字里含「chrome」的东西不是浏览器。
    #[test]
    fn the_match_is_exact_not_a_substring() {
        assert!(!is_risky_process("chrome"));
        assert!(!is_risky_process("notchrome.exe"));
        assert!(!is_risky_process("chrome.exe.helper.exe"));
    }

    /// 名单里不许出现 Dockio 自己：它结束不掉自己，留在里面只会让界面报一句假话。
    #[test]
    fn the_list_never_contains_ourselves() {
        assert!(!RISKY_PROCESSES.iter().any(|p| *p == "dockio.exe"));
    }
}
