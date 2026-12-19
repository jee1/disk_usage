use std::collections::HashSet;
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::Ordering;


use rayon::prelude::*;
use serde::Serialize;
use walkdir::WalkDir;

use crate::CANCELLED;

#[derive(Clone, Copy, PartialEq)]
pub enum Metric {
    Allocated,
    Apparent,
}

pub struct Options {
    pub max_depth: usize,
    pub one_filesystem: bool,
    pub metric: Metric,
    pub top: usize,
}

pub struct Node {
    pub name: String,
    pub self_size: u64,
    pub children: Vec<Node>,
}

// 메모리 절약을 위해 children 대신 Box 사용 안 함. 대신 Vec 대신 SmallVec 같은 건 크레이트 추가 필요.
// 지금은 Vec<Node> 유지하고, 메모리는 rayon 스레드 수로 제어.

#[derive(Serialize)]
struct JsonNode<'a> {
    name: &'a str,
    size: u64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    children: Vec<JsonNode<'a>>,
}

pub struct ScanResult {
    pub root: Node,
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

fn file_size(meta: &std::fs::Metadata, metric: Metric) -> u64 {
    match metric {
        Metric::Allocated => meta.blocks().saturating_mul(512),
        Metric::Apparent => meta.size(),
    }
}

pub fn scan(root: &str, opts: &Options) -> ScanResult {
    let root_path = std::path::Path::new(root);

    if !root_path.exists() {
        eprintln!("경로를 찾을 수 없음: {}", root);
        std::process::exit(1);
    }

    let root_dev = root_path.metadata().map(|m| m.dev()).unwrap_or(0);
    let seen_inodes = std::sync::Mutex::new(HashSet::new());
    let dir_count = std::sync::atomic::AtomicUsize::new(0);
    let file_count = std::sync::atomic::AtomicUsize::new(0);

    // 패스 1: 디렉토리와 파일 개수만 세기 (메모리 최소)
    let mut walker = WalkDir::new(root_path);
    if opts.one_filesystem {
        walker = walker.max_depth(1);
    }
    // par_bridge() 대신 순차 for_each(): rayon 글로벌 풀(22개 스레드)을 안 태움
    walker
        .follow_links(false)
        .into_iter()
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

    if CANCELLED.load(Ordering::Relaxed) {
        return ScanResult {
            root: Node {
                name: root.to_string(),
                self_size: 0,
                children: vec![],
            },
            cancelled: true,
        };
    }

    // 패스 2: 트리 구성 (이제 seen_inodes 비어 있어서 정확함)
    let root_node = build_tree(
        root_path,
        root_dev,
        &seen_inodes,
        opts,
        0,
    );

    ScanResult {
        root: root_node,
        cancelled: CANCELLED.load(Ordering::Relaxed),
    }
}

fn build_tree(
    path: &std::path::Path,
    root_dev: u64,
    seen_inodes: &std::sync::Mutex<HashSet<u64>>,
    opts: &Options,
    depth: usize,
) -> Node {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string());

    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(_) => {
            return Node {
                name,
                self_size: 0,
                children: vec![],
            }
        }
    };

    if opts.one_filesystem && meta.dev() != root_dev {
        return Node {
            name,
            self_size: 0,
            children: vec![],
        };
    }

    if opts.max_depth > 0 && depth >= opts.max_depth {
        let self_size = if meta.is_file() {
            file_size(&meta, opts.metric)
        } else {
            0
        };
        return Node {
            name,
            self_size,
            children: vec![],
        };
    }

    if meta.is_file() {
        let ino_key = inode_hash(meta.dev(), meta.ino());
        if !seen_inodes.lock().unwrap().insert(ino_key) {
            return Node {
                name,
                self_size: 0,
                children: vec![],
            };
        }
        return Node {
            name,
            self_size: file_size(&meta, opts.metric),
            children: vec![],
        };
    }

    // 디렉토리: rayon으로 병렬 읽기
    let read_dir = match std::fs::read_dir(path) {
        Ok(rd) => rd,
        Err(_) => {
            return Node {
                name,
                self_size: 0,
                children: vec![],
            }
        }
    };

    let entries: Vec<_> = read_dir.filter_map(|e| e.ok()).collect();

    let children: Vec<Node> = entries
        .par_iter()
        .filter_map(|entry| {
            if CANCELLED.load(Ordering::Relaxed) {
                return None;
            }
            let meta = match entry.metadata() {
                Ok(m) => m,
                Err(_) => return None,
            };

            let path = entry.path();
            if meta.is_dir() {
                Some(build_tree(&path, root_dev, seen_inodes, opts, depth + 1))
            } else if meta.is_file() {
                let ino_key = inode_hash(meta.dev(), meta.ino());
                if !seen_inodes.lock().unwrap().insert(ino_key) {
                    return None;
                }
                Some(Node {
                    name: path
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default(),
                    self_size: file_size(&meta, opts.metric),
                    children: vec![],
                })
            } else {
                None
            }
        })
        .collect();

    let self_size = children.iter().map(|c| c.self_size).sum();

    Node {
        name,
        self_size,
        children,
    }
}

pub fn print_json(result: &ScanResult) {
    let json = json_node(&result.root, 0, 0);
    let serialized = serde_json::to_string_pretty(&json).unwrap();
    println!("{}", serialized);
}

fn json_node(node: &Node, max_depth: usize, depth: usize) -> JsonNode<'_> {
    let children: Vec<JsonNode> = if max_depth == 0 || depth < max_depth {
        node.children
            .iter()
            .map(|c| json_node(c, max_depth, depth + 1))
            .collect()
    } else {
        vec![]
    };

    JsonNode {
        name: &node.name,
        size: node.self_size,
        children,
    }
}

pub fn print_tree(node: &Node, depth: usize, max_depth: usize) {
    if max_depth > 0 && depth >= max_depth {
        return;
    }

    let indent = "  ".repeat(depth);
    println!("{}{} ({})", indent, node.name, human_size(node.self_size));

    let mut indices: Vec<usize> = (0..node.children.len()).collect();
    indices.sort_by(|&a, &b| node.children[b].self_size.cmp(&node.children[a].self_size));

    for &i in &indices {
        print_tree(&node.children[i], depth + 1, max_depth);
    }
}

pub fn print_flat(result: &ScanResult, top: usize) {
    let mut flat = Vec::new();
    collect_flat(&result.root, &mut flat);

    flat.sort_by(|a, b| b.1.cmp(&a.1));

    for (i, (name, size)) in flat.iter().enumerate() {
        if top > 0 && i >= top {
            break;
        }
        println!("{}: {}", name, human_size(*size));
    }
}

fn collect_flat<'a>(node: &'a Node, out: &mut Vec<(&'a str, u64)>) {
    out.push((&node.name, node.self_size));
    for child in &node.children {
        collect_flat(child, out);
    }
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
    let mut size = bytes as f64;
    let mut unit = 0;

    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }

    if unit == 0 {
        format!("{} {}", bytes, UNITS[0])
    } else {
        format!("{:.2} {}", size, UNITS[unit])
    }
}