use std::collections::HashSet;
use std::io::{self, Write};
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use rayon::prelude::*;
use serde::Serialize;
use walkdir::WalkDir;

use crate::CANCELLED;

pub struct Options {
    pub top: usize,
    pub json: bool,
    pub tree: bool,
    pub tree_depth: usize,
}

pub struct Node {
    pub name: String,
    pub self_size: u64,
    pub children: Vec<Node>,
}

#[derive(Serialize)]
struct JsonNode<'a> {
    name: &'a str,
    size: u64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    children: Vec<JsonNode<'a>>,
}

pub struct ScanResult {
    pub root: Node,
    pub elapsed_secs: f64,
    pub dir_count: usize,
    pub file_count: usize,
    pub cancelled: bool,
}

fn inode_hash(dev: u64, ino: u64) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for byte in dev.to_le_bytes().iter().chain(ino.to_le_bytes().iter()) {
        h ^= *byte as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

pub fn scan(root: &std::path::Path, _opts: &Options) -> ScanResult {
    let start = Instant::now();

    let root = root.to_path_buf();
    let root_name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "/".to_string());

    // ── Pass 1: walk + count ─────────────────────────────────────────────────
    let dir_count = AtomicUsize::new(0);
    let file_count = AtomicUsize::new(0);

    WalkDir::new(&root)
        .follow_links(false)
        .into_iter()
        .par_bridge()
        .for_each(|entry| {
            if CANCELLED.load(Ordering::Relaxed) {
                return;
            }
            match entry {
                Ok(e) => {
                    if e.file_type().is_dir() {
                        dir_count.fetch_add(1, Ordering::Relaxed);
                    } else if e.file_type().is_file() {
                        file_count.fetch_add(1, Ordering::Relaxed);
                    }
                }
                Err(_) => {}
            }
        });

    let cancelled = CANCELLED.load(Ordering::Relaxed);
    let dc = dir_count.load(Ordering::Relaxed);
    let fc = file_count.load(Ordering::Relaxed);

    // ── Pass 2: build tree (dedup happens here) ──────────────────────────────
    let seen_inodes = Arc::new(Mutex::new(HashSet::new()));
    let root_node = build_tree(&root, &root_name, &seen_inodes);

    let elapsed = start.elapsed().as_secs_f64();
    ScanResult {
        root: root_node,
        elapsed_secs: elapsed,
        dir_count: dc,
        file_count: fc,
        cancelled,
    }
}

fn build_tree(path: &std::path::Path, name: &str, seen_inodes: &Arc<Mutex<HashSet<u64>>>) -> Node {
    let mut children: Vec<Node> = Vec::new();
    let mut self_size: u64 = 0;

    let entries = match std::fs::read_dir(path) {
        Ok(rd) => rd,
        Err(_) => return Node { name: name.to_string(), self_size: 0, children },
    };

    let mut subdirs: Vec<std::path::PathBuf> = Vec::new();
    let mut files: Vec<std::path::PathBuf> = Vec::new();

    for entry in entries.flatten() {
        let ft = match entry.file_type() { Ok(ft) => ft, Err(_) => continue };
        let p = entry.path();
        if ft.is_dir() {
            subdirs.push(p);
        } else if ft.is_file() {
            files.push(p);
        }
    }

    // files: sum sizes, dedup by inode hash
    for fp in &files {
        if let Ok(meta) = std::fs::metadata(fp) {
            let h = inode_hash(meta.dev(), meta.ino());
            if seen_inodes.lock().unwrap().insert(h) {
                self_size += meta.len();
            }
        }
    }

    // subdirs: recurse in parallel
    let mut child_nodes: Vec<Node> = subdirs
        .par_iter()
        .filter(|_| !CANCELLED.load(Ordering::Relaxed))
        .map(|sp| {
            let child_name = sp
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            build_tree(sp, &child_name, seen_inodes)
        })
        .collect();

    // add subdirectory sizes
    let subdir_total: u64 = child_nodes.iter().map(|c| c.self_size).sum();
    self_size += subdir_total;

    children.append(&mut child_nodes);

    Node { name: name.to_string(), self_size, children }
}

pub fn print(result: &ScanResult, opts: &Options) {
    let stdout = io::stdout();
    let mut out = stdout.lock();

    if opts.json {
        let json_root = JsonNode {
            name: &result.root.name,
            size: result.root.self_size,
            children: result
                .root
                .children
                .iter()
                .map(|c| json_node(c, opts.tree_depth, 0))
                .collect(),
        };
        let _ = serde_json::to_writer_pretty(&mut out, &json_root);
        let _ = writeln!(out);
        return;
    }

    if opts.tree {
        print_tree(&result.root, opts.tree_depth, 0, &mut out);
    } else {
        let mut flat = Vec::new();
        collect_flat(&result.root, &mut flat);
        flat.sort_by(|a, b| b.1.cmp(&a.1));
        for (name, size) in flat.iter().take(opts.top) {
            let _ = writeln!(out, "{:>12}  {}", human_size(*size), name);
        }
    }

    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "스캔 완료: {:.2}초, 디렉토리 {}개, 파일 {}개",
        result.elapsed_secs, result.dir_count, result.file_count
    );
    if result.cancelled {
        let _ = writeln!(out, "중단됨 (스캔 완료분은 출력합니다)");
    }
}

fn json_node<'a>(node: &'a Node, max_depth: usize, depth: usize) -> JsonNode<'a> {
    let children = if depth < max_depth {
        node.children
            .iter()
            .map(|c| json_node(c, max_depth, depth + 1))
            .collect()
    } else {
        Vec::new()
    };
    JsonNode { name: &node.name, size: node.self_size, children }
}

fn print_tree(node: &Node, max_depth: usize, depth: usize, out: &mut impl Write) {
    let indent = "  ".repeat(depth);
    let _ = writeln!(out, "{}{} ({})", indent, node.name, human_size(node.self_size));
    if depth < max_depth {
        let mut idx: Vec<usize> = (0..node.children.len()).collect();
        idx.sort_by(|&a, &b| node.children[b].self_size.cmp(&node.children[a].self_size));
        for i in idx {
            print_tree(&node.children[i], max_depth, depth + 1, out);
        }
    }
}

fn collect_flat(node: &Node, out: &mut Vec<(String, u64)>) {
    out.push((node.name.clone(), node.self_size));
    for child in &node.children {
        collect_flat(child, out);
    }
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB", "TB"];
    let mut val = bytes as f64;
    let mut unit = 0;
    while val >= 1024.0 && unit < UNITS.len() - 1 {
        val /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{} {}", bytes, UNITS[0])
    } else {
        format!("{:.1} {}", val, UNITS[unit])
    }
}