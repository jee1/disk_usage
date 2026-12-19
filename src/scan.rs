//! Parallel filesystem scan.
//!
//! Mirrors Baobab's scan engine: recursive directory walk, hard-link
//! deduplication by (device, inode), allocated vs apparent size, max-depth
//! collapsing, and single-filesystem confinement.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use rayon::prelude::*;


/// A single node in the scanned tree.
#[derive(Debug, Clone)]
pub struct Node {
    #[allow(dead_code)]
    pub name: String,
    #[allow(dead_code)]
    pub path: PathBuf,
    pub apparent: u64,
    pub allocated: u64,
    pub children: Vec<Node>,
    #[allow(dead_code)]
    pub depth: usize,
}

impl Node {
    fn new(name: String, path: PathBuf, depth: usize) -> Self {
        Self {
            name,
            path,
            apparent: 0,
            allocated: 0,
            children: Vec::new(),
            depth,
        }
    }
}

/// Options controlling a scan.
#[derive(Debug, Clone)]
pub struct ScanOptions {
    /// Maximum depth to descend; 0 means unlimited.
    pub max_depth: usize,
    /// Do not cross filesystem boundaries.
    pub one_filesystem: bool,
}
impl Default for ScanOptions {
    fn default() -> Self {
        Self { max_depth: 0, one_filesystem: false }
    }
}

/// Result of a completed scan.
pub struct ScanResult {
    pub root: Node,
    pub total_apparent: u64,
    pub total_allocated: u64,
    pub total_files: u64,
    pub total_dirs: u64,
    pub elapsed: std::time::Duration,
}

/// Shared state for the parallel walk.
struct ScanState {
    seen: Mutex<HashMap<(u64, u64), ()>>,
    total_apparent: AtomicU64,
    total_allocated: AtomicU64,
    total_files: AtomicU64,
    total_dirs: AtomicU64,
    cancel: Arc<AtomicBool>,
    opts: ScanOptions,
}

/// Scan a directory tree and return the aggregated result.
pub fn scan(root: &Path, opts: ScanOptions, cancel: Arc<AtomicBool>) -> ScanResult {
    let start = Instant::now();

    let state = Arc::new(ScanState {
        seen: Mutex::new(HashMap::new()),
        total_apparent: AtomicU64::new(0),
        total_allocated: AtomicU64::new(0),
        total_files: AtomicU64::new(0),
        total_dirs: AtomicU64::new(0),
        cancel: cancel.clone(),
        opts: opts.clone(),
    });

    // Walk the tree in parallel.
    let root_node = walk(root, 0, &state);

    ScanResult {
        root: root_node,
        total_apparent: state.total_apparent.load(Ordering::Relaxed),
        total_allocated: state.total_allocated.load(Ordering::Relaxed),
        total_files: state.total_files.load(Ordering::Relaxed),
        total_dirs: state.total_dirs.load(Ordering::Relaxed),
        elapsed: start.elapsed(),
    }
}

fn walk(path: &Path, depth: usize, state: &ScanState) -> Node {
    if state.cancel.load(Ordering::Relaxed) {
        return Node::new(
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            path.to_path_buf(),
            depth,
        );
    }

    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();

    let mut node = Node::new(name, path.to_path_buf(), depth);

    let opts = &state.opts;
    let max_depth = opts.max_depth;

    let entries = match std::fs::read_dir(path) {
        Ok(rd) => rd,
        Err(_) => return node,
    };

    // Collect entries first so we can parallelize.
    let mut child_paths: Vec<PathBuf> = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        let ft = match entry.file_type() {
            Ok(ft) => ft,
            Err(_) => continue,
        };

        if ft.is_symlink() {
            continue;
        }

        if ft.is_dir() {
            if opts.one_filesystem {
                if let (Ok(a), Ok(b)) = (
                    std::fs::metadata(path),
                    std::fs::metadata(&p),
                ) {
                    use std::os::unix::fs::MetadataExt;
                    if a.dev() != b.dev() {
                        continue;
                    }
                }
            }
            child_paths.push(p);
        } else if ft.is_file() {
            // Hard-link dedup for files.
            if let Ok(meta) = std::fs::metadata(&p) {
                use std::os::unix::fs::MetadataExt;
                let key = (meta.dev(), meta.ino());
                let mut seen = state.seen.lock().unwrap();
                if seen.insert(key, ()).is_some() {
                    continue;
                }
                drop(seen);

                let apparent = meta.len();
                let allocated = meta.blocks() * 512;

                state
                    .total_apparent
                    .fetch_add(apparent, Ordering::Relaxed);
                state
                    .total_allocated
                    .fetch_add(allocated, Ordering::Relaxed);
                state.total_files.fetch_add(1, Ordering::Relaxed);

                node.apparent += apparent;
                node.allocated += allocated;
            }
        }
    }

    // Parallelize directory recursion.
    let children: Vec<Node> = child_paths
        .par_iter()
        .map(|p| {
            if max_depth > 0 && depth + 1 >= max_depth {
                // Collapse: just stat the directory itself.
                let mut n = Node::new(
                    p.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                    p.clone(),
                    depth + 1,
                );
                if let Ok(meta) = std::fs::metadata(p) {
                    use std::os::unix::fs::MetadataExt;
                    n.apparent = meta.len();
                    n.allocated = meta.blocks() * 512;
                }
                n
            } else {
                walk(p, depth + 1, state)
            }
        })
        .collect();

    for mut child in children {
        node.apparent += child.apparent;
        node.allocated += child.allocated;
        node.children.append(&mut child.children);
    }

    state.total_dirs.fetch_add(1, Ordering::Relaxed);

    node
}

/// Filesystem usage via statfs.
pub struct FsUsage {
    pub total: u64,
    pub used: u64,
    pub available: u64,
}

pub fn fs_usage(path: &Path) -> Option<FsUsage> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(path).ok()?;
    let dev = meta.dev();
    let mut stat: libc::statfs = unsafe { std::mem::zeroed() };
    let c_path = std::ffi::CString::new(path.to_string_lossy().as_ref()).ok()?;
    let ret = unsafe { libc::statfs(c_path.as_ptr(), &mut stat) };
    if ret != 0 {
        return None;
    }
    let _ = dev;
    Some(FsUsage {
        total: stat.f_blocks as u64 * stat.f_frsize as u64,
        used: (stat.f_blocks - stat.f_bfree) as u64 * stat.f_frsize as u64,
        available: stat.f_bavail as u64 * stat.f_frsize as u64,
    })
}
