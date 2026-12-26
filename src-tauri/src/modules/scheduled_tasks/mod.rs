// Scheduled Tasks: enumeration of the Task Scheduler folder tree, plus the two
// write paths the page offers - enable/disable and run now.
//
// Read path: ITaskService -> Connect (local, empty credentials) -> GetFolder("\\")
// -> recursively walk ITaskFolderCollection / IRegisteredTaskCollection.
//
// Write path: GetFolder(folder of the full path) -> GetTask(leaf) ->
// put_Enabled / Run. Both re-read the task afterwards and report what the
// scheduler says now: a task whose XML is read-only, or whose account the
// caller cannot touch, accepts nothing and must not be reported as changed.

use serde::Serialize;
use thiserror::Error;
use windows::core::{BSTR, GUID, Interface};
use windows::Win32::Foundation::VARIANT_BOOL;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::TaskScheduler::{
    IExecAction, IRegisteredTask, ITaskFolder, ITaskService, TASK_STATE_DISABLED, TASK_STATE_QUEUED,
    TASK_STATE_READY, TASK_STATE_RUNNING,
};
use windows::Win32::System::Variant::{VARIANT, VT_I4};

/// CLSID of the Task Scheduler 2.0 service, read off the machine rather than
/// remembered: `HKCR\Schedule.Service\CLSID` reports
/// {0f87369f-a4e5-4cfc-bd3e-73e6154572dd} with InprocServer32 taskschd.dll.
/// The lookalike ...4cf7-bd36-4847a0d09e82 is not registered here and makes
/// CoCreateInstance answer REGDB_E_CLASSNOTREG (0x80040154).
const CLSID_CTASK_SERVICE: GUID = GUID::from_u128(0x0f87369f_a4e5_4cfc_bd3e_73e6154572dd);

/// One registered scheduled task surfaced to the frontend.
#[derive(Debug, Clone, Serialize)]
pub struct ScheduledTask {
    /// Task display name (leaf).
    pub name: String,
    /// Full registered path, e.g. `\Microsoft\Windows\WinRM\...`.
    pub path: String,
    /// State: Disabled | Queued | Ready | Running | Unknown.
    pub state: String,
    /// Whether the task is enabled.
    pub enabled: bool,
    /// Who owns the registration, read off its security descriptor
    /// (`SYSTEM`, `Administrators`, `TrustedInstaller`, a user SID, …).
    pub owner: String,
    /// True when this session cannot write the task as it stands: the owner is
    /// one of the machine accounts and Dockio is not elevated. Derived from the
    /// owner plus elevation, not from the folder name.
    pub needs_admin: bool,
    /// 这条任务实际拉起的可执行文件名（小写，如 `msedge.exe`），取自第一个
    /// ExecAction 的 Path。动作可能是 COM 处理器、发邮件、弹消息，只有
    /// ExecAction 才有可执行文件；一条任务挂多个动作时取第一个能归一出名字的。
    /// 归一口径与开机账共用 `boot_perf::image_of`，两侧各写一遍必漂移。
    pub exec_image: Option<String>,
}

#[derive(Debug, Error)]
pub enum ScheduledTaskError {
    #[error("COM activate failed: {0}")]
    Com(String),
    #[error("Task Scheduler call failed: {0}")]
    Scheduler(String),
}

/// RAII COM apartment initializer for the calling thread (mirrors search_index).
struct ComGuard;

impl ComGuard {
    fn init() -> Result<Self, ScheduledTaskError> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        hr.ok().map_err(|e| ScheduledTaskError::Com(e.message()))?;
        Ok(Self)
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

fn state_name(state: windows::Win32::System::TaskScheduler::TASK_STATE) -> String {
    match state {
        TASK_STATE_DISABLED => "Disabled",
        TASK_STATE_QUEUED => "Queued",
        TASK_STATE_READY => "Ready",
        TASK_STATE_RUNNING => "Running",
        _ => "Unknown",
    }
    .to_string()
}

fn bstr_to_string(b: &BSTR) -> String {
    String::from_utf16_lossy(b)
}

/// Read the owner out of the task's SDDL.
///
/// `IRegisteredTask::GetSecurityDescriptor` answers SDDL such as
/// `O:SY G:SY D:(A;;…`; the `O:` field is the owner. Well-known aliases are
/// spelled out because the bar has to name who holds the registration.
fn owner_of(task: &IRegisteredTask) -> String {
    let sddl = match unsafe { task.GetSecurityDescriptor(0x0000_0001) } {
        Ok(b) => bstr_to_string(&b),
        Err(_) => return "unknown".to_string(),
    };
    let rest = match sddl.split("O:").nth(1) {
        Some(r) => r,
        None => return "unknown".to_string(),
    };
    let alias = rest.split_whitespace().next().unwrap_or("").trim();
    if alias.is_empty() {
        return "unknown".to_string();
    }
    // A literal SID (a user or service account) is resolved to its name; the
    // bar has to say who owns the registration, not print an S-1-5-…
    if alias.starts_with("S-") {
        return crate::modules::user_profiles::lookup_account(alias).unwrap_or_else(|| alias.to_string());
    }
    match alias {
        "SY" => "SYSTEM".to_string(),
        "BA" => "Administrators".to_string(),
        "BU" => "Users".to_string(),
        "AU" => "Authenticated Users".to_string(),
        "CO" => "Creator Owner".to_string(),
        "LS" => "Local Service".to_string(),
        "NS" => "Network Service".to_string(),
        "TI" => "TrustedInstaller".to_string(),
        "DA" => "Domain Admins".to_string(),
        "LA" => "Local Administrator".to_string(),
        other => other.to_string(),
    }
}

/// Machine accounts: writing their tasks needs an elevated session.
fn owner_needs_admin(owner: &str) -> bool {
    matches!(
        owner,
        "SYSTEM" | "Administrators" | "TrustedInstaller" | "Local Service" | "Network Service"
    ) || owner.starts_with("NT SERVICE\\")
        || owner.starts_with("NT AUTHORITY\\")
}

pub(crate) fn is_elevated() -> bool {
    crate::modules::namespace_icons::is_elevated()
}

/// Build a VT_I4 VARIANT used as a collection index.
fn index_variant(index: i32) -> VARIANT {
    let mut v = VARIANT::default();
    unsafe {
        let inner = &mut *v.Anonymous.Anonymous;
        inner.vt = VT_I4;
        inner.Anonymous.lVal = index;
    }
    v
}

/// 任务实际拉起哪个程序。取第一个能解析出镜像名的 ExecAction：
/// 动作可以是 COM 处理器 / 发邮件 / 弹消息，只有 ExecAction 才有 Path；
/// 一条任务也可能挂多个动作。命令行归一交给 `boot_perf::image_of`，
/// 与开机账的口径同源。
fn exec_image_of(task: &IRegisteredTask) -> Option<String> {
    let definition = unsafe { task.Definition() }.ok()?;
    let actions = unsafe { definition.Actions() }.ok()?;
    let mut count: i32 = 0;
    unsafe { actions.Count(&mut count) }.ok()?;
    for i in 1..=count {
        let action = match unsafe { actions.get_Item(i) } {
            Ok(a) => a,
            Err(_) => continue,
        };
        // 动作可能是 COM 处理器 / 发邮件 / 弹消息，只有 ExecAction 才有 Path。
        let exec: IExecAction = match action.cast() {
            Ok(e) => e,
            Err(_) => continue,
        };
        let mut path = BSTR::new();
        if unsafe { exec.Path(&mut path) }.is_err() {
            continue;
        }
        if let Some(image) = crate::modules::boot_perf::image_of(&bstr_to_string(&path)) {
            return Some(image);
        }
    }
    None
}

fn collect_tasks(folder: &ITaskFolder, out: &mut Vec<ScheduledTask>, elevated: bool) {
    // TASK_ENUM_HIDDEN (1): the default flag hides every task marked hidden,
    // which is most of the ones Windows ships. What the caller may *read* is
    // still decided by the task's own ACL, so a standard session sees fewer
    // tasks than the Task Scheduler GUI running elevated — the count line has
    // to be read as "what this account can see", not "what the machine has".
    const ENUM_HIDDEN: i32 = 1;

    // Direct tasks in this folder. Task Scheduler collections are 1-based:
    // `Item(0)` fails, so a 0..count loop silently drops the first task of every
    // folder (measured here: 100 of 220 rows).
    if let Ok(tasks) = unsafe { folder.GetTasks(ENUM_HIDDEN) } {
        let count = unsafe { tasks.Count() }.unwrap_or(0);
        for i in 1..=count {
            let var = index_variant(i);
            let task: IRegisteredTask = match unsafe { tasks.get_Item(&var) } {
                Ok(t) => t,
                Err(_) => continue,
            };

            let name = unsafe { task.Name() }.map(|b| bstr_to_string(&b)).unwrap_or_default();
            let path = unsafe { task.Path() }.map(|b| bstr_to_string(&b)).unwrap_or_default();
            let state = unsafe { task.State() }
                .map(state_name)
                .unwrap_or_else(|_| "Unknown".to_string());
            let enabled = unsafe { task.Enabled() }.map(|b| b.0 != 0).unwrap_or(false);
            let owner = owner_of(&task);
            let exec_image = exec_image_of(&task);

            out.push(ScheduledTask {
                name,
                path,
                state,
                enabled,
                needs_admin: owner_needs_admin(&owner) && !elevated,
                owner,
                exec_image,
            });
        }
    }

    // Recurse into child folders; a denied subfolder simply contributes nothing.
    // 1-based as well, and losing the first subfolder of every folder costs a
    // whole subtree, not a row.
    if let Ok(folders) = unsafe { folder.GetFolders(ENUM_HIDDEN) } {
        let count = unsafe { folders.Count() }.unwrap_or(0);
        for i in 1..=count {
            let var = index_variant(i);
            let sub: ITaskFolder = match unsafe { folders.get_Item(&var) } {
                Ok(f) => f,
                Err(_) => continue,
            };
            collect_tasks(&sub, out, elevated);
        }
    }
}

/// Connect to the local Task Scheduler.
fn connect() -> Result<ITaskService, ScheduledTaskError> {
    let service: ITaskService = unsafe { CoCreateInstance(&CLSID_CTASK_SERVICE, None, CLSCTX_ALL) }
        .map_err(|e| ScheduledTaskError::Com(e.message()))?;

    let empty = VARIANT::default();
    unsafe { service.Connect(&empty, &empty, &empty, &empty) }
        .map_err(|e| ScheduledTaskError::Scheduler(e.message()))?;

    Ok(service)
}

/// Split `\Folder\Sub\Task` into (`\Folder\Sub`, `Task`).
///
/// The registered path always separates folder and leaf at the last backslash,
/// and the root folder is a single backslash (not empty), which `GetFolder`
/// requires.
pub(crate) fn split_path(full: &str) -> Result<(String, String), ScheduledTaskError> {
    let trimmed = full.trim();
    if !trimmed.starts_with('\\') {
        return Err(ScheduledTaskError::Scheduler(format!(
            "任务路径必须以反斜杠开头：{full}"
        )));
    }
    match trimmed.rfind('\\') {
        Some(idx) if idx + 1 < trimmed.len() => {
            let folder = &trimmed[..idx];
            let folder = if folder.is_empty() {
                "\\".to_string()
            } else {
                folder.to_string()
            };
            Ok((folder, trimmed[idx + 1..].to_string()))
        }
        _ => Err(ScheduledTaskError::Scheduler(format!(
            "任务路径缺少任务名：{full}"
        ))),
    }
}

/// Connect to the local Task Scheduler and enumerate every registered task.
pub fn query() -> Result<Vec<ScheduledTask>, ScheduledTaskError> {
    let _guard = ComGuard::init()?;
    let service = connect()?;
    let elevated = is_elevated();

    let root = unsafe { service.GetFolder(&BSTR::from("\\")) }
        .map_err(|e| ScheduledTaskError::Scheduler(e.message()))?;

    let mut out: Vec<ScheduledTask> = Vec::new();
    collect_tasks(&root, &mut out, elevated);

    out.sort_by(|a, b| {
        a.path
            .to_lowercase()
            .cmp(&b.path.to_lowercase())
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(out)
}

/// What the caller got for its click: the flag before, the flag after, and the
/// scheduler's own state word for the task.
#[derive(Debug, Clone, Serialize)]
pub struct TaskStateOutcome {
    /// Full registered path (`\Folder\Task`).
    pub path: String,
    /// Whether the task was enabled before the call.
    pub enabled_before: bool,
    /// Whether the task is enabled according to the re-read.
    pub enabled_after: bool,
    /// Scheduler state word after the call (`Ready`, `Disabled`, `Running`, …).
    pub state_after: String,
    /// True only when the re-read shows the flag the caller asked for.
    pub applied: bool,
}

/// What a "run now" left behind.
#[derive(Debug, Clone, Serialize)]
pub struct TaskRunOutcome {
    pub path: String,
    /// Scheduler state word after the request (`Running` when accepted).
    pub state_after: String,
}

/// Why a task write did not happen, in a code the frontend can translate.
///
/// `code` is one of `denied | not_found | invalid_path | disabled | failed`;
/// `detail` only ever carries the scheduler's own words.
#[derive(Debug, Clone, Serialize)]
pub struct TaskWriteFailure {
    pub code: String,
    pub detail: String,
}

impl TaskWriteFailure {
    fn new(code: &str, detail: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            detail: detail.into(),
        }
    }
}

/// Worker panics and anything that arrives as a plain string land in `failed`.
impl From<String> for TaskWriteFailure {
    fn from(detail: String) -> Self {
        Self::new("failed", detail)
    }
}

/// Map an HRESULT to the code the bar will show a sentence for.
fn code_of(hr: i32) -> &'static str {
    match hr as u32 {
        0x8007_0005 => "denied",
        0x8004_1305 => "denied",
        0x8007_0002 | 0x8007_0003 => "not_found",
        0x8004_130F => "not_found",
        0x8004_1309 => "not_found",
        _ => "failed",
    }
}

fn fail(e: windows::core::Error, what: &str) -> TaskWriteFailure {
    TaskWriteFailure::new(code_of(e.code().0), format!("{what}：{}", e.message()))
}

/// Open one task by folder + leaf, with the failure codes the bar expects.
fn open(
    service: &ITaskService,
    folder: &str,
    leaf: &str,
) -> Result<IRegisteredTask, TaskWriteFailure> {
    let dir: ITaskFolder = unsafe { service.GetFolder(&BSTR::from(folder)) }
        .map_err(|e| fail(e, &format!("打不开任务文件夹 {folder}")))?;
    unsafe { dir.GetTask(&BSTR::from(leaf)) }
        .map_err(|e| fail(e, &format!("找不到任务 {leaf}")))
}

fn task_state(task: &IRegisteredTask) -> String {
    unsafe { task.State() }
        .map(state_name)
        .unwrap_or_else(|_| "Unknown".to_string())
}

/// Enable or disable a task by its full registered path, then re-read it.
pub fn set_enabled(full_path: &str, enabled: bool) -> Result<TaskStateOutcome, TaskWriteFailure> {
    let (folder, leaf) = split_path(full_path)
        .map_err(|_| TaskWriteFailure::new("invalid_path", full_path.to_string()))?;
    let _guard = ComGuard::init().map_err(|e| TaskWriteFailure::new("failed", e.to_string()))?;
    let service = connect().map_err(|e| TaskWriteFailure::new("failed", e.to_string()))?;

    let task = open(&service, &folder, &leaf)?;
    let before = unsafe { task.Enabled() }.map(|b| b.0 != 0).unwrap_or(false);

    if before == enabled {
        return Ok(TaskStateOutcome {
            path: full_path.to_string(),
            enabled_before: before,
            enabled_after: before,
            state_after: task_state(&task),
            applied: true,
        });
    }

    let flag = if enabled {
        VARIANT_BOOL(-1)
    } else {
        VARIANT_BOOL(0)
    };
    unsafe { task.SetEnabled(flag) }
        .map_err(|e| fail(e, "写入任务启用状态被拒绝"))?;

    let after = unsafe { task.Enabled() }.map(|b| b.0 != 0).unwrap_or(before);

    Ok(TaskStateOutcome {
        path: full_path.to_string(),
        enabled_before: before,
        enabled_after: after,
        state_after: task_state(&task),
        applied: after == enabled,
    })
}

/// Ask the scheduler to start a task now, then report its state.
pub fn run_now(full_path: &str) -> Result<TaskRunOutcome, TaskWriteFailure> {
    let (folder, leaf) = split_path(full_path)
        .map_err(|_| TaskWriteFailure::new("invalid_path", full_path.to_string()))?;
    let _guard = ComGuard::init().map_err(|e| TaskWriteFailure::new("failed", e.to_string()))?;
    let service = connect().map_err(|e| TaskWriteFailure::new("failed", e.to_string()))?;

    let task = open(&service, &folder, &leaf)?;
    if !unsafe { task.Enabled() }.map(|b| b.0 != 0).unwrap_or(false) {
        return Err(TaskWriteFailure::new("disabled", full_path.to_string()));
    }

    unsafe { task.Run(&VARIANT::default()) }.map_err(|e| fail(e, "启动任务被拒绝"))?;

    Ok(TaskRunOutcome {
        path: full_path.to_string(),
        state_after: task_state(&task),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_folder_and_leaf() {
        assert_eq!(
            split_path("\\Microsoft\\Windows\\UpdateOrchestrator\\Schedule Scan").unwrap(),
            (
                "\\Microsoft\\Windows\\UpdateOrchestrator".to_string(),
                "Schedule Scan".to_string()
            )
        );
        assert_eq!(
            split_path("\\Dockio Probe").unwrap(),
            ("\\".to_string(), "Dockio Probe".to_string())
        );
    }

    #[test]
    fn rejects_paths_without_a_leaf() {
        for bad in ["", "Microsoft\\Windows", "\\", "\\\\"] {
            assert!(split_path(bad).is_err(), "{bad} must not split");
        }
    }

    /// Read the real scheduler and print who owns the first rows. Ignored by
    /// default; run with `--ignored --nocapture` to prove the owner column is
    /// live data and not something the page invented.
    #[ignore]
    #[test]
    fn reads_owner_and_admin_flag() {
        let rows = query().expect("query");
        println!("tasks: {}", rows.len());
        for t in rows.iter().take(6) {
            println!("{} | owner={} | needs_admin={}", t.path, t.owner, t.needs_admin);
        }
        println!(
            "machine-owned: {}",
            rows.iter().filter(|t| t.needs_admin).count()
        );
        let mut tops: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
        for t in &rows {
            let top = t
                .path
                .strip_prefix('\\')
                .and_then(|r| r.split('\\').next())
                .unwrap_or("");
            *tops.entry(top.to_string()).or_insert(0) += 1;
        }
        println!("top folders: {tops:?}");
        assert!(!rows.is_empty(), "the scheduler returned no tasks");
        assert!(
            rows.iter().any(|t| t.owner != "unknown"),
            "no owner resolved, the security descriptor read is broken"
        );
    }

    /// Real create / disable / enable / run / delete of a task this test owns.
    /// Ignored by default: it touches the Task Scheduler, which no other test
    /// should. The task is named after the probe so a leftover is obvious.
    #[ignore]
    #[test]
    fn drives_a_throwaway_task() {
        use std::process::Command;

        const NAME: &str = "Dockio Probe Task";
        let full = format!("\\{NAME}");

        let created = Command::new("schtasks")
            .args([
                "/Create", "/TN", NAME, "/TR", "cmd /c exit 0", "/SC", "ONCE", "/ST", "23:59",
                "/F",
            ])
            .output()
            .expect("schtasks create");
        assert!(
            created.status.success(),
            "create failed: {}",
            String::from_utf8_lossy(&created.stderr)
        );

        let off = set_enabled(&full, false).expect("disable");
        println!("disabled: {:?}", off);
        assert!(off.applied && !off.enabled_after && off.enabled_before);

        let refused = run_now(&full).expect_err("a disabled task must not run");
        assert_eq!(refused.code, "disabled", "{refused:?}");

        let on = set_enabled(&full, true).expect("enable");
        assert!(on.applied && on.enabled_after);

        let ran = run_now(&full).expect("run");
        println!("ran: {:?}", ran);

        let deleted = Command::new("schtasks")
            .args(["/Delete", "/TN", NAME, "/F"])
            .output()
            .expect("schtasks delete");
        assert!(
            deleted.status.success(),
            "delete failed: {}",
            String::from_utf8_lossy(&deleted.stderr)
        );
    }
}
