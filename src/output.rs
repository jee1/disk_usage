use std::collections::BTreeMap;
use std::fmt;

use crate::scan::{FsUsage, Node};

/// 크기 표기 기준: 디스크 할당량(기본) 또는 aparent(보이는) 크기.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Metric {
    /// 디스크에 실제로 할당된 블록 수 × 블록 크기
    Allocated,
    /// 파일이 말로 갖는 크기 (sparse 파일 포함)
    Apparent,
}

impl fmt::Display for Metric {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Metric::Allocated => write!(f, "할당"),
            Metric::Apparent => write!(f, "보임"),
        }
    }
}

/// JSON 출력용 노드 (재귀 구조, children 은 이름->노드 맵).
#[derive(serde::Serialize)]
pub struct JsonNode {
    pub name: String,
    pub size: u64,
    pub children: BTreeMap<String, JsonNode>,
}

impl JsonNode {
    pub fn from_node(node: &Node, metric: Metric, max_depth: usize, depth: usize) -> Self {
        let size = match metric {
            Metric::Allocated => node.allocated,
            Metric::Apparent => node.apparent,
        };
        let children = if depth < max_depth {
            node.children
                .iter()
                .map(|child| (child.name.clone(), JsonNode::from_node(child, metric, max_depth, depth + 1)))
                .collect()
        } else {
            BTreeMap::new()
        };
        JsonNode {
            name: node.name.clone(),
            size,
            children,
        }
    }
}

/// 트리/플랫/JSON 출력.
pub fn print(root: &Node, metric: Metric, json: bool, top: usize, tree: bool) {
    if json {
        let jn = JsonNode::from_node(root, metric, usize::MAX, 0);
        println!("{}", serde_json::to_string_pretty(&jn).unwrap());
        return;
    }
    if tree {
        print_tree(root, metric, 0, top);
    } else {
        print_flat(root, metric, top);
    }
}

/// 트리 구조 출력 (들여쓰기, 이름, 크기).
fn print_tree(node: &Node, metric: Metric, indent: usize, top: usize) {
    let size = match metric {
        Metric::Allocated => node.allocated,
        Metric::Apparent => node.apparent,
    };
    println!("{}{} {}", " ".repeat(indent), node.name, fmt_size(size));

    if indent / 2 < top {
        let mut children: Vec<_> = node.children.clone();
        children.sort_by_key(|c| std::cmp::Reverse(c.allocated.max(c.apparent)));
        for child in children {
            print_tree(&child, metric, indent + 2, top);
        }
    }
}

/// 플랫 출력: 각 디렉터리의 직접 크기(자식 제외)를 크기 내림차순으로.
fn print_flat(root: &Node, metric: Metric, top: usize) {
    let mut entries = Vec::new();
    collect_flat(root, metric, &mut entries);
    entries.sort_by_key(|e| std::cmp::Reverse(e.1));
    for (name, size) in entries.into_iter().take(top) {
        println!("{} {}", fmt_size(size), name);
    }
}

/// 재귀적으로 (경로, 크기) 쌍을 모은다.
fn collect_flat<'a>(node: &'a Node, metric: Metric, out: &mut Vec<(String, u64)>) {
    let size = match metric {
        Metric::Allocated => node.allocated,
        Metric::Apparent => node.apparent,
    };
    out.push((node.name.clone(), size));
    for child in &node.children {
        collect_flat(&child, metric, out);
    }
}

/// 파일 시스템 사용량 출력.
pub fn print_fs_usage(usage: &FsUsage) {
    println!("파일 시스템: {} / {} 사용 가능", usage.used, usage.total);
    println!("  전체: {}", fmt_size(usage.total));
    println!("  사용: {}", fmt_size(usage.used));
    println!("  사용 가능: {}", fmt_size(usage.available));
    println!("  사용률: {:.1}%", usage.used as f64 / usage.total as f64 * 100.0);
}

/// 바이트를 사람이 읽기 좋은 단위로 변환.
pub fn fmt_size(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = KIB * 1024;
    const GIB: u64 = MIB * 1024;
    const TIB: u64 = GIB * 1024;

    if bytes < KIB {
        format!("{} B", bytes)
    } else if bytes < MIB {
        format!("{:.1} KiB", bytes as f64 / KIB as f64)
    } else if bytes < GIB {
        format!("{:.1} MiB", bytes as f64 / MIB as f64)
    } else if bytes < TIB {
        format!("{:.1} GiB", bytes as f64 / GIB as f64)
    } else {
        format!("{:.1} TiB", bytes as f64 / TIB as f64)
    }
}
