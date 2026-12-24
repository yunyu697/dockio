//! 结束一个进程之前，先分清它会不会弄丢别人的东西，以及丢的是什么。
//!
//! 「腾出一个文件」「让出一个端口」这类话把动作说轻了：结束一个 `chrome.exe` 是关掉
//! 用户开着的十几个标签页，结束 `winword.exe` 可能丢掉一份没保存的文档，结束 `obs64.exe`
//! 是中断一段正在录的录像。三种代价不一样，说「一类进程会丢东西」等于什么都没说。
//!
//! 所以这里只回答一件事：它属于哪一种。判据只有一份，三个入口（清理计划结束占用、
//! 端口占用页、系统占用页）都从这里取。

/// 结束它可能弄丢东西的那一类。`key()` 直接当界面词键后半段用
/// （`tools.riskyKind.<key>`），界面不自己拼词。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RiskyKind {
    /// 浏览器：丢的是打开的标签页与页面里填了一半的东西。
    Browser,
    /// 编辑器 / IDE：丢的是没保存的文件与未提交的改动。
    Editor,
    /// Office / PDF：丢的是没保存的文档。
    Office,
    /// 设计工具：丢的是没导出的稿子。
    Creative,
    /// 播放 / 录制：丢的是正在录或正在转的东西。
    Media,
}

impl RiskyKind {
    pub fn key(self) -> &'static str {
        match self {
            RiskyKind::Browser => "browser",
            RiskyKind::Editor => "editor",
            RiskyKind::Office => "office",
            RiskyKind::Creative => "creative",
            RiskyKind::Media => "media",
        }
    }
}

/// 名单：进程名（小写、带 `.exe`）→ 类别。同一个名字只出现一次。
pub const RISKY_PROCESSES: &[(&str, RiskyKind)] = &[
    ("chrome.exe", RiskyKind::Browser),
    ("msedge.exe", RiskyKind::Browser),
    ("firefox.exe", RiskyKind::Browser),
    ("brave.exe", RiskyKind::Browser),
    ("opera.exe", RiskyKind::Browser),
    ("360se.exe", RiskyKind::Browser),
    ("qqbrowser.exe", RiskyKind::Browser),
    ("notepad.exe", RiskyKind::Editor),
    ("notepad++.exe", RiskyKind::Editor),
    ("code.exe", RiskyKind::Editor),
    ("devenv.exe", RiskyKind::Editor),
    ("idea64.exe", RiskyKind::Editor),
    ("sublime_text.exe", RiskyKind::Editor),
    ("winword.exe", RiskyKind::Office),
    ("excel.exe", RiskyKind::Office),
    ("powerpnt.exe", RiskyKind::Office),
    ("wps.exe", RiskyKind::Office),
    ("et.exe", RiskyKind::Office),
    ("acrobat.exe", RiskyKind::Office),
    ("acrord32.exe", RiskyKind::Office),
    ("photoshop.exe", RiskyKind::Creative),
    ("illustrator.exe", RiskyKind::Creative),
    ("obs64.exe", RiskyKind::Media),
    ("vlc.exe", RiskyKind::Media),
];

/// 只看文件名：进程表里给的是裸名字，但调用方手里也可能是一个完整路径。
///
/// 先取最后一段再比，是因为「路径形态的名字」未来某个入口迟早会出现（比如占用者从
/// 一个带路径的句柄反查出来）。比对本身是精确相等，不做包含判断——`notchrome.exe`
/// 不是浏览器，`chrome` 少了后缀也不算。
pub fn risky_kind(name: &str) -> Option<RiskyKind> {
    let trimmed = name.trim();
    let base = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed).trim();
    let lower = base.to_ascii_lowercase();
    RISKY_PROCESSES
        .iter()
        .find(|(p, _)| *p == lower)
        .map(|(_, kind)| *kind)
}

/// 会不会弄丢东西。只关心「要不要多说一句」时用这个。
pub fn is_risky_process(name: &str) -> bool {
    risky_kind(name).is_some()
}

/// 给界面用的类别键：空串表示「不属于任何一类」，此时不该多说一句话。
pub fn risky_key(name: &str) -> String {
    risky_kind(name).map(|k| k.key().to_string()).unwrap_or_default()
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

    /// 说「一类进程会丢东西」等于没说：代价不一样，类别就不能只有一个桶。
    #[test]
    fn each_kind_answers_what_is_actually_lost() {
        assert_eq!(risky_kind("chrome.exe"), Some(RiskyKind::Browser));
        assert_eq!(risky_kind("Code.exe"), Some(RiskyKind::Editor));
        assert_eq!(risky_kind("EXCEL.EXE"), Some(RiskyKind::Office));
        assert_eq!(risky_kind("photoshop.exe"), Some(RiskyKind::Creative));
        assert_eq!(risky_kind("obs64.exe"), Some(RiskyKind::Media));
        assert_eq!(risky_kind("svchost.exe"), None);
        // 不属于任何一类时给空串：界面据此决定「一句话都不多说」。
        assert_eq!(risky_key("svchost.exe"), "");
        assert_eq!(risky_key("vlc.exe"), "media");
    }

    /// 名单里每个键都得能用：界面拿 `key()` 去取词，拼错就是一个显示键名的坑。
    #[test]
    fn every_entry_has_a_distinct_key() {
        let mut seen = std::collections::BTreeSet::new();
        for (name, kind) in RISKY_PROCESSES {
            assert!(!kind.key().is_empty(), "{name} 没有键");
            assert_eq!(*name, name.to_ascii_lowercase(), "{name} 该写小写");
            assert_eq!(risky_key(name), kind.key(), "{name} 取的键与类别不一致");
            assert!(seen.insert(*name), "{name} 在名单里出现了两次");
        }
    }

    /// 名单里不许出现 Dockio 自己：它结束不掉自己，留在里面只会让界面报一句假话。
    #[test]
    fn the_list_never_contains_ourselves() {
        assert!(!RISKY_PROCESSES.iter().any(|(p, _)| *p == "dockio.exe"));
    }
}
