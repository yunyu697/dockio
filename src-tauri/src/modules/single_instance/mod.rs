// 单实例闸门：Dockio 只允许一个进程在跑。
//
// 为什么必须有：Dockio 常驻托盘，还会被登录自启、安装器、任务栏、更新后的重启
// 反复拉起来。没有闸门就有两个进程同时扫盘、两份调度器同时触发同一批清理计划，
// 台账里两条流水各说各的，谁也说不清硬盘是被谁清的。
//
// 三件事必须分开，混成一个「已经有实例了就退出」会当场坏事：
//   1. 用户自己点开（双击、开始菜单、任务栏）→ 合并：把已有窗口叫到前台再退出。
//   2. 登录自启那一份 → 合并，但**不能**抢焦点：用户可能正在别处干活。
//   3. 提权重启 / 更新后重启那一份 → 换手：旧进程正在退出，等它交出闸门再顶上，
//      等不到也得顶上（用户在等提权后的窗口，不能因为旧进程慢半拍就什么都不开）。
// 还有一种根本不是「第二个用户」的：带活来的提权副本（补清某个计划、重做指定项、
// 清谨慎项）。它们是故意起的第二个进程，跑完就退，占闸门就等于把补清链路焊死。
//
// 闸门本身用命名互斥量：进程一死句柄自动消失，不会像锁文件那样留下一个假占用。
// 叫窗口走 127.0.0.1 回环：端点写在自己的数据目录里，第二次启动读出来连一次，
// 说一句 `raise` 就退出。连不上（对端是旧版本、或者刚被杀）也照样退出——宁可
// 这一次什么都没开，也不开第二个。

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// 合并请求只有这一行。端点只认它：探活、乱码、空连接一律不理，
/// 免得随便谁连一下就把窗口拽到前台。
const RAISE_REQUEST: &str = "raise\n";

/// 第二次启动最多等这么久去叫已有窗口。叫不动也不再纠缠——它该退出了。
const MERGE_CONNECT_MS: u64 = 500;

/// 换手预算：旧进程正常退出是毫秒级，给 5 秒足够；超时也继续启动，见 `enter`。
const HANDOFF_BUDGET_MS: u64 = 5000;
const HANDOFF_STEP_MS: u64 = 100;

/// 会话级命名互斥量。每个登录会话一个 Dockio：多用户同时登录时各跑各的才对。
const MUTEX_NAME: &str = "Local\\Dockio.SingleInstance.v1";

const ENDPOINT_FILE: &str = "instance.endpoint";

/// 闸门句柄故意不关：进程活着就必须一直持有，进程退出由系统回收。
static HOLDER: OnceLock<usize> = OnceLock::new();
static PRIMARY: AtomicBool = AtomicBool::new(false);
static MERGED: AtomicU64 = AtomicU64::new(0);
static LAST_MERGE: Mutex<Option<Instant>> = Mutex::new(None);
static HANDOFF_WAITED_MS: Mutex<Option<u64>> = Mutex::new(None);

/// 这次启动想干什么。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntentKind {
    /// 用户自己点开的：已经有实例就把那个窗口叫出来，然后退出
    Merge,
    /// 提权重启 / 更新后重启：等旧进程交出闸门再顶上
    Handoff,
    /// 带活来的提权副本：不占闸门，跑完就退
    Helper,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Intent {
    pub kind: IntentKind,
    /// 合并时是否把已有窗口叫到前台。登录自启那一份不叫。
    pub raise: bool,
}

/// 从命令行认出这次启动属于哪一类。
///
/// 带活副本优先于一切：它同时往往也带 `--autostart` 之类，不能因为认错就变成
/// 「合并」——那等于提权后什么都没干。
pub fn launch_intent<I: IntoIterator<Item = String>>(args: I) -> Intent {
    let mut helper = false;
    let mut handoff = false;
    let mut autostart = false;
    for arg in args {
        let a = arg.as_str();
        if carried_work(a) {
            helper = true;
        } else if a == "--elevated-restart" {
            handoff = true;
        } else if a == "--autostart" {
            autostart = true;
        }
    }
    if helper {
        return Intent {
            kind: IntentKind::Helper,
            raise: false,
        };
    }
    if handoff {
        return Intent {
            kind: IntentKind::Handoff,
            raise: false,
        };
    }
    Intent {
        kind: IntentKind::Merge,
        raise: !autostart,
    }
}

/// 这条命令行参数是不是「带活」（提权副本要干的那几件事）。
///
/// 空值不算：`--topup-plan=` 在后端解析里本身就是无效参数，认成带活副本只会
/// 白起一个进程还占着窗口。
fn carried_work(arg: &str) -> bool {
    if arg == "--careful-batch" {
        return true;
    }
    let filled = |flag: &str| {
        arg.strip_prefix(flag)
            .is_some_and(|value| !value.trim().is_empty())
    };
    filled("--topup-plan=") || filled("--retry-key=")
}

/// `app.restart()` 起来的那一份，命令行和用户双击一模一样，只能靠环境变量认。
///
/// 这一条不做就会出事：更新重启是「先起新的、旧的后退」，新的正好撞上闸门，
/// 一合并一退出，用户装完更新后发现 Dockio 没了。子进程默认继承环境变量，
/// 所以更新前打一个标记就够。
pub fn with_restart_marker(intent: Intent, restarting: bool) -> Intent {
    if restarting && intent.kind == IntentKind::Merge {
        return Intent {
            kind: IntentKind::Handoff,
            raise: false,
        };
    }
    intent
}

/// 这一份是不是 `app.restart()` 起的（更新装完那一刻）。
pub fn restart_marker_set() -> bool {
    std::env::var_os("DOCKIO_HANDOFF").is_some()
}

/// 程序自己的数据目录（与崩溃日志同一个根）。
fn instance_dir() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(local).join("com.dockio.desktop"))
}

fn instance_file_path(dir: &Path) -> PathBuf {
    dir.join(ENDPOINT_FILE)
}

/// 端点的持久形式：第一行 pid，第二行端口。pid 只用于人看日志，
/// 认端口必须两个都在——缺一个就是残文件，不能拿去连。
fn format_endpoint(pid: u32, port: u16) -> String {
    format!("{pid}\n{port}\n")
}

fn parse_endpoint(text: &str) -> Option<(u32, u16)> {
    let mut lines = text.lines();
    let pid: u32 = lines.next()?.trim().parse().ok()?;
    let port: u16 = lines.next()?.trim().parse().ok()?;
    if pid == 0 || port == 0 {
        return None;
    }
    Some((pid, port))
}

/// 只认这一句：`raise`。多一个字就是不认识的请求。
fn is_raise_request(line: &str) -> bool {
    line.trim() == "raise"
}

/// 拿闸门。拿到为 true。
///
/// 互斥量建不起来时返回 true：宁可让程序跑起来（大不了出现两个），也不要
/// 因为在别人的机器上少一个 API 就整个开不了机。
#[cfg(windows)]
fn take_gate() -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
    use windows::Win32::System::Threading::CreateMutexW;

    let name: Vec<u16> = MUTEX_NAME.encode_utf16().chain(std::iter::once(0)).collect();
    let Ok(handle) = (unsafe { CreateMutexW(None, true, PCWSTR::from_raw(name.as_ptr())) }) else {
        return true;
    };
    // 紧跟着读，中间不能插任何别的 Win32 调用。
    let taken_by_other = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    if taken_by_other {
        // 这个句柄只是「看了一眼」，我们并没有持有互斥量，放开别影响对方。
        let _ = unsafe { CloseHandle(handle) };
        return false;
    }
    let _ = HOLDER.set(handle.0 as usize);
    true
}

#[cfg(not(windows))]
fn take_gate() -> bool {
    true
}

/// 等旧进程交棒，返回等了多少毫秒。
fn wait_for_handoff() -> u64 {
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(HANDOFF_BUDGET_MS) {
        if take_gate() {
            break;
        }
        std::thread::sleep(Duration::from_millis(HANDOFF_STEP_MS));
    }
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// 把端点立起来，写进数据目录给「下一个自己」看。
fn publish_endpoint() -> std::io::Result<(TcpListener, String)> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    let text = format_endpoint(std::process::id(), port);
    if let Some(dir) = instance_dir() {
        if std::fs::create_dir_all(&dir).is_ok() {
            let _ = std::fs::write(instance_file_path(&dir), text.as_bytes());
        }
    }
    Ok((listener, format!("127.0.0.1:{port}")))
}

/// 叫已有实例把窗口拿出来。返回是否真的送达。
///
/// 送不达也要退出：闸门已经被别人握着，这一份再开就是第二个 Dockio 了。
fn ask_raise() -> bool {
    let Some(dir) = instance_dir() else {
        return false;
    };
    let Ok(text) = std::fs::read_to_string(instance_file_path(&dir)) else {
        return false;
    };
    let Some((_pid, port)) = parse_endpoint(&text) else {
        return false;
    };
    let timeout = Duration::from_millis(MERGE_CONNECT_MS);
    let Ok(mut stream) = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), timeout)
    else {
        return false;
    };
    let _ = stream.set_write_timeout(Some(timeout));
    stream.write_all(RAISE_REQUEST.as_bytes()).is_ok()
}

fn note_merged() {
    MERGED.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut last) = LAST_MERGE.lock() {
        *last = Some(Instant::now());
    }
}

/// 唯一实例这一份的端点，交给界面线程去服务。
pub struct Primary {
    pub listener: Option<TcpListener>,
}

/// 闸门的判定结果。
pub enum Gate {
    /// 这一份就是唯一实例，`listener` 立起来后可以接受「叫窗口」的请求
    Primary(Primary),
    /// 已经有一个 Dockio 在跑，这一份该退出了
    Merged { raised: bool },
    /// 带活来的提权副本：不参与单实例
    Helper,
}

/// 过闸门。返回 `Merged` 就不要再往下启动了。
pub fn enter(intent: Intent) -> Gate {
    if intent.kind == IntentKind::Helper {
        eprintln!("dockio: 这一份带活来（提权副本），不占单实例闸门");
        return Gate::Helper;
    }

    if !take_gate() {
        if intent.kind != IntentKind::Handoff {
            let raised = if intent.raise { ask_raise() } else { false };
            eprintln!("dockio: 已有一个 Dockio 在运行（叫窗口={raised}），这一份退出");
            return Gate::Merged { raised };
        }
        // 旧进程还在退：等它交棒。等不到也得顶上——用户等的是提权后的窗口。
        let waited = wait_for_handoff();
        if let Ok(mut slot) = HANDOFF_WAITED_MS.lock() {
            *slot = Some(waited);
        }
        if HOLDER.get().is_none() {
            eprintln!("dockio: 提权重启等了 {waited} 毫秒仍没接上闸门，仍然启动");
        } else {
            eprintln!("dockio: 提权重启等了 {waited} 毫秒接上闸门");
        }
    }

    PRIMARY.store(true, Ordering::Relaxed);
    match publish_endpoint() {
        Ok((listener, endpoint)) => {
            eprintln!("dockio: 单实例闸门已就位（{endpoint}）");
            Gate::Primary(Primary {
                listener: Some(listener),
            })
        }
        Err(err) => {
            // 端点立不起来就没人能叫窗口，但闸门还在：重复启动照样退出。
            eprintln!("dockio: 单实例端点没立起来（{err}），重复启动只能静默退出");
            Gate::Primary(Primary { listener: None })
        }
    }
}

/// 在后台接受「叫窗口」的请求。只认 `raise`，认到就把主窗口拿出来。
pub fn serve(listener: TcpListener, app: tauri::AppHandle) {
    std::thread::spawn(move || loop {
        let Ok((mut stream, _)) = listener.accept() else {
            continue;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_millis(800)));
        let mut buf = [0u8; 64];
        let read = stream.read(&mut buf).unwrap_or(0);
        let line = String::from_utf8_lossy(&buf[..read]).to_string();
        if !is_raise_request(&line) {
            continue;
        }
        note_merged();
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || crate::platform::tray::show_main(&handle));
    });
}

/// 界面要看的单实例状态：这一份是不是唯一的那个、本次运行合并过几次。
#[derive(Debug, Clone, serde::Serialize)]
pub struct InstanceState {
    pub primary: bool,
    pub merged: u64,
    pub last_merge_ago_ms: Option<u64>,
    pub handoff_waited_ms: Option<u64>,
}

pub fn instance_state() -> InstanceState {
    let last_merge_ago_ms = LAST_MERGE
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref().map(|at| at.elapsed().as_millis() as u64));
    InstanceState {
        primary: PRIMARY.load(Ordering::Relaxed),
        merged: MERGED.load(Ordering::Relaxed),
        last_merge_ago_ms,
        handoff_waited_ms: HANDOFF_WAITED_MS.lock().ok().and_then(|slot| *slot),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn intent(args: &[&str]) -> Intent {
        launch_intent(args.iter().map(|a| (*a).to_string()))
    }

    #[test]
    fn user_launch_merges_and_raises() {
        assert_eq!(
            intent(&[]),
            Intent {
                kind: IntentKind::Merge,
                raise: true
            }
        );
        // 用户自己带了别的参数也不影响：仍然是「把我叫出来」。
        assert!(intent(&["--foo"]).raise);
    }

    #[test]
    fn login_launch_merges_without_stealing_focus() {
        let login = intent(&["--autostart"]);
        assert_eq!(login.kind, IntentKind::Merge);
        assert!(!login.raise, "登录自启那一份不许把窗口拽到前台");
    }

    #[test]
    fn carried_work_copies_stay_out_of_the_gate() {
        for args in [
            vec!["--topup-plan=p1"],
            vec!["--retry-key=temp_files"],
            vec!["--retry-key=temp_files", "--retry-key=windows_old"],
            vec!["--careful-batch"],
            // 提权副本常常同时带自启参数，认错就变成「合并」= 提权后什么都没干。
            vec!["--autostart", "--retry-key=temp_files"],
            vec!["--careful-batch", "--autostart"],
        ] {
            assert_eq!(
                intent(&args).kind,
                IntentKind::Helper,
                "{args:?} 是带活副本，不该占闸门"
            );
        }
    }

    #[test]
    fn empty_payload_is_not_carried_work() {
        // `--topup-plan=` 后端解析本身就认不出有效 id，认成带活副本只会白起一个进程。
        for args in [vec!["--topup-plan="], vec!["--topup-plan=  "], vec!["--retry-key="]] {
            assert_eq!(intent(&args).kind, IntentKind::Merge, "{args:?}");
        }
    }

    #[test]
    fn elevated_restart_hands_off_instead_of_merging() {
        let restart = intent(&["--elevated-restart"]);
        assert_eq!(restart.kind, IntentKind::Handoff);
        assert!(!restart.raise);
        // 带 `--elevated-restart` 也带自启：仍然是换手，不能变成静默合并。
        assert_eq!(intent(&["--autostart", "--elevated-restart"]).kind, IntentKind::Handoff);
    }

    #[test]
    fn restart_marker_turns_a_user_launch_into_handoff() {
        let plain = intent(&[]);
        assert_eq!(with_restart_marker(plain, true).kind, IntentKind::Handoff);
        assert_eq!(with_restart_marker(plain, false).kind, IntentKind::Merge);
        // 带活副本不受影响：更新后重启时它也不会来，来了也不该等闸门。
        let helper = intent(&["--retry-key=temp_files"]);
        assert_eq!(with_restart_marker(helper, true).kind, IntentKind::Helper);
    }

    #[test]
    fn endpoint_roundtrip() {
        let text = format_endpoint(6120, 51234);
        assert_eq!(parse_endpoint(&text), Some((6120, 51234)));
        // CRLF 也要认：写文件的可能是别的工具。
        assert_eq!(parse_endpoint("6120\r\n51234\r\n"), Some((6120, 51234)));
    }

    #[test]
    fn endpoint_rejects_half_written_files() {
        assert_eq!(parse_endpoint(""), None);
        assert_eq!(parse_endpoint("6120\n"), None, "只有 pid 没有端口是残文件");
        assert_eq!(parse_endpoint("0\n51234\n"), None, "pid 0 不是进程");
        assert_eq!(parse_endpoint("6120\n0\n"), None, "端口 0 连不上");
        assert_eq!(parse_endpoint("abc\n51234\n"), None);
    }

    #[test]
    fn only_the_exact_raise_request_counts() {
        assert!(is_raise_request("raise\n"));
        assert!(is_raise_request("raise"));
        // 探活和别的请求不能把窗口拽出来。
        assert!(!is_raise_request(""));
        assert!(!is_raise_request("raise-later"));
        assert!(!is_raise_request("RAISE"));
    }

    #[test]
    fn endpoint_file_lives_in_app_data() {
        let path = instance_file_path(Path::new(r"C:\data\com.dockio.desktop"));
        assert!(path.ends_with(ENDPOINT_FILE), "{path:?}");
    }
}
