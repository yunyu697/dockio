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
use windows::core::{BSTR, GUID};
use windows::Win32::Foundation::VARIANT_BOOL;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::TaskScheduler::{
    IRegisteredTask, ITaskFolder, ITaskService, TASK_STATE_DISABLED, TASK_STATE_QUEUED,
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

fn collect_tasks(folder: &ITaskFolder, out: &mut Vec<ScheduledTask>) {
    // Direct tasks in this folder.
    if let Ok(tasks) = unsafe { folder.GetTasks(0) } {
        let count = unsafe { tasks.Count() }.unwrap_or(0);
        for i in 0..count {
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

            out.push(ScheduledTask {
                name,
                path,
                state,
                enabled,
            });
        }
    }

    // Recurse into child folders; a denied subfolder simply contributes nothing.
    if let Ok(folders) = unsafe { folder.GetFolders(0) } {
        let count = unsafe { folders.Count() }.unwrap_or(0);
        for i in 0..count {
            let var = index_variant(i);
            let sub: ITaskFolder = match unsafe { folders.get_Item(&var) } {
                Ok(f) => f,
                Err(_) => continue,
            };
            collect_tasks(&sub, out);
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

    let root = unsafe { service.GetFolder(&BSTR::from("\\")) }
        .map_err(|e| ScheduledTaskError::Scheduler(e.message()))?;

    let mut out: Vec<ScheduledTask> = Vec::new();
    collect_tasks(&root, &mut out);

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

fn lookup(
    service: &ITaskService,
    folder: &str,
    leaf: &str,
) -> Result<IRegisteredTask, ScheduledTaskError> {
    let dir: ITaskFolder = unsafe { service.GetFolder(&BSTR::from(folder)) }.map_err(|e| {
        ScheduledTaskError::Scheduler(format!("打不开任务文件夹 {folder}：{}", e.message()))
    })?;
    unsafe { dir.GetTask(&BSTR::from(leaf)) }
        .map_err(|e| ScheduledTaskError::Scheduler(format!("找不到任务 {leaf}：{}", e.message())))
}

fn find_row(service: &ITaskService, full: &str) -> Option<ScheduledTask> {
    let root = unsafe { service.GetFolder(&BSTR::from("\\")) }.ok()?;
    let mut rows = Vec::new();
    collect_tasks(&root, &mut rows);
    rows.into_iter()
        .find(|t| t.path.eq_ignore_ascii_case(full))
}

/// Enable or disable a task by its full registered path, then re-read it.
pub fn set_enabled(full_path: &str, enabled: bool) -> Result<TaskStateOutcome, ScheduledTaskError> {
    let (folder, leaf) = split_path(full_path)?;
    let _guard = ComGuard::init()?;
    let service = connect()?;

    let before_row = find_row(&service, full_path)
        .ok_or_else(|| ScheduledTaskError::Scheduler(format!("找不到任务 {full_path}")))?;
    let before = before_row.enabled;

    if before == enabled {
        return Ok(TaskStateOutcome {
            path: full_path.to_string(),
            enabled_before: before,
            enabled_after: before,
            state_after: before_row.state,
            applied: true,
        });
    }

    let task = lookup(&service, &folder, &leaf)?;
    let flag = if enabled {
        VARIANT_BOOL(-1)
    } else {
        VARIANT_BOOL(0)
    };
    unsafe { task.SetEnabled(flag) }.map_err(|e| {
        ScheduledTaskError::Scheduler(format!(
            "写入任务启用状态被拒绝：{}（该任务可能由系统保护，或需要以管理员身份运行 Dockio）",
            e.message()
        ))
    })?;

    let after_row = find_row(&service, full_path)
        .ok_or_else(|| ScheduledTaskError::Scheduler(format!("找不到任务 {full_path}")))?;

    Ok(TaskStateOutcome {
        path: full_path.to_string(),
        enabled_before: before,
        enabled_after: after_row.enabled,
        state_after: after_row.state,
        applied: after_row.enabled == enabled,
    })
}

/// Ask the scheduler to start a task now, then report its state.
pub fn run_now(full_path: &str) -> Result<TaskRunOutcome, ScheduledTaskError> {
    let (folder, leaf) = split_path(full_path)?;
    let _guard = ComGuard::init()?;
    let service = connect()?;

    let task = lookup(&service, &folder, &leaf)?;
    if unsafe { task.Enabled() }.map(|b| b.0 == 0).unwrap_or(false) {
        return Err(ScheduledTaskError::Scheduler(
            "这个任务当前是禁用状态，先启用再运行".into(),
        ));
    }

    unsafe { task.Run(&VARIANT::default()) }.map_err(|e| {
        ScheduledTaskError::Scheduler(format!(
            "启动任务被拒绝：{}（该任务可能由系统保护，或需要以管理员身份运行 Dockio）",
            e.message()
        ))
    })?;

    let after_row = find_row(&service, full_path)
        .ok_or_else(|| ScheduledTaskError::Scheduler(format!("找不到任务 {full_path}")))?;

    Ok(TaskRunOutcome {
        path: full_path.to_string(),
        state_after: after_row.state,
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

        let refused = run_now(&full).unwrap_err().to_string();
        assert!(refused.contains("禁用"), "{refused}");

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
