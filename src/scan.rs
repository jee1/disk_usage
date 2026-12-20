use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::Ordering;
use std::sync::Mutex;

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

pub fn file_size(meta: &std::fs::Metadata, metric: Metric) -> u64 {
    match metric {
        Metric::Allocated => meta.blocks().saturating_mul(512),
        Metric::Apparent => meta.len(),
    }
}

pub fn scan(root: &str, opts: &Options) -> ScanResult {
    let root_path = std::path::Path::new(root);

    // 1단계: 디렉토리별 크기 누적 (HashMap, 메모리 절약)
    let mut dir_sizes: HashMap<String, u64> = HashMap::new();
    let seen_inodes = Mutex::new(std::collections::HashSet::new());

    for entry in WalkDir::new(root_path)
        .follow_links(false)
        .min_depth(1)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        if CANCELLED.load(Ordering::Relaxed) {
            break;
        }

        let path = entry.path();
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };

        if opts.one_filesystem {
            let root_dev = std::fs::metadata(root_path).map(|m| m.dev()).unwrap_or(0);
            if meta.dev() != root_dev {
                continue;
            }
        }

        if entry.file_type().is_file() {
            let h = inode_hash(meta.dev(), meta.ino());
            if !seen_inodes.lock().unwrap().insert(h) {
                continue;
            }
            let size = file_size(&meta, opts.metric);

            // 1단계 디렉토리 이름 추출
            if let Ok(rel) = path.strip_prefix(root_path) {
                let mut components = rel.components();
                if let Some(first) = components.next() {
                    let name = first.as_os_str().to_string_lossy().to_string();
                    *dir_sizes.entry(name).or_insert(0) += size;
                }
            }
        }
    }

    // 루트 자체도 추가
    let total: u64 = dir_sizes.values().sum();
    let root_name = root_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| root.to_string());
    dir_sizes.insert(root_name.clone(), total);

    // 정렬 후 top N
    let mut results: Vec<_> = dir_sizes.into_iter().collect();
    results.sort_by(|a, b| b.1.cmp(&a.1));
    results.truncate(opts.top);

    // 트리 구조 생성 (root + children)
    let root_node = Node {
        name: root_name,
        self_size: total,
        children: results
            .into_iter()
            .map(|(name, size)| Node {
                name,
                self_size: size,
                children: vec![],
            })
            .collect(),
    };

    ScanResult {
        root: root_node,
        cancelled: CANCELLED.load(Ordering::Relaxed),
    }
}

pub fn print_tree(node: &Node, depth: usize, max_depth: usize) {
    if depth > max_depth {
        return;
    }
    let indent = "  ".repeat(depth);
    println!("{}{}: {}", indent, node.name, human_size(node.self_size));
    for child in &node.children {
        print_tree(child, depth + 1, max_depth);
    }
}

pub fn print_json(node: &Node) {
    let json = JsonNode {
        name: &node.name,
        size: node.self_size,
        children: node.children.iter().map(print_json_node).collect(),
    };
    println!("{}", serde_json::to_string_pretty(&json).unwrap());
}

fn print_json_node(node: &Node) -> JsonNode<'_> {
    JsonNode {
        name: &node.name,
        size: node.self_size,
        children: node.children.iter().map(print_json_node).collect(),
    }
}

pub fn print_flat(node: &Node) {
    let total = node.self_size;
    println!("총 합계: {}", human_size(total));
    for child in &node.children {
        println!("{}: {}", child.name, human_size(child.self_size));
    }
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    format!("{:.2} {}", size, UNITS[unit])
}
