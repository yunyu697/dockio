// F-02: Windows Search index monitor and controlled rebuild.
//
// Path: ISearchManager -> GetCatalog("SystemIndex") -> ISearchCatalogManager.
// Read ops: GetCatalogStatus / NumberOfItems / NumberOfItemsToIndex and the
// Windows.edb file size. Write ops: Reindex (full re-crawl) and Reset
// (database rebuild, last resort). ReindexSearchRoot is kept for a future
// per-root incremental option.

use serde::Serialize;
use thiserror::Error;
use windows::core::{GUID, PCWSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::Search::{
    ISearchCatalogManager, ISearchManager, CatalogStatus,
    CATALOG_STATUS_FULL_CRAWL, CATALOG_STATUS_IDLE, CATALOG_STATUS_INCREMENTAL_CRAWL,
    CATALOG_STATUS_PAUSED, CATALOG_STATUS_PROCESSING_NOTIFICATIONS,
    CATALOG_STATUS_RECOVERING, CATALOG_STATUS_SHUTTING_DOWN,
};

/// Search index status snapshot returned to the frontend.
#[derive(Debug, Clone, Serialize)]
pub struct SearchIndexInfo {
    /// Size of Windows.edb in bytes; `None` when it could not be read
    /// (typically Access denied for a non-elevated process).
    pub edb_size_bytes: Option<i64>,
    /// Number of indexed items.
    pub item_count: i32,
    /// Items still queued to index (incremental + notification + high priority).
    pub items_to_index: i32,
    /// Catalog status: Idle | Paused | Recovering | FullCrawl |
    /// IncrementalCrawl | ProcessingNotifications | ShuttingDown.
    pub status: String,
}

/// Rebuild granularity exposed to the bridge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RebuildMode {
    /// Reindex all URLs; old data is replaced incrementally.
    Reindex,
    /// Rebuild the catalog database (last resort, needs elevation).
    Reset,
}

impl RebuildMode {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "reindex" => Some(Self::Reindex),
            "reset" => Some(Self::Reset),
            _ => None,
        }
    }
}

#[derive(Debug, Error)]
pub enum SearchIndexError {
    #[error("COM activate failed: {0}")]
    Com(String),
    #[error("Win32 call failed: {0}")]
    Win32(String),
}

/// CLSID_CSearchManager (verified against SearchApi.idl / SearchAPI.h).
const CLSID_CSEARCH_MANAGER: GUID = GUID::from_values(
    0x7D096C5F,
    0xAC08,
    0x4F1F,
    [0xBE, 0xB7, 0x5C, 0x22, 0xC5, 0x17, 0xCE, 0x39],
);

fn status_name(status: CatalogStatus) -> String {
    match status {
        CATALOG_STATUS_IDLE => "Idle",
        CATALOG_STATUS_PAUSED => "Paused",
        CATALOG_STATUS_RECOVERING => "Recovering",
        CATALOG_STATUS_FULL_CRAWL => "FullCrawl",
        CATALOG_STATUS_INCREMENTAL_CRAWL => "IncrementalCrawl",
        CATALOG_STATUS_PROCESSING_NOTIFICATIONS => "ProcessingNotifications",
        CATALOG_STATUS_SHUTTING_DOWN => "ShuttingDown",
        _ => "Unknown",
    }
    .to_string()
}

/// RAII COM apartment initializer for the calling thread. Pairs
/// `CoInitializeEx` with `CoUninitialize` so background/spawn_blocking
/// threads can safely call the Search COM API. Without this, `CoCreateInstance`
/// on a non-initialized apartment can block or behave unpredictably.
struct ComGuard;

impl ComGuard {
    fn init() -> Result<Self, SearchIndexError> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        hr.ok().map_err(|e| SearchIndexError::Com(e.message()))?;
        Ok(Self)
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

/// Activate the Search manager and open the SystemIndex catalog.
fn open_catalog() -> Result<ISearchCatalogManager, SearchIndexError> {
    // SAFETY: COM object lifetime is bound to the returned interface; the
    // manager is kept alive by the catalog's reference chain.
    let manager: ISearchManager = unsafe {
        CoCreateInstance(&CLSID_CSEARCH_MANAGER, None, CLSCTX_ALL)
    }
    .map_err(|e| SearchIndexError::Com(e.message()))?;

    let catalog_name: Vec<u16> = "SystemIndex".encode_utf16().chain([0u16]).collect();
    // SAFETY: `catalog_name` outlives the call; pointer is valid for the duration.
    let catalog = unsafe { manager.GetCatalog(PCWSTR::from_raw(catalog_name.as_ptr())) }
        .map_err(|e| SearchIndexError::Win32(e.message()))?;

    Ok(catalog)
}

/// Path of the search index database.
fn edb_path() -> std::path::PathBuf {
    let program_data = std::env::var("ProgramData").unwrap_or_else(|_| "C:\\ProgramData".into());
    std::path::Path::new(&program_data)
        .join("Microsoft")
        .join("Search")
        .join("Data")
        .join("Applications")
        .join("Windows")
        .join("Windows.edb")
}

/// Size of Windows.edb. `None` when the file cannot be read.
///
/// A standard user is denied on `ProgramData\Microsoft\Search\Data`; the old
/// `unwrap_or(0)` turned that into "0 B" next to "1,011,263 items indexed" and
/// let rules treat an unmeasured index as a genuinely empty one.
fn edb_size_bytes() -> Option<i64> {
    std::fs::metadata(edb_path()).ok().map(|m| m.len() as i64)
}

/// Query current index size, item counts and catalog status.
pub fn query() -> Result<SearchIndexInfo, SearchIndexError> {
    let _guard = ComGuard::init()?;
    let catalog = open_catalog()?;

    let mut status = CatalogStatus::default();
    let mut paused_reason = Default::default();
    // SAFETY: out-params are valid mutable references for the call.
    unsafe { catalog.GetCatalogStatus(&mut status, &mut paused_reason) }
        .map_err(|e| SearchIndexError::Win32(e.message()))?;

    let item_count = unsafe { catalog.NumberOfItems() }
        .map_err(|e| SearchIndexError::Win32(e.message()))?;

    let mut incremental = 0;
    let mut notification = 0;
    let mut high_priority = 0;
    unsafe {
        catalog.NumberOfItemsToIndex(&mut incremental, &mut notification, &mut high_priority)
    }
    .map_err(|e| SearchIndexError::Win32(e.message()))?;

    Ok(SearchIndexInfo {
        edb_size_bytes: edb_size_bytes(),
        item_count,
        items_to_index: incremental + notification + high_priority,
        status: status_name(status),
    })
}

/// Trigger a rebuild. `Reset` is the destructive last resort and requires
/// elevation; the caller (UI / scheduler) is responsible for confirmation.
pub fn rebuild(mode: RebuildMode) -> Result<(), SearchIndexError> {
    let _guard = ComGuard::init()?;
    let catalog = open_catalog()?;
    match mode {
        RebuildMode::Reindex => unsafe { catalog.Reindex() }
            .map_err(|e| SearchIndexError::Win32(e.message()))?,
        RebuildMode::Reset => unsafe { catalog.Reset() }
            .map_err(|e| SearchIndexError::Win32(e.message()))?,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 读不到就是 `None`，不能落成 0：非提权读 `ProgramData\Microsoft\Search\Data`
    /// 会被拒，旧实现回 0，界面就成了「Windows.edb 0 B / 已索引 101 万项」。
    /// 真机对照：文件能读时给出 metadata 的长度，读不到时是 `None`。
    #[test]
    fn edb_size_is_none_when_unreadable_never_zero() {
        let path = edb_path();
        match std::fs::metadata(&path) {
            Ok(meta) => assert_eq!(edb_size_bytes(), Some(meta.len() as i64)),
            Err(err) => {
                assert_eq!(edb_size_bytes(), None, "unreadable stat must not turn into 0 ({err})");
            }
        }
    }
}
