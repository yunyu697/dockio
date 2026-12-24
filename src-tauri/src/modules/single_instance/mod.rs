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

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// 第二次启动只有这两种请求。端点只认它们：探活、乱码、空连接一律不理，
/// 免得随便谁连一下就把窗口拽到前台。
///
/// 分成两句而不是一句：用户点开要把窗口叫出来，登录自启只该记一笔、不许抢焦点。
const REQUEST_RAISE: &str = "raise\n";
const REQUEST_LOGIN: &str = "login\n";

/// 最近几次重复启动留几条。界面只读最近几条，留多了也显示不出来。
const RECENT_LIMIT: usize = 10;

/// 合并回执的事件名。界面顶部那一行靠它出现。
const MERGED_EVENT: &str = "instance://merged";

/// 第二次启动最多等这么久去叫已有窗口。叫不动也不再纠缠——它该退出了。
const MERGE_CONNECT_MS: u64 = 500;

/// 换手预算：旧进程正常退出是毫秒级，给 5 秒足够；超时也继续启动，见 `enter`。
const HANDOFF_BUDGET_MS: u64 = 5000;
const HANDOFF_STEP_MS: u64 = 100;

/// 会话级命名互斥量。每个登录会话一个 Dockio：多用户同时登录时各跑各的才对。
const MUTEX_NAME: &str = "Local\\Dockio.SingleInstance.v1";

const ENDPOINT_FILE: &str = "instance.endpoint";

/// 跨运行的合并流水。只留「上次」与「本次」两块：它是回执的底稿，不是审计日志。
const RUN_LOG_FILE: &str = "instance.runs.log";
/// 文件里最多留几个运行块。留多了没人看，还会让每次读盘都变慢。
const RUN_LOG_BLOCKS: usize = 2;
/// 一个运行块最多留几条记录。
const RUN_LOG_RECORDS: usize = 20;
/// 上次运行最多给界面几条。
const PREV_DISPLAY_LIMIT: usize = 10;
/// 「点了没反应又点」的观察窗：10 分钟内同一个人点开几次。
const BURST_WINDOW_MS: u64 = 10 * 60 * 1000;

/// 启动来源台账：每起来一份（真持闸门的那一份）记一行。
const ORIGIN_LOG_FILE: &str = "instance.origins.log";

/// 台账留多少行。一天十来次也够看一个月，超了从最旧的丢。
const ORIGIN_LOG_RECORDS: usize = 200;

/// 「最近 7 天」那一栏的窗口。
const ORIGIN_WINDOW_MS: u64 = 7 * 24 * 60 * 60 * 1000;

/// 比这更早的记录不再留着：它们既不在 7 天窗口里，也解释不了今天。
const ORIGIN_KEEP_MS: u64 = 30 * 24 * 60 * 60 * 1000;

/// 闸门句柄故意不关：进程活着就必须一直持有，进程退出由系统回收。
static HOLDER: OnceLock<usize> = OnceLock::new();
static PRIMARY: AtomicBool = AtomicBool::new(false);
static MERGED: AtomicU64 = AtomicU64::new(0);
static LAST_MERGE: Mutex<Option<Instant>> = Mutex::new(None);
/// 最近几次合并：给界面一个能回溯的流水，而不是只留一个总数。
static MERGES: Mutex<VecDeque<MergeEntry>> = Mutex::new(VecDeque::new());
static HANDOFF_WAITED_MS: Mutex<Option<u64>> = Mutex::new(None);
/// 上一次运行留下的流水。启动时从盘上读一次，之后只读不写。
static PREV_RUN: Mutex<Option<RunBlock>> = Mutex::new(None);

/// 这一份进程是谁拉起来的。闸门立住时写一次，之后只读——来源在运行中不会变。
static LAUNCH_ORIGIN: Mutex<Option<LaunchSource>> = Mutex::new(None);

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

/// 这一份 Dockio 是谁拉起来的。
///
/// 「被挡掉的第二次启动」有合并回执说得清，但「这台机器上的 Dockio 到底是怎么
/// 起来的」以前只有一句 login/user——开机自启、更新重启、提权重启混在总数里，
/// 用户问「它怎么老是自己弹出来」时，账上答不出来。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchSource {
    /// 开机自启（`--autostart`）。
    Boot,
    /// 用户自己点开：双击图标、托盘里重开。
    Manual,
    /// 装完更新后 `app.restart()` 顶上来的那一份。
    Update,
    /// 「以管理员重启」顶上来的那一份。
    Elevated,
}

impl LaunchSource {
    /// 桥接、界面、台账文件共用一个名字，写歪一处就有一处认不出。
    pub fn source(self) -> &'static str {
        match self {
            LaunchSource::Boot => "boot",
            LaunchSource::Manual => "manual",
            LaunchSource::Update => "update",
            LaunchSource::Elevated => "elevated",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text.trim() {
            "boot" => Some(LaunchSource::Boot),
            "manual" => Some(LaunchSource::Manual),
            "update" => Some(LaunchSource::Update),
            "elevated" => Some(LaunchSource::Elevated),
            _ => None,
        }
    }
}

/// 三个已经被别的模块认过的信号，在这里合成一个来源。
///
/// 提权最先判：用户点的是「以管理员重启」，按开机自启记就把人做的事记成了
/// 系统做的事。更新其次——它同样会带着重启标记，但那是更新流程而不是开机。
pub fn pick_launch_source(login: bool, update: bool, elevated: bool) -> LaunchSource {
    if elevated {
        LaunchSource::Elevated
    } else if update {
        LaunchSource::Update
    } else if login {
        LaunchSource::Boot
    } else {
        LaunchSource::Manual
    }
}

fn origin_log_path(dir: &Path) -> PathBuf {
    dir.join(ORIGIN_LOG_FILE)
}

fn format_origin(ms: u64, source: LaunchSource) -> String {
    format!("{ms}\t{}\n", source.source())
}

/// 解析启动台账。认不出的行跳过——手改过、旧版本、半截写入都不该让程序开不了机。
pub fn parse_origins(text: &str) -> Vec<(u64, LaunchSource)> {
    let mut rows = Vec::new();
    for line in text.lines() {
        let mut parts = line.trim().split('\t');
        let (Some(ms), Some(src)) = (parts.next(), parts.next()) else {
            continue;
        };
        let (Ok(ms), Some(source)) = (ms.trim().parse::<u64>(), LaunchSource::parse(src)) else {
            continue;
        };
        rows.push((ms, source));
    }
    rows
}

/// 记下这一份是怎么起来的。
///
/// 只记真持闸门的那一份：被合并掉的第二次启动不是「Dockio 起来了」，记进去就把
/// 「一周被拉起几次」记成了点击次数。失败一律吞掉——这一栏坏了不该拖累开机。
fn record_launch(source: LaunchSource) {
    let Some(dir) = instance_dir() else {
        return;
    };
    let path = origin_log_path(&dir);
    let now = wall_ms_now();
    let mut rows = parse_origins(&std::fs::read_to_string(&path).unwrap_or_default());
    rows.push((now, source));
    // 只留 30 天内、最多 ORIGIN_LOG_RECORDS 行：这是给人看一周的账，不是审计日志。
    rows.retain(|(ms, _)| *ms <= now && now - *ms <= ORIGIN_KEEP_MS);
    let keep = rows.len().saturating_sub(ORIGIN_LOG_RECORDS);
    let mut out = String::new();
    for (ms, src) in &rows[keep..] {
        out.push_str(&format_origin(*ms, *src));
    }
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(&path, out);
}

/// 近 7 天各来源各几次。次数多的在前；同数按固定次序，界面才不会每次刷新都跳。
pub fn origin_summary(rows: &[(u64, LaunchSource)], now_ms: u64) -> (u64, Vec<OriginCount>) {
    const ORDER: [LaunchSource; 4] = [
        LaunchSource::Boot,
        LaunchSource::Manual,
        LaunchSource::Update,
        LaunchSource::Elevated,
    ];
    let mut counts = [0u64; 4];
    for (ms, src) in rows {
        // 时间被往回调过时记录会比「现在」还晚，算不出真实间隔，一律不计。
        if *ms > now_ms || now_ms - *ms > ORIGIN_WINDOW_MS {
            continue;
        }
        if let Some(idx) = ORDER.iter().position(|kind| kind == src) {
            counts[idx] += 1;
        }
    }
    let total = counts.iter().sum();
    let mut mix: Vec<OriginCount> = ORDER
        .iter()
        .enumerate()
        .filter(|(idx, _)| counts[*idx] > 0)
        .map(|(idx, kind)| OriginCount {
            source: kind.source(),
            count: counts[idx],
        })
        .collect();
    mix.sort_by(|a, b| b.count.cmp(&a.count));
    (total, mix)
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

/// 第二次启动发来的请求。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeKind {
    /// 用户点开的：把窗口叫出来
    User,
    /// 登录自启那一份：只记一笔，不许抢焦点
    Login,
}

impl MergeKind {
    /// 桥接与界面共用的来源名。别在两端各写一套字符串——写歪一处，界面就不认。
    pub fn source(self) -> &'static str {
        match self {
            MergeKind::User => "user",
            MergeKind::Login => "login",
        }
    }

    fn line(self) -> &'static str {
        match self {
            MergeKind::User => REQUEST_RAISE,
            MergeKind::Login => REQUEST_LOGIN,
        }
    }
}

/// 只认这两句，其余（探活、空连接、乱码）一律当没听见。
fn parse_request(line: &str) -> Option<MergeKind> {
    match line.trim() {
        "raise" => Some(MergeKind::User),
        "login" => Some(MergeKind::Login),
        _ => None,
    }
}

/// 这次启动该对已有实例说什么。
fn request_of(intent: Intent) -> MergeKind {
    if intent.raise {
        MergeKind::User
    } else {
        MergeKind::Login
    }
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

/// 把这次启动告诉已有实例。返回是否真的送达。
///
/// 送不达也要退出：闸门已经被别人握着，这一份再开就是第二个 Dockio 了。
fn ask_holder(kind: MergeKind) -> bool {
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
    stream.write_all(kind.line().as_bytes()).is_ok()
}

/// 一次被合并掉的重复启动。序号、来源、两个时间、有没有把窗口叫出来，
/// 都留着：界面摊开看的就是这几项，缺一项就得回去翻日志。
#[derive(Debug, Clone, Copy)]
struct MergeEntry {
    seq: u64,
    kind: MergeKind,
    at: Instant,
    /// 墙钟毫秒。`Instant` 只能算「多久以前」，摊开时要能说「几点几分」。
    wall_ms: u64,
}

/// 墙钟毫秒。系统时间被调早也不 panic（算不出来就当 0）。
fn wall_ms_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// 记一笔合并：总数、最近一次的时间、以及最近几次的来源。返回这是第几次。
fn note_merged(kind: MergeKind, at: Instant) -> u64 {
    let seq = MERGED.fetch_add(1, Ordering::Relaxed) + 1;
    let wall_ms = wall_ms_now();
    if let Ok(mut last) = LAST_MERGE.lock() {
        *last = Some(at);
    }
    if let Ok(mut log) = MERGES.lock() {
        push_recent(
            &mut log,
            MergeEntry {
                seq,
                kind,
                at,
                wall_ms,
            },
        );
    }
    // 落盘是「下次开机还能对账」的唯一来源；写不进去也不影响这一次的界面。
    append_run_entry(RunEntry { wall_ms, kind });
    seq
}

/// 最近几次按时间倒序，只留 `RECENT_LIMIT` 条（旧的从尾部丢）。
fn push_recent(log: &mut VecDeque<MergeEntry>, entry: MergeEntry) {
    log.push_front(entry);
    while log.len() > RECENT_LIMIT {
        log.pop_back();
    }
}

/// 盘上一次运行的一块流水。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunBlock {
    /// 这次运行是什么时候起来的（墙钟毫秒）。
    pub started_ms: u64,
    /// 按发生顺序，最旧的在前。
    pub entries: Vec<RunEntry>,
    /// 这次运行是怎么结束的。没有这一笔就是「没走到收尾就被掐了」——
    /// 被强制结束、崩溃、断电都长这样，而用户最想知道的正是这一个。
    pub ended: Option<RunEnd>,
}

/// 一次运行自己的收尾记录。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunEnd {
    pub wall_ms: u64,
    pub kind: ExitKind,
}

/// 一条落在盘上的合并记录。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunEntry {
    pub wall_ms: u64,
    pub kind: MergeKind,
}

/// 运行是怎么结束的。四种正常收尾各自成类，剩下的全归「没记上」。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitKind {
    /// 用户自己关窗口 / 托盘里退出。
    Normal,
    /// 装完更新后重启：旧进程把控制权交给新版本。
    Update,
    /// 提权重启：交出闸门，新的一份带管理员权限顶上。
    Elevated,
    /// 自己崩了。发布构建 `panic = "abort"`，钩子是唯一还能留话的地方。
    Panic,
}

impl ExitKind {
    fn source(self) -> &'static str {
        match self {
            ExitKind::Normal => "normal",
            ExitKind::Update => "update",
            ExitKind::Elevated => "elevated",
            ExitKind::Panic => "panic",
        }
    }

    /// 只认这四种写法：别的都是手改或旧版本，当成「没有记录」比猜一个更诚实。
    fn parse(text: &str) -> Option<Self> {
        match text.trim() {
            "normal" => Some(ExitKind::Normal),
            "update" => Some(ExitKind::Update),
            "elevated" => Some(ExitKind::Elevated),
            "panic" => Some(ExitKind::Panic),
            _ => None,
        }
    }
}

fn parse_source(text: &str) -> Option<MergeKind> {
    match text.trim() {
        "user" => Some(MergeKind::User),
        "login" => Some(MergeKind::Login),
        _ => None,
    }
}

/// 解析流水文件。认不出的行一律跳过——半截写入、手改过、旧格式都不该让程序开不了机。
pub fn parse_runs(text: &str) -> Vec<RunBlock> {
    let mut blocks: Vec<RunBlock> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("R ") {
            if let Ok(ms) = rest.trim().parse::<u64>() {
                blocks.push(RunBlock {
                    started_ms: ms,
                    entries: Vec::new(),
                    ended: None,
                });
            }
        } else if let Some(rest) = line.strip_prefix("E ") {
            let mut parts = rest.split('\t');
            let (Some(ms), Some(reason)) = (parts.next(), parts.next()) else {
                continue;
            };
            let (Ok(ms), Some(kind)) = (ms.trim().parse::<u64>(), ExitKind::parse(reason)) else {
                continue;
            };
            if let Some(block) = blocks.last_mut() {
                block.ended = Some(RunEnd { wall_ms: ms, kind });
            }
        } else if let Some(rest) = line.strip_prefix("M ") {
            let mut parts = rest.split('\t');
            let (Some(ms), Some(src)) = (parts.next(), parts.next()) else {
                continue;
            };
            let (Ok(ms), Some(kind)) = (ms.trim().parse::<u64>(), parse_source(src)) else {
                continue;
            };
            // 记录落在所属的块里；没有块头的记录是残片，丢掉。
            if let Some(block) = blocks.last_mut() {
                block.entries.push(RunEntry {
                    wall_ms: ms,
                    kind,
                });
            }
        }
    }
    blocks
}

/// 写回时的裁剪：只留最后 `RUN_LOG_BLOCKS` 块，每块只留最后 `RUN_LOG_RECORDS` 条。
pub fn format_runs(blocks: &[RunBlock]) -> String {
    let mut out = String::new();
    let keep = blocks.len().saturating_sub(RUN_LOG_BLOCKS);
    for block in &blocks[keep..] {
        out.push_str(&format!("R {}\n", block.started_ms));
        let start = block.entries.len().saturating_sub(RUN_LOG_RECORDS);
        for entry in &block.entries[start..] {
            out.push_str(&format!("M {}\t{}\n", entry.wall_ms, entry.kind.source()));
        }
        if let Some(end) = block.ended {
            out.push_str(&format!("E {}\t{}\n", end.wall_ms, end.kind.source()));
        }
    }
    out
}

fn run_log_path(dir: &Path) -> PathBuf {
    dir.join(RUN_LOG_FILE)
}

/// 收尾只记一次。更新重启和提权重启都会走到「退出」那条路，后写的那一笔会把
/// 真结局盖成「正常退出」——用户下次开机就以为自己是手动关的。
static EXIT_NOTED: AtomicBool = AtomicBool::new(false);

/// 记下这一次是怎么结束的。只有真正持闸门的那一份才记：被合并掉的第二份
/// 退出不是「Dockio 关了」，记上就把上一块流水写脏。
pub fn note_exit(kind: ExitKind) {
    if !PRIMARY.load(Ordering::Relaxed) {
        return;
    }
    if EXIT_NOTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let Some(dir) = instance_dir() else {
        return;
    };
    let path = run_log_path(&dir);
    let text = format!("E {}\t{}\n", wall_ms_now(), kind.source());
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = file.write_all(text.as_bytes());
    }
}

/// 读盘 → 取出「上次运行」那一块 → 把文件重写成「上一块 + 本次块头」。
///
/// 读失败、写失败都只影响「上次运行」这一栏，绝不能因此不开机：这里一律吞掉错误。
fn start_run_log() -> Option<RunBlock> {
    let dir = instance_dir()?;
    let path = run_log_path(&dir);
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let mut blocks = parse_runs(&text);
    let prev = blocks.pop();
    let started_ms = wall_ms_now();
    let mut out = String::new();
    if let Some(block) = &prev {
        out.push_str(&format_runs(std::slice::from_ref(block)));
    }
    out.push_str(&format!("R {started_ms}\n"));
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(&path, out);
    prev
}

/// 追加一条合并记录，并把文件裁回「两块 × 每块 20 条」上限。
fn append_run_entry(entry: RunEntry) {
    let Some(dir) = instance_dir() else {
        return;
    };
    let path = run_log_path(&dir);
    let text = format!("M {}\t{}\n", entry.wall_ms, entry.kind.source());
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = file.write_all(text.as_bytes());
    }
    // 合并次数本身不多，但文件是追加写：不裁的话它会一直长。
    if let Ok(current) = std::fs::read_to_string(&path) {
        let capped = format_runs(&parse_runs(&current));
        if capped.len() != current.len() {
            let _ = std::fs::write(&path, capped);
        }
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
    Merged { reached: bool },
    /// 带活来的提权副本：不参与单实例
    Helper,
}

/// 过闸门。返回 `Merged` 就不要再往下启动了。
pub fn enter(intent: Intent, source: LaunchSource) -> Gate {
    if intent.kind == IntentKind::Helper {
        eprintln!("dockio: 这一份带活来（提权副本），不占单实例闸门");
        return Gate::Helper;
    }

    if !take_gate() {
        if intent.kind != IntentKind::Handoff {
            let kind = request_of(intent);
            let reached = ask_holder(kind);
            // 「送不达」和「送到了」在这里必须分开说：前者是静默退出（旧版本或刚被杀），
            // 后者是窗口真的被叫出来了。日志混成一句，排障时就只能靠猜。
            eprintln!(
                "dockio: 已有一个 Dockio 在运行（送达={reached}，来源={}），这一份退出",
                kind.source()
            );
            return Gate::Merged { reached };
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
    // 来源先记：这是「这一份是谁拉起来的」，闸门立住之后界面就会来问。
    if let Ok(mut slot) = LAUNCH_ORIGIN.lock() {
        *slot = Some(source);
    }
    record_launch(source);
    // 唯一实例起来时换一块新的流水：上一块留下来给界面当「上次运行」。
    let previous = start_run_log();
    if let Ok(mut slot) = PREV_RUN.lock() {
        *slot = previous;
    }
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

/// 在后台接受第二次启动的请求：`raise` 把主窗口拿出来，`login` 只记账不抢焦点。
///
/// 两种情况都要发回执事件——用户点了图标、窗口被叫出来，界面得能在顶部说一句
/// 「这次启动合并到这里了」，否则「只允许一个实例」跟软件抽风看起来一模一样。
pub fn serve(listener: TcpListener, app: tauri::AppHandle) {
    use tauri::Emitter;

    std::thread::spawn(move || loop {
        let Ok((mut stream, _)) = listener.accept() else {
            continue;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_millis(800)));
        let mut buf = [0u8; 64];
        let read = stream.read(&mut buf).unwrap_or(0);
        let line = String::from_utf8_lossy(&buf[..read]).to_string();
        let Some(kind) = parse_request(&line) else {
            continue;
        };
        note_merged(kind, Instant::now());
        let _ = app.emit(
            MERGED_EVENT,
            MergedEvent {
                source: kind.source(),
                total: MERGED.load(Ordering::Relaxed),
            },
        );
        if kind == MergeKind::User {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || crate::platform::tray::show_main(&handle));
        }
    });
}

/// 合并回执的载荷。`source` 与 `InstanceState.recent[].source` 用同一套名字。
#[derive(Debug, Clone, serde::Serialize)]
pub struct MergedEvent {
    /// `user` / `login`
    pub source: &'static str,
    /// 本次运行累计合并次数
    pub total: u64,
}

/// 最近一次合并。
#[derive(Debug, Clone, serde::Serialize)]
pub struct MergeRecord {
    /// 本次运行的第几次（从 1 起）。界面上的序号与日志对得上。
    pub seq: u64,
    pub source: &'static str,
    pub ago_ms: u64,
    /// 墙钟毫秒，界面自己按本地格式成「几点几分」。
    pub at_ms: u64,
    /// 有没有把窗口叫到前台。登录自启那一份没有。
    pub raised: bool,
}

/// 上次运行那一段流水，给界面「上次运行」那一栏用。
#[derive(Debug, Clone, serde::Serialize)]
pub struct PreviousRun {
    /// 上次运行是什么时候起来的。
    pub started_ms: u64,
    /// 按时间倒序，最多 `PREV_DISPLAY_LIMIT` 条。
    pub records: Vec<PrevRecord>,
    /// 上次是怎么结束的；null 表示没来得及记——被强制结束、断电都长这样。
    pub ended: Option<PrevEnd>,
    /// 上次跑了多久（从起来到收尾）。没有收尾就是 null——结束时间不知道，
    /// 时长也就无从谈起，宁可空着也不拿「现在」去凑。
    pub duration_ms: Option<u64>,
}

/// 上次运行的收尾方式。
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct PrevEnd {
    /// `normal` / `update` / `elevated`。
    pub kind: &'static str,
    pub at_ms: u64,
}

/// 上次运行里的一条合并。
#[derive(Debug, Clone, serde::Serialize)]
pub struct PrevRecord {
    pub source: &'static str,
    pub at_ms: u64,
    /// 与本次的 `raised` 同一个口径：登录自启为 false。
    pub raised: bool,
}

fn previous_run_view(block: &RunBlock) -> PreviousRun {
    let records = block
        .entries
        .iter()
        .rev()
        .take(PREV_DISPLAY_LIMIT)
        .map(|entry| PrevRecord {
            source: entry.kind.source(),
            at_ms: entry.wall_ms,
            raised: entry.kind == MergeKind::User,
        })
        .collect();
    PreviousRun {
        started_ms: block.started_ms,
        records,
        ended: block.ended.map(|end| PrevEnd {
            kind: end.kind.source(),
            at_ms: end.wall_ms,
        }),
        // 跨运行的时长只能靠墙钟：用户中途改过系统时间就会算出「负时长」，
        // 那种情况不是「跑了 0 秒」，是算不出来——留空。
        duration_ms: block
            .ended
            .and_then(|end| end.wall_ms.checked_sub(block.started_ms)),
    }
}

/// 最近 `BURST_WINDOW_MS` 内用户自己点开的次数。
///
/// 「点了没反应又点」和「开机自启一次」在总数上长得一样，只有按来源和时间窗看
/// 才分得开：后者永远是 login，前者会在十分钟里连着来好几条 user。
/// 时间被往回调时记录会比「现在」还晚，那种算不出来真实间隔，一律不计。
fn burst_count(entries: &VecDeque<MergeEntry>, now_ms: u64) -> u64 {
    entries
        .iter()
        .filter(|entry| {
            entry.kind == MergeKind::User
                && entry.wall_ms <= now_ms
                && now_ms - entry.wall_ms <= BURST_WINDOW_MS
        })
        .count() as u64
}

/// 近 7 天里某个来源起来了多少次。
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct OriginCount {
    /// `boot` / `manual` / `update` / `elevated`
    pub source: &'static str,
    pub count: u64,
}

/// 界面要看的单实例状态：这一份是不是唯一的那个、本次运行合并过几次、最近几次从哪来。
#[derive(Debug, Clone, serde::Serialize)]
pub struct InstanceState {
    pub primary: bool,
    pub merged: u64,
    pub last_merge_ago_ms: Option<u64>,
    pub handoff_waited_ms: Option<u64>,
    /// 最近几次合并，按时间倒序（最多 `RECENT_LIMIT` 条）。
    pub recent: Vec<MergeRecord>,
    /// 上一次运行的流水；没有（首次运行）就是 null。
    pub previous: Option<PreviousRun>,
    /// 10 分钟内用户自己点开的次数。
    pub burst: u64,
    /// 这一份进程是谁拉起来的；除了闸门持有者之外不会有人问，问不到就是 null。
    pub origin: Option<&'static str>,
    /// 近 7 天各来源各几次，次数多的在前。
    pub origins: Vec<OriginCount>,
    /// 近 7 天一共起来几次。
    pub origins_total: u64,
}

pub fn instance_state() -> InstanceState {
    let last_merge_ago_ms = LAST_MERGE
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref().map(|at| at.elapsed().as_millis() as u64));
    let now_ms = wall_ms_now();
    let (recent, burst) = MERGES
        .lock()
        .map(|log| {
            let recent = log
                .iter()
                .map(|entry| MergeRecord {
                    seq: entry.seq,
                    source: entry.kind.source(),
                    ago_ms: u64::try_from(entry.at.elapsed().as_millis()).unwrap_or(u64::MAX),
                    at_ms: entry.wall_ms,
                    raised: entry.kind == MergeKind::User,
                })
                .collect();
            (recent, burst_count(&log, now_ms))
        })
        .unwrap_or_default();
    let previous = PREV_RUN
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref().map(previous_run_view));
    let origin = LAUNCH_ORIGIN.lock().ok().and_then(|slot| *slot);
    // 一周的账每次读盘：文件最多 200 行，比在内存里另存一份再对时省心。
    let (origins_total, origins) = match instance_dir() {
        Some(dir) => {
            let text = std::fs::read_to_string(origin_log_path(&dir)).unwrap_or_default();
            origin_summary(&parse_origins(&text), now_ms)
        }
        None => (0, Vec::new()),
    };
    InstanceState {
        primary: PRIMARY.load(Ordering::Relaxed),
        merged: MERGED.load(Ordering::Relaxed),
        last_merge_ago_ms,
        handoff_waited_ms: HANDOFF_WAITED_MS.lock().ok().and_then(|slot| *slot),
        recent,
        previous,
        burst,
        origin: origin.map(|kind| kind.source()),
        origins,
        origins_total,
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
    fn only_the_two_requests_count() {
        assert_eq!(parse_request("raise\n"), Some(MergeKind::User));
        assert_eq!(parse_request("raise"), Some(MergeKind::User));
        // 登录自启那一份也要被记住：它不该抢焦点，但不等于「没发生过」。
        assert_eq!(parse_request("login\n"), Some(MergeKind::Login));
        // 探活、别的请求、大小写不同一律不认。
        assert_eq!(parse_request(""), None);
        assert_eq!(parse_request("raise-later"), None);
        assert_eq!(parse_request("RAISE"), None);
        assert_eq!(parse_request("login user"), None);
    }

    #[test]
    fn request_line_roundtrips_through_the_parser() {
        // 发出去的每一句都必须能被自己认回来，否则第二份等于对着墙喊。
        for kind in [MergeKind::User, MergeKind::Login] {
            assert_eq!(parse_request(kind.line()), Some(kind));
        }
        assert_eq!(MergeKind::User.source(), "user");
        assert_eq!(MergeKind::Login.source(), "login");
        assert_eq!(request_of(intent(&[])), MergeKind::User);
        assert_eq!(request_of(intent(&["--autostart"])), MergeKind::Login);
    }

    #[test]
    fn recent_merges_keep_newest_first_and_stop_at_the_limit() {
        let base = Instant::now();
        let mut log: VecDeque<MergeEntry> = VecDeque::new();
        for i in 0..12u64 {
            let kind = if i % 2 == 0 {
                MergeKind::User
            } else {
                MergeKind::Login
            };
            push_recent(
                &mut log,
                MergeEntry {
                    seq: i + 1,
                    kind,
                    at: base + Duration::from_millis(i * 100),
                    wall_ms: 1_000 * (i + 1),
                },
            );
        }
        assert_eq!(log.len(), RECENT_LIMIT, "只留最近 {RECENT_LIMIT} 条");
        // 最新一条在最前：第 12 次（seq=12）是登录自启。
        assert_eq!(log.front().map(|e| (e.seq, e.kind)), Some((12, MergeKind::Login)));
        assert_eq!(
            log.back().map(|e| e.seq),
            Some(3),
            "被丢掉的应该是最旧的两条（seq 1、2）"
        );
        // 序号与墙钟必须跟着条目走：摊开看时序号错位就等于把人指错。
        assert_eq!(log.back().map(|e| e.wall_ms), Some(3_000));
    }

    #[test]
    fn endpoint_file_lives_in_app_data() {
        let path = instance_file_path(Path::new(r"C:\data\com.dockio.desktop"));
        assert!(path.ends_with(ENDPOINT_FILE), "{path:?}");
    }

    #[test]
    fn run_log_roundtrips_through_parse_and_format() {
        let text = "R 1000\nM 1100\tuser\nM 1200\tlogin\nR 2000\nM 2100\tuser\n";
        let blocks = parse_runs(text);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].started_ms, 1000);
        assert_eq!(blocks[0].entries.len(), 2);
        assert_eq!(blocks[1].entries, vec![RunEntry { wall_ms: 2100, kind: MergeKind::User }]);
        // 写回去必须能被自己再读一遍：格式变了等于下次开机丢光。
        assert_eq!(parse_runs(&format_runs(&blocks)), blocks);
    }

    #[test]
    fn exit_line_roundtrips_and_marks_the_reason() {
        let text = "R 1000\nM 1100\tuser\nE 1900\tupdate\nR 2000\n";
        let blocks = parse_runs(text);
        assert_eq!(
            blocks[0].ended,
            Some(RunEnd {
                wall_ms: 1900,
                kind: ExitKind::Update
            })
        );
        assert_eq!(blocks[1].ended, None, "还在跑的这一块当然没有收尾");
        assert_eq!(parse_runs(&format_runs(&blocks)), blocks);
    }

    #[test]
    fn a_run_without_an_exit_line_reads_as_unrecorded() {
        // 被强制结束、崩溃、断电都长这样：只有块头没有收尾。这一栏必须留空，
        // 不能默认填成「正常退出」——那等于替用户把崩溃说成他自己关的。
        let blocks = parse_runs("R 1000\nM 1100\tuser\n");
        assert_eq!(blocks[0].ended, None);
        let view = previous_run_view(&blocks[0]);
        assert!(view.ended.is_none());
    }

    #[test]
    fn unknown_exit_reason_is_skipped_not_guessed() {
        let blocks = parse_runs("R 1000\nE 1900\tcrashed\nR 2000\nE 2900\tnormal\n");
        assert_eq!(blocks[0].ended, None, "认不出的结局不许猜成正常退出");
        assert_eq!(blocks[1].ended.map(|e| e.kind), Some(ExitKind::Normal));
        assert!(parse_runs("E 1900\tnormal\n").is_empty(), "没有块头的收尾是残片");
    }

    #[test]
    fn previous_run_view_carries_how_it_ended() {
        let block = RunBlock {
            started_ms: 5_000,
            entries: vec![RunEntry { wall_ms: 5_100, kind: MergeKind::User }],
            ended: Some(RunEnd {
                wall_ms: 9_000,
                kind: ExitKind::Elevated,
            }),
        };
        let view = previous_run_view(&block);
        let ended = view.ended.expect("结局要带出来");
        assert_eq!(ended.kind, "elevated");
        assert_eq!(ended.at_ms, 9_000);
        assert_eq!(view.duration_ms, Some(4_000), "跑了四秒");
    }

    #[test]
    fn a_crash_leaves_a_panic_ending() {
        // 发布构建 abort 之前钩子照样跑：崩溃必须落成 panic，不能和「被掐掉」混成一团。
        let blocks = parse_runs("R 1000\nE 1900\tpanic\n");
        assert_eq!(blocks[0].ended.map(|e| e.kind), Some(ExitKind::Panic));
        assert_eq!(previous_run_view(&blocks[0]).ended.map(|e| e.kind), Some("panic"));
    }

    #[test]
    fn duration_is_unknown_without_an_ending() {
        // 没写收尾 = 结束时间不明，时长不能拿「现在」去凑。
        let block = RunBlock {
            started_ms: 5_000,
            entries: Vec::new(),
            ended: None,
        };
        assert_eq!(previous_run_view(&block).duration_ms, None);
    }

    #[test]
    fn a_clock_rewind_makes_the_duration_unknown_not_zero() {
        // 用户中途把时间往回调过：算出来是负的，那种情况不是「跑了 0 秒」。
        let block = RunBlock {
            started_ms: 9_000,
            entries: Vec::new(),
            ended: Some(RunEnd {
                wall_ms: 5_000,
                kind: ExitKind::Normal,
            }),
        };
        let view = previous_run_view(&block);
        assert_eq!(view.duration_ms, None);
        assert_eq!(view.ended.map(|e| e.at_ms), Some(5_000), "结局本身仍然照实说");
    }

    #[test]
    fn run_log_skips_garbage_instead_of_failing_to_start() {
        // 半截写入、手改、旧格式、没有块头的孤立记录，全都只是「读不到」。
        let text = "garbage\nR abc\nM 1200\nM 1300\tweird\nM 1400\tuser\nR 2000\nM 2100\tuser\n";
        let blocks = parse_runs(text);
        assert_eq!(blocks.len(), 1, "只有一个块头是合法的：{blocks:?}");
        assert_eq!(blocks[0].started_ms, 2000);
        assert_eq!(blocks[0].entries.len(), 1);
        assert!(parse_runs("").is_empty());
    }

    #[test]
    fn run_log_keeps_only_last_two_blocks_and_caps_entries() {
        let mut blocks = Vec::new();
        for run in 0..4u64 {
            blocks.push(RunBlock {
                started_ms: run * 1000,
                entries: (0..(RUN_LOG_RECORDS as u64 + 5))
                    .map(|i| RunEntry {
                        wall_ms: run * 1000 + i,
                        kind: if i % 2 == 0 {
                            MergeKind::User
                        } else {
                            MergeKind::Login
                        },
                    })
                    .collect(),
                ended: None,
            });
        }
        let kept = parse_runs(&format_runs(&blocks));
        assert_eq!(kept.len(), RUN_LOG_BLOCKS, "文件里只该留最后两块");
        assert_eq!(kept[1].started_ms, 3000);
        assert_eq!(kept[1].entries.len(), RUN_LOG_RECORDS, "每块只留最后 20 条");
        // 留下的是新的那 20 条，不是最旧的 20 条。
        assert_eq!(kept[1].entries.last().map(|e| e.wall_ms), Some(3024));
    }

    #[test]
    fn previous_run_view_is_newest_first_and_marks_focus() {
        let block = RunBlock {
            started_ms: 5_000,
            entries: vec![
                RunEntry { wall_ms: 5_100, kind: MergeKind::Login },
                RunEntry { wall_ms: 5_200, kind: MergeKind::User },
            ],
            ended: None,
        };
        let view = previous_run_view(&block);
        assert_eq!(view.started_ms, 5_000);
        assert_eq!(view.records[0].at_ms, 5_200, "最新的在前");
        assert_eq!(view.records[0].source, "user");
        assert!(view.records[0].raised);
        assert!(!view.records[1].raised, "登录自启那条不算叫了窗口");
    }

    #[test]
    fn previous_run_view_stops_at_the_display_limit() {
        let block = RunBlock {
            started_ms: 1,
            entries: (0..PREV_DISPLAY_LIMIT as u64 + 7)
                .map(|i| RunEntry { wall_ms: 100 + i, kind: MergeKind::User })
                .collect(),
            ended: None,
        };
        assert_eq!(previous_run_view(&block).records.len(), PREV_DISPLAY_LIMIT);
    }

    #[test]
    fn burst_counts_only_user_picks_inside_the_window() {
        let base = Instant::now();
        let now = 1_000_000u64;
        let entry = |seq: u64, kind: MergeKind, wall_ms: u64| MergeEntry {
            seq,
            kind,
            at: base,
            wall_ms,
        };
        let log: VecDeque<MergeEntry> = VecDeque::from(vec![
            entry(5, MergeKind::User, now + 10_000),
            entry(4, MergeKind::User, now - BURST_WINDOW_MS - 1), // 刚出窗口
            entry(3, MergeKind::Login, now - 1_000), // 登录自启不算「点了没反应」
            entry(2, MergeKind::User, now - 5_000),  // 窗口内
            entry(1, MergeKind::User, now - 60_000), // 窗口内
        ]);
        assert_eq!(burst_count(&log, now), 2);
    }

    #[test]
    fn launch_source_roundtrips_through_the_tally() {
        let rows = [
            (1_000u64, LaunchSource::Boot),
            (2_000, LaunchSource::Manual),
            (3_000, LaunchSource::Update),
            (4_000, LaunchSource::Elevated),
        ];
        let text: String = rows
            .iter()
            .map(|(ms, src)| format_origin(*ms, *src))
            .collect();
        assert_eq!(parse_origins(&text), rows.to_vec());
    }

    #[test]
    fn unknown_launch_source_line_is_skipped_not_guessed() {
        // 旧版本写的 `--autostart` 时代没有来源，手改过的行也不该让程序开不了机。
        let text = "1000\tboot\n2000\n3000\twindows-service\n4000\tmanual\n";
        assert_eq!(
            parse_origins(text),
            vec![(1_000, LaunchSource::Boot), (4_000, LaunchSource::Manual)]
        );
    }

    #[test]
    fn the_origin_mix_covers_the_last_seven_days_only() {
        let now = 100 * ORIGIN_WINDOW_MS;
        let rows = vec![
            (now - 1_000, LaunchSource::Boot),
            (now - ORIGIN_WINDOW_MS, LaunchSource::Boot), // 正好压线：算在内
            (now - ORIGIN_WINDOW_MS - 1, LaunchSource::Boot), // 刚出窗口
            (now - 2_000, LaunchSource::Manual),
            (now - 3_000, LaunchSource::Manual),
            (now - 4_000, LaunchSource::Manual),
            (now + 5_000, LaunchSource::Update), // 时间被往回调过：算不出间隔
        ];
        let (total, mix) = origin_summary(&rows, now);
        assert_eq!(total, 5);
        assert_eq!(mix.len(), 2);
        assert_eq!(mix[0].source, "manual", "次数多的在前");
        assert_eq!(mix[0].count, 3);
        assert_eq!(mix[1].source, "boot");
        assert_eq!(mix[1].count, 2);
    }

    #[test]
    fn same_count_origins_keep_a_stable_order() {
        // 界面上这一行每次刷新都在换位置，比不显示更糟，所以同数按固定次序。
        let now = 10 * ORIGIN_WINDOW_MS;
        let rows = vec![
            (now - 1, LaunchSource::Elevated),
            (now - 2, LaunchSource::Boot),
            (now - 3, LaunchSource::Update),
            (now - 4, LaunchSource::Manual),
        ];
        let sources: Vec<&str> = origin_summary(&rows, now)
            .1
            .iter()
            .map(|row| row.source)
            .collect();
        assert_eq!(sources, vec!["boot", "manual", "update", "elevated"]);
    }

    #[test]
    fn the_source_picker_prefers_what_the_user_actually_did() {
        // 提权 > 更新 > 开机 > 手动：前两个都是用户点的按钮，不该记成系统行为。
        assert_eq!(
            pick_launch_source(true, true, true),
            LaunchSource::Elevated
        );
        assert_eq!(pick_launch_source(true, true, false), LaunchSource::Update);
        assert_eq!(pick_launch_source(true, false, false), LaunchSource::Boot);
        assert_eq!(pick_launch_source(false, false, false), LaunchSource::Manual);
    }
}
