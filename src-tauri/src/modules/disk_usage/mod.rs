// Disk usage: walk a drive or folder once, keep the tree in memory, and hand the
// UI one level at a time.
//
// Two constraints shape this module:
//
// 1. The full tree never goes to the frontend — a used C: has over a million
//    files. The UI asks for one directory level per request, so payloads stay
//    in the low kilobytes.
// 2. The map is drawn *while* the walk runs and grows as data arrives, so the
//    tree has to be readable mid-scan. The arena therefore lives behind a mutex
//    that is held only long enough to splice in one directory, never for the
//    whole walk.
//
// A node's `size` counts only the files directly inside it. Subtree totals are
// summed when a level is requested: that keeps the writer cheap (no ancestor
// update per file) and lets a half-built tree be sliced exactly like a finished
// one.
//
// Read-only: entries are stat'ed, never opened for writing or deleted.

use serde::Serialize;
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, State};

/// Files we are willing to stat in one scan. Beyond this the walk stops and the
/// result is flagged as truncated, so a huge tree cannot hang the app.
const MAX_FILES: u64 = 2_000_000;
/// Directories we keep. Guards the arena against pathological trees.
const MAX_NODES: usize = 400_000;
/// Deeper than this is either a loop or something we do not want to model.
const MAX_DEPTH: usize = 64;
/// Progress event cadence.
const PROGRESS_EVERY: Duration = Duration::from_millis(200);
/// Directories that never belong in a "what is eating my disk" answer.
const SKIP_NAMES: [&str; 6] = [
    "System Volume Information",
    "$Recycle.Bin",
    "$WinREAgent",
    "Config.Msi",
    "Recovery",
    "$SysReset",
];

/// Why the walk ended. The UI has to say "you stopped it" and "it hit the cap"
/// differently — both leave a partial tree, but only one needs no action from
/// the user, and calling a manual stop "cap reached" is simply wrong.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    /// Walked everything it was allowed to.
    None,
    /// The user pressed Stop.
    Cancelled,
    /// Hit `MAX_FILES`.
    Files,
    /// Hit `MAX_NODES`.
    Nodes,
    /// Ran past `MAX_DEPTH` somewhere and left that subtree out.
    Depth,
}

impl StopReason {
    fn incomplete(self) -> bool {
        !matches!(self, StopReason::None)
    }
}

struct Node {
    name: String,
    /// Bytes of the files sitting directly in this directory.
    size: u64,
    /// Files sitting directly in this directory.
    files: u32,
    parent: u32,
    children: Vec<u32>,
}

/// The live tree. Every field is read or written under the state mutex.
struct Live {
    nodes: Vec<Node>,
    root_path: String,
    denied: u32,
    stop: StopReason,
    /// Files counted so far across the whole walk.
    files: u64,
    elapsed_ms: u64,
    finished: bool,
}

#[derive(Clone, Copy, Default)]
struct Totals {
    bytes: u64,
    files: u64,
    dirs: u64,
}

impl Live {
    fn new(root: &Path) -> Self {
        Self {
            nodes: vec![Node {
                name: root.to_string_lossy().to_string(),
                size: 0,
                files: 0,
                parent: 0,
                children: Vec::new(),
            }],
            root_path: root.to_string_lossy().to_string(),
            denied: 0,
            stop: StopReason::None,
            files: 0,
            elapsed_ms: 0,
            finished: false,
        }
    }

    /// Bytes/files under `id`, plus how many directories sit below it. Walks the
    /// subtree once, so answering a level costs about the size of that level.
    fn subtree(&self, id: u32) -> Totals {
        let mut total = Totals::default();
        let mut stack = vec![(id, false)];
        while let Some((cur, below)) = stack.pop() {
            let Some(node) = self.nodes.get(cur as usize) else {
                continue;
            };
            total.bytes = total.bytes.saturating_add(node.size);
            total.files = total.files.saturating_add(node.files as u64);
            if below {
                total.dirs += 1;
            }
            for &child in &node.children {
                stack.push((child, true));
            }
        }
        total
    }

    /// Absolute path of a node, rebuilt from its parent chain.
    fn path_of(&self, mut id: u32) -> String {
        let mut parts: Vec<&str> = Vec::new();
        while id != 0 {
            let Some(node) = self.nodes.get(id as usize) else {
                break;
            };
            parts.push(node.name.as_str());
            id = node.parent;
        }
        let mut out = self.root_path.clone();
        for part in parts.iter().rev() {
            if !out.ends_with('\\') {
                out.push('\\');
            }
            out.push_str(part);
        }
        out
    }
}

/// Shared between the scanner thread and every command.
pub struct DiskUsageState {
    live: Arc<Mutex<Option<Live>>>,
    cancel: Arc<Mutex<Arc<AtomicBool>>>,
    running: Arc<AtomicBool>,
}

impl Default for DiskUsageState {
    fn default() -> Self {
        Self {
            live: Arc::new(Mutex::new(None)),
            cancel: Arc::new(Mutex::new(Arc::new(AtomicBool::new(false)))),
            running: Arc::new(AtomicBool::new(false)),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DriveEntry {
    /// `C:\` — the value the UI passes back to `disk_usage_scan`.
    pub root: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SliceChild {
    pub id: u32,
    pub name: String,
    pub size: u64,
    pub files: u32,
    pub dirs: u32,
    pub has_children: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Crumb {
    pub id: u32,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct LevelSlice {
    pub id: u32,
    pub name: String,
    pub path: String,
    pub size: u64,
    pub files: u32,
    pub dirs: u32,
    /// Bytes and files sitting directly in this directory, i.e. not in any child.
    /// The map draws them as their own block: on a drive root that is often the
    /// biggest single chunk (pagefile, hiberfil), and hiding it would make the
    /// picture lie.
    pub own_size: u64,
    pub own_files: u32,
    /// Direct children, largest first, capped at the requested `top`.
    pub children: Vec<SliceChild>,
    /// Everything past the cap, folded into one "other" bucket.
    pub other_count: u32,
    pub other_size: u64,
    pub crumbs: Vec<Crumb>,
    /// True while the walk is still adding to this tree, so the UI knows the
    /// numbers are live rather than final.
    pub scanning: bool,
    pub stop_reason: StopReason,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScanDone {
    pub root: String,
    pub total_bytes: u64,
    pub files: u64,
    pub dirs: u64,
    pub denied: u32,
    /// `none` only when the whole walk ran to the end.
    pub stop_reason: StopReason,
    pub elapsed_ms: u64,
}

/// Snapshot of whatever the backend is doing, so a view that was unmounted mid
/// scan can re-attach instead of showing "start scan" over a running walk.
#[derive(Debug, Clone, Serialize)]
pub struct ScanStatus {
    pub running: bool,
    pub root: String,
    pub scanned: u64,
    pub bytes: u64,
    pub finished: bool,
    pub stop_reason: StopReason,
    pub elapsed_ms: u64,
    pub denied: u32,
    pub dirs: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScanProgress {
    pub scanned: u64,
    pub bytes: u64,
    pub current: String,
    pub elapsed_ms: u64,
}

fn skip_dir(name: &str) -> bool {
    SKIP_NAMES.iter().any(|s| s.eq_ignore_ascii_case(name))
}

/// Walk `root`, splicing each directory into `live` as it is read. Heavy — the
/// caller must run this off the main thread.
fn walk(
    root: &Path,
    cancel: Arc<AtomicBool>,
    live: Arc<Mutex<Option<Live>>>,
    progress: impl Fn(ScanProgress),
) {
    let started = Instant::now();
    let mut total_bytes: u64 = 0;
    let mut last_emit = Instant::now();
    // Folders left out because they sat past `MAX_DEPTH`. Counted rather than
    // flagged immediately: the walk keeps going, and only the final state needs
    // to admit that something was skipped.
    let mut depth_cut: u32 = 0;

    // Breadth-first, not depth-first: the map is drawn while the walk runs, and a
    // breadth-first order keeps the shallow levels complete first, so the picture
    // is meaningful from the first seconds instead of showing one deep corner.
    // (path, node id, depth)
    let mut queue: VecDeque<(PathBuf, u32, usize)> = VecDeque::from([(root.to_path_buf(), 0, 0)]);

    while let Some((dir, node, depth)) = queue.pop_front() {
        if cancel.load(Ordering::Relaxed) {
            if let Ok(mut guard) = live.lock() {
                if let Some(t) = guard.as_mut() {
                    t.stop = StopReason::Cancelled;
                }
            }
            break;
        }

        // Cheap cap check: one short lock, no work held.
        let (nodes_full, files_full) = match live.lock() {
            Ok(guard) => match guard.as_ref() {
                Some(t) => (t.nodes.len() >= MAX_NODES, t.files >= MAX_FILES),
                None => break,
            },
            Err(_) => break,
        };
        if nodes_full || files_full {
            if let Ok(mut guard) = live.lock() {
                if let Some(t) = guard.as_mut() {
                    t.stop = if nodes_full {
                        StopReason::Nodes
                    } else {
                        StopReason::Files
                    };
                }
            }
            break;
        }

        let read = match fs::read_dir(&dir) {
            Ok(read) => read,
            // Locked or denied folders are expected (System32, other profiles):
            // count them and move on rather than failing the whole scan.
            Err(_) => {
                if let Ok(mut guard) = live.lock() {
                    if let Some(t) = guard.as_mut() {
                        t.denied += 1;
                    }
                }
                continue;
            }
        };

        // Read the directory *outside* the lock: this is the slow part, and the
        // UI must keep slicing the tree while it happens.
        let mut files: Vec<(String, u64)> = Vec::new();
        let mut subdirs: Vec<(String, PathBuf)> = Vec::new();
        let mut denied: u32 = 0;

        for item in read.flatten() {
            let name = item.file_name().to_string_lossy().to_string();
            // Both calls read the attributes that the directory enumeration already
            // returned, so they cost no extra trip to the filesystem. Asking for a
            // fresh `symlink_metadata` per entry instead measurably throttles the
            // walk to a few hundred files a second on a busy drive.
            let Ok(kind) = item.file_type() else {
                denied += 1;
                continue;
            };
            // Reparse points (symlinks, junctions) are skipped outright: following
            // them double-counts files or walks into an endless loop.
            if kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                if skip_dir(&name) {
                    continue;
                }
                if depth + 1 > MAX_DEPTH {
                    depth_cut += 1;
                    continue;
                }
                subdirs.push((name, item.path()));
            } else if kind.is_file() {
                let len = item.metadata().map(|m| m.len()).unwrap_or(0);
                files.push((name, len));
            }
        }

        let dir_files = files.len() as u64;
        let dir_bytes: u64 = files.iter().map(|(_, len)| *len).sum();

        // One short lock to splice this directory in.
        let mut children: Vec<(u32, PathBuf)> = Vec::new();
        {
            let Ok(mut guard) = live.lock() else { break };
            let Some(t) = guard.as_mut() else { break };
            t.denied += denied;
            t.files += dir_files;
            total_bytes = total_bytes.saturating_add(dir_bytes);

            if let Some(entry) = t.nodes.get_mut(node as usize) {
                entry.size = entry.size.saturating_add(dir_bytes);
                entry.files = entry.files.saturating_add(dir_files as u32);
            }
            for (name, path) in subdirs {
                if t.nodes.len() >= MAX_NODES {
                    t.stop = StopReason::Nodes;
                    break;
                }
                let id = t.nodes.len() as u32;
                t.nodes.push(Node {
                    name,
                    size: 0,
                    files: 0,
                    parent: node,
                    children: Vec::new(),
                });
                if let Some(entry) = t.nodes.get_mut(node as usize) {
                    entry.children.push(id);
                }
                children.push((id, path));
            }
            t.elapsed_ms = started.elapsed().as_millis() as u64;
        }

        for (id, path) in children {
            queue.push_back((path, id, depth + 1));
        }

        let now = Instant::now();
        if now.duration_since(last_emit) >= PROGRESS_EVERY {
            last_emit = now;
            progress(ScanProgress {
                scanned: live
                    .lock()
                    .ok()
                    .and_then(|g| g.as_ref().map(|t| t.files))
                    .unwrap_or(0),
                bytes: total_bytes,
                current: dir.to_string_lossy().to_string(),
                elapsed_ms: now.duration_since(started).as_millis() as u64,
            });
        }
    }

    if let Ok(mut guard) = live.lock() {
        if let Some(t) = guard.as_mut() {
            if depth_cut > 0 && !t.stop.incomplete() {
                t.stop = StopReason::Depth;
            }
            t.elapsed_ms = started.elapsed().as_millis() as u64;
            t.finished = true;
        }
    }
}

/// Drives that can be scanned. Removable and network drives are listed too —
/// they are legitimate scan targets.
#[tauri::command]
pub fn disk_usage_drives() -> Vec<DriveEntry> {
    let mut out = Vec::new();
    for letter in b'A'..=b'Z' {
        let ch = letter as char;
        let root = format!("{ch}:\\");
        let path = PathBuf::from(&root);
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        out.push(DriveEntry {
            root,
            label: format!("{ch}:"),
        });
    }
    out
}

/// Start a scan. Returns as soon as the tree exists — the first level request can
/// run immediately and grows while the walk proceeds. Completion arrives as
/// `disk-usage:done`; live counters arrive as `disk-usage:progress`.
#[tauri::command]
pub async fn disk_usage_scan(
    app: AppHandle,
    state: State<'_, DiskUsageState>,
    root: String,
) -> Result<(), String> {
    if state.running.swap(true, Ordering::SeqCst) {
        // A code, not a sentence: the view turns it into its own language and,
        // for this one, re-attaches to the scan that is already running.
        return Err("busy".into());
    }
    let path = PathBuf::from(&root);
    if !path.is_dir() {
        state.running.store(false, Ordering::SeqCst);
        return Err("not_a_dir".into());
    }

    let live = state.live.clone();
    let running = state.running.clone();
    let flag = Arc::new(AtomicBool::new(false));
    {
        let mut guard = state.cancel.lock().map_err(|e| e.to_string())?;
        *guard = flag.clone();
    }
    // Publish an empty tree before the walk starts, so the first level request
    // already has a root to answer with.
    {
        let mut guard = live.lock().map_err(|e| e.to_string())?;
        *guard = Some(Live::new(&path));
    }

    tauri::async_runtime::spawn_blocking(move || {
        let app_for_progress = app.clone();
        walk(&path, flag, live.clone(), move |p| {
            let _ = app_for_progress.emit("disk-usage:progress", &p);
        });

        let (total_bytes, files, dirs, denied, stop_reason, elapsed_ms) = {
            match live.lock() {
                Ok(guard) => match guard.as_ref() {
                    Some(t) => {
                        let total = t.subtree(0);
                        (
                            total.bytes,
                            total.files,
                            total.dirs,
                            t.denied,
                            t.stop,
                            t.elapsed_ms,
                        )
                    }
                    None => (0, 0, 0, 0, StopReason::Cancelled, 0),
                },
                Err(_) => (0, 0, 0, 0, StopReason::Cancelled, 0),
            }
        };

        running.store(false, Ordering::SeqCst);
        let _ = app.emit(
            "disk-usage:done",
            &ScanDone {
                root,
                total_bytes,
                files,
                dirs,
                denied,
                stop_reason,
                elapsed_ms,
            },
        );
    });

    Ok(())
}

/// One level of the tree: the node itself, its direct children (largest first,
/// capped at `top`) and the breadcrumb trail. Safe to call mid-scan.
#[tauri::command]
pub fn disk_usage_level(
    state: State<'_, DiskUsageState>,
    id: u32,
    top: u32,
) -> Result<LevelSlice, String> {
    let guard = state.live.lock().map_err(|e| e.to_string())?;
    let tree = guard.as_ref().ok_or("no scan result yet")?;
    let idx = id as usize;
    if idx >= tree.nodes.len() {
        return Err("unknown node".into());
    }

    let node = &tree.nodes[idx];
    let mut children: Vec<SliceChild> = node
        .children
        .iter()
        .map(|&cid| {
            let totals = tree.subtree(cid);
            let child = &tree.nodes[cid as usize];
            SliceChild {
                id: cid,
                name: child.name.clone(),
                size: totals.bytes,
                files: totals.files as u32,
                dirs: totals.dirs as u32,
                has_children: !child.children.is_empty(),
            }
        })
        .collect();
    children.sort_by(|a, b| b.size.cmp(&a.size));

    let cap = top.clamp(1, 200) as usize;
    let mut other_count = 0;
    let mut other_size = 0;
    if children.len() > cap {
        for extra in children.drain(cap..) {
            other_count += 1;
            other_size += extra.size;
        }
    }

    let own = tree.subtree(id);
    let mut crumbs: Vec<Crumb> = Vec::new();
    let mut cur = id;
    loop {
        let n = &tree.nodes[cur as usize];
        crumbs.push(Crumb {
            id: cur,
            name: if cur == 0 {
                tree.root_path.clone()
            } else {
                n.name.clone()
            },
        });
        if cur == 0 {
            break;
        }
        cur = n.parent;
    }
    crumbs.reverse();

    Ok(LevelSlice {
        id,
        name: if id == 0 {
            tree.root_path.clone()
        } else {
            node.name.clone()
        },
        path: tree.path_of(id),
        size: own.bytes,
        files: own.files as u32,
        dirs: own.dirs as u32,
        own_size: node.size,
        own_files: node.files,
        children,
        other_count,
        other_size,
        crumbs,
        scanning: !tree.finished,
        stop_reason: tree.stop,
    })
}

/// What the backend is doing right now. Cheap enough to call on every mount:
/// the view uses it to pick up a scan that outlived its own unmount.
#[tauri::command]
pub fn disk_usage_status(state: State<'_, DiskUsageState>) -> Result<ScanStatus, String> {
    let running = state.running.load(Ordering::SeqCst);
    let guard = state.live.lock().map_err(|e| e.to_string())?;
    let Some(tree) = guard.as_ref() else {
        return Ok(ScanStatus {
            running,
            root: String::new(),
            scanned: 0,
            bytes: 0,
            finished: false,
            stop_reason: StopReason::None,
            elapsed_ms: 0,
            denied: 0,
            dirs: 0,
        });
    };
    let total = tree.subtree(0);
    Ok(ScanStatus {
        running,
        root: tree.root_path.clone(),
        scanned: total.files,
        bytes: total.bytes,
        finished: tree.finished,
        stop_reason: tree.stop,
        elapsed_ms: tree.elapsed_ms,
        denied: tree.denied,
        dirs: total.dirs,
    })
}

/// Ask the running scan to stop; whatever was walked so far stays readable.
#[tauri::command]
pub fn disk_usage_cancel(state: State<'_, DiskUsageState>) -> Result<(), String> {
    let flag = state.cancel.lock().map_err(|e| e.to_string())?.clone();
    flag.store(true, Ordering::SeqCst);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a throwaway tree: two files at the root, one nested folder with a
    /// single file, plus a skipped folder that must not be counted.
    fn fixture(tag: &str) -> PathBuf {
        // One directory per test: the suite runs in parallel and each case wipes
        // its own tree at the end.
        let root = std::env::temp_dir().join(format!("dockio-du-test-{}-{}", std::process::id(), tag));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("alpha").join("nested")).unwrap();
        fs::create_dir_all(root.join("$Recycle.Bin")).unwrap();
        fs::write(root.join("small.bin"), vec![0u8; 100]).unwrap();
        fs::write(root.join("alpha").join("mid.bin"), vec![0u8; 300]).unwrap();
        fs::write(root.join("alpha").join("nested").join("deep.bin"), vec![0u8; 1000]).unwrap();
        fs::write(root.join("$Recycle.Bin").join("junk.bin"), vec![0u8; 9999]).unwrap();
        root
    }

    /// Run a finished walk and assert against the resulting tree.
    fn with_tree<T>(root: &Path, f: impl FnOnce(&Live) -> T) -> T {
        let live = Arc::new(Mutex::new(Some(Live::new(root))));
        walk(root, Arc::new(AtomicBool::new(false)), live.clone(), |_| {});
        let guard = live.lock().unwrap();
        f(guard.as_ref().expect("tree"))
    }

    #[test]
    fn walk_aggregates_and_skips() {
        let root = fixture("aggregates");
        with_tree(&root, |tree| {
            // 100 + 300 + 1000; the recycle bin is skipped outright.
            let total = tree.subtree(0);
            assert_eq!(total.bytes, 1400);
            assert_eq!(total.files, 3);
            assert_eq!(total.dirs, 2);
            assert_eq!(tree.stop, StopReason::None);
            assert!(tree.finished);

            let alpha = tree
                .nodes
                .iter()
                .position(|n| n.name == "alpha")
                .expect("alpha node");
            assert_eq!(tree.subtree(alpha as u32).bytes, 1300);
        });
        let _ = fs::remove_dir_all(&root);
    }

    /// Stopping on purpose is not the same event as hitting a cap: the UI has to
    /// be able to tell them apart, so the walk must record which one happened.
    #[test]
    fn cancel_is_not_a_cap() {
        let root = fixture("cancel");
        let live = Arc::new(Mutex::new(Some(Live::new(&root))));
        walk(&root, Arc::new(AtomicBool::new(true)), live.clone(), |_| {});
        let guard = live.lock().unwrap();
        let tree = guard.as_ref().expect("tree");
        assert_eq!(tree.stop, StopReason::Cancelled);
        assert!(tree.finished);
        drop(guard);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn path_is_rebuilt_from_parents() {
        let root = fixture("path");
        with_tree(&root, |tree| {
            let nested = tree
                .nodes
                .iter()
                .position(|n| n.name == "nested")
                .expect("nested node");
            let path = tree.path_of(nested as u32);
            assert!(path.ends_with("alpha\\nested"), "unexpected path: {path}");
        });
        let _ = fs::remove_dir_all(&root);
    }

    /// Not part of the normal run. Times a real directory so the walk's
    /// throughput can be measured after any change to the loop:
    /// `$env:DU_BENCH="C:\Windows"; cargo test --release --bin dockio -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_walk_throughput() {
        let Ok(target) = std::env::var("DU_BENCH") else {
            println!("set DU_BENCH to a directory to time");
            return;
        };
        let root = PathBuf::from(target);
        let live = Arc::new(Mutex::new(Some(Live::new(&root))));
        let started = Instant::now();
        walk(&root, Arc::new(AtomicBool::new(false)), live.clone(), |_| {});
        let elapsed = started.elapsed().as_secs_f64();
        let guard = live.lock().unwrap();
        let tree = guard.as_ref().expect("tree");
        let total = tree.subtree(0);
        println!(
            "{} files, {} dirs, {:.1} GB, {} nodes in {:.2}s => {:.0} files/s",
            total.files,
            total.dirs,
            total.bytes as f64 / 1024.0 / 1024.0 / 1024.0,
            tree.nodes.len(),
            elapsed,
            total.files as f64 / elapsed
        );
    }

    #[test]
    fn an_empty_directory_is_still_sliceable() {
        // The UI slices the tree mid-scan, so a directory with nothing in it yet
        // must answer with zeros instead of failing.
        let root = fixture("empty");
        with_tree(&root, |tree| {
            let live = Live {
                nodes: vec![
                    Node {
                        name: tree.root_path.clone(),
                        size: 0,
                        files: 0,
                        parent: 0,
                        children: vec![1],
                    },
                    Node {
                        name: "empty".into(),
                        size: 0,
                        files: 0,
                        parent: 0,
                        children: Vec::new(),
                    },
                ],
                root_path: tree.root_path.clone(),
                denied: 0,
                stop: StopReason::None,
                files: 0,
                elapsed_ms: 0,
                finished: false,
            };
            let totals = live.subtree(0);
            assert_eq!(totals.bytes, 0);
            assert_eq!(totals.dirs, 1);
            assert!(live.path_of(1).ends_with("empty"));
        });
        let _ = fs::remove_dir_all(&root);
    }
}

