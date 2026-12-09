// Scheduled Tasks: read-only enumeration of the Task Scheduler folder tree.
//
// Path: ITaskService -> Connect (local, empty credentials) -> GetFolder("\")
// -> recursively walk ITaskFolderCollection / IRegisteredTaskCollection.
// Only read properties (name, path, state, enabled flag) are surfaced; tasks
// are never started, disabled, enabled or removed from this module.

use serde::Serialize;
use thiserror::Error;
use windows::core::{BSTR, GUID};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::TaskScheduler::{
    IRegisteredTask, ITaskFolder, ITaskService, TASK_STATE_DISABLED, TASK_STATE_QUEUED,
    TASK_STATE_READY, TASK_STATE_RUNNING,
};
use windows::Win32::System::Variant::{VARIANT, VT_I4};

/// CLSID_CTaskService (Task Scheduler 2.0), verified against TaskScheduler.idl.
const CLSID_CTASK_SERVICE: GUID = GUID::from_u128(0x0f87369f_a4e5_4cf7_bd36_4847a0d09e82);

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

/// Connect to the local Task Scheduler and enumerate every registered task.
pub fn query() -> Result<Vec<ScheduledTask>, ScheduledTaskError> {
    let _guard = ComGuard::init()?;

    let service: ITaskService = unsafe { CoCreateInstance(&CLSID_CTASK_SERVICE, None, CLSCTX_ALL) }
        .map_err(|e| ScheduledTaskError::Com(e.message()))?;

    let empty = VARIANT::default();
    unsafe { service.Connect(&empty, &empty, &empty, &empty) }
        .map_err(|e| ScheduledTaskError::Scheduler(e.message()))?;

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
