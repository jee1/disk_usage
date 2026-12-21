use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use rayon::prelude::*;

use crate::CANCELLED;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Metric {
    Allocated,
    Apparent,
}

pub struct Options {
    /// 0 = 무제한. N = 루트 아래 N 단계 디렉터리까지만 노드로 만든다.
    pub max_depth: usize,
    pub one_filesystem: bool,
    pub metric: Metric,
    /// 0 = 전부. N = 각 노드의 자식을 큰 순 N개만 남긴다.
    pub top: usize,
}

pub struct Node {
    pub name: String,
    /// 이 디렉터리 아래 모든 파일 크기 합 (잘린 하위 디렉터리 포함).
    pub size: u64,
    /// 이 디렉터리 직속 파일들의 크기 합.
    pub self_size: u64,
    /// 이 디렉터리 아래 모든 파일 수 (심볼릭 링크 포함, 하드링크 중복 제외).
    pub file_count: u64,
    /// 직속 하위 디렉터리 수. `children` 이 접히거나 `top` 으로 잘려도 실제 수를 가진다.
    pub dir_count: u64,
    /// 하위 디렉터리 노드. size 큰 순 정렬.
    pub children: Vec<Node>,
}

pub struct ScanResult {
    pub root: Node,
    pub cancelled: bool,
    pub unreadable: u64,
}

pub fn file_size(meta: &std::fs::Metadata, metric: Metric) -> u64 {
    match metric {
        Metric::Allocated => meta.blocks().saturating_mul(512),
        Metric::Apparent => meta.len(),
    }
}

/// 이미 센 하드링크 파일 `(dev, ino)` 별로 아직 못 만난 링크 수. 마지막 링크를 만나면 지워
/// 집합이 트리 전체 하드링크 수가 아니라 아직 짝을 못 만난 수만큼만 커진다.
type Seen = Mutex<HashMap<(u64, u64), u64>>;

/// 이 파일의 하드링크를 처음 만났으면 true. 두 번째부터는 false.
fn first_link(seen: &Seen, meta: &std::fs::Metadata) -> bool {
    let key = (meta.dev(), meta.ino());
    let Ok(mut map) = seen.lock() else {
        return true;
    };
    match map.get_mut(&key) {
        None => {
            map.insert(key, meta.nlink() - 1);
            true
        }
        Some(left) if *left <= 1 => {
            map.remove(&key);
            false
        }
        Some(left) => {
            *left -= 1;
            false
        }
    }
}

/// 깊이 우선 재귀로 디렉터리 하나를 처리한다. 이름은 호출한 쪽이 채운다.
/// `depth >= max_depth` 이면 하위 디렉터리를 세되 `children` 은 만들지 않는다.
fn scan_dir(
    path: &std::path::Path,
    depth: usize,
    opts: &Options,
    root_dev: u64,
    seen: &Seen,
    unreadable: &AtomicU64,
) -> Node {
    let mut node = Node {
        name: String::new(),
        size: 0,
        self_size: 0,
        file_count: 0,
        dir_count: 0,
        children: Vec::new(),
    };
    if CANCELLED.load(Ordering::Relaxed) {
        return node;
    }

    let entries = match std::fs::read_dir(path) {
        Ok(rd) => rd,
        Err(_) => {
            unreadable.fetch_add(1, Ordering::Relaxed);
            return node;
        }
    };

    let mut subdirs: Vec<std::path::PathBuf> = Vec::new();
    for entry in entries {
        if CANCELLED.load(Ordering::Relaxed) {
            return node;
        }
        let Ok(entry) = entry else {
            unreadable.fetch_add(1, Ordering::Relaxed);
            continue;
        };
        let (Ok(meta), Ok(ft)) = (entry.metadata(), entry.file_type()) else {
            unreadable.fetch_add(1, Ordering::Relaxed);
            continue;
        };

        if ft.is_file() || ft.is_symlink() {
            // 하드링크 중복 제외: nlink > 1 인 일반 파일만 (dev, ino) 로 검사한다.
            if ft.is_file() && meta.nlink() > 1 && !first_link(seen, &meta) {
                continue;
            }
            let s = file_size(&meta, opts.metric);
            node.size += s;
            node.self_size += s;
            node.file_count += 1;
        } else if ft.is_dir() {
            if opts.one_filesystem && meta.dev() != root_dev {
                continue;
            }
            subdirs.push(entry.path());
        }
    }
    node.dir_count = subdirs.len() as u64;

    let fold = opts.max_depth != 0 && depth >= opts.max_depth;
    let results: Vec<Node> = subdirs
        .par_iter()
        .map(|p| {
            let mut child = scan_dir(p, depth + 1, opts, root_dev, seen, unreadable);
            if !fold {
                child.name = dir_name(p);
            }
            child
        })
        .collect();

    for child in &results {
        node.size += child.size;
        node.file_count += child.file_count;
    }
    if !fold {
        node.children = results;
        node.children.sort_by_key(|c| std::cmp::Reverse(c.size));
        if opts.top > 0 {
            node.children.truncate(opts.top);
        }
    }
    node
}

fn dir_name(p: &std::path::Path) -> String {
    p.file_name()
        .unwrap_or(p.as_os_str())
        .to_string_lossy()
        .into_owned()
}

pub fn scan(root: &std::path::Path, opts: &Options) -> std::io::Result<ScanResult> {
    // 루트가 디렉터리가 아니거나 읽을 수 없으면 에러를 그대로 반환
    let root_meta = std::fs::symlink_metadata(root)?;
    if !root_meta.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a directory",
        ));
    }
    // read_dir 로 접근 가능 여부 확인
    let _ = std::fs::read_dir(root)?;

    let root_dev = root_meta.dev();
    let seen: Seen = Mutex::new(HashMap::new());
    let unreadable = AtomicU64::new(0);

    let mut root_node = scan_dir(root, 0, opts, root_dev, &seen, &unreadable);
    root_node.name = dir_name(root);

    Ok(ScanResult {
        root: root_node,
        cancelled: CANCELLED.load(Ordering::Relaxed),
        unreadable: unreadable.load(Ordering::Relaxed),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("du_test_{}_{}", std::process::id(), name))
    }

    fn write_file(path: &std::path::Path, len: usize) {
        std::fs::write(path, vec![0u8; len]).unwrap();
    }

    fn opts() -> Options {
        Options {
            max_depth: 0,
            one_filesystem: false,
            metric: Metric::Apparent,
            top: 0,
        }
    }

    #[test]
    fn sums_file_sizes() {
        let dir = temp_dir("sums");
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        write_file(&dir.join("a/x"), 100);
        write_file(&dir.join("a/b/y"), 200);
        write_file(&dir.join("z"), 50);

        let res = scan(&dir, &opts()).unwrap();
        assert_eq!(res.root.size, 350);
        assert_eq!(res.root.file_count, 3);
        let a = res.root.children.iter().find(|c| c.name == "a").unwrap();
        assert_eq!(a.size, 300);
        assert_eq!(a.self_size, 100);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn hardlink_counted_once() {
        let dir = temp_dir("hardlink");
        std::fs::create_dir_all(&dir).unwrap();
        write_file(&dir.join("f"), 100);
        std::fs::hard_link(dir.join("f"), dir.join("g")).unwrap();

        let res = scan(&dir, &opts()).unwrap();
        assert_eq!(res.root.size, 100);
        assert_eq!(res.root.file_count, 1);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn hardlink_forgotten_after_last_link() {
        let dir = temp_dir("hardlink_gc");
        std::fs::create_dir_all(&dir).unwrap();
        write_file(&dir.join("f"), 100);
        std::fs::hard_link(dir.join("f"), dir.join("g")).unwrap();
        std::fs::hard_link(dir.join("f"), dir.join("h")).unwrap();

        let seen: Seen = Mutex::new(HashMap::new());
        let meta = std::fs::metadata(dir.join("f")).unwrap();
        assert!(first_link(&seen, &meta));
        assert!(!first_link(&seen, &meta));
        assert!(!first_link(&seen, &meta));
        assert!(seen.lock().unwrap().is_empty());

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn max_depth_folds_children() {
        let dir = temp_dir("depth");
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        write_file(&dir.join("a/x"), 100);
        write_file(&dir.join("a/b/y"), 200);

        let o = Options {
            max_depth: 1,
            ..opts()
        };
        let res = scan(&dir, &o).unwrap();
        assert_eq!(res.root.children.len(), 1);
        let a = &res.root.children[0];
        assert_eq!(a.name, "a");
        assert_eq!(a.size, 300);
        assert!(a.children.is_empty());
        assert_eq!(a.dir_count, 1);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn top_keeps_largest() {
        let dir = temp_dir("top");
        std::fs::create_dir_all(dir.join("big")).unwrap();
        std::fs::create_dir_all(dir.join("small")).unwrap();
        write_file(&dir.join("big/f"), 200);
        write_file(&dir.join("small/f"), 50);

        let o = Options { top: 1, ..opts() };
        let res = scan(&dir, &o).unwrap();
        assert_eq!(res.root.children.len(), 1);
        assert_eq!(res.root.children[0].name, "big");
        assert_eq!(res.root.size, 250);
        assert_eq!(res.root.dir_count, 2);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn symlink_to_dir_not_followed() {
        let dir = temp_dir("symlink");
        std::fs::create_dir_all(dir.join("real")).unwrap();
        write_file(&dir.join("real/f"), 100);
        std::os::unix::fs::symlink(dir.join("real"), dir.join("link")).unwrap();

        let link_len = std::fs::symlink_metadata(dir.join("link")).unwrap().len();

        let res = scan(&dir, &opts()).unwrap();
        // 링크는 따라가지 않는다: real/f 는 한 번만 세고 링크는 자기 크기만 더한다.
        assert_eq!(res.root.size, 100 + link_len);
        assert_eq!(res.root.file_count, 2);
        assert_eq!(res.root.children.len(), 1);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn missing_path_is_err() {
        let dir = temp_dir("missing");
        let res = scan(&dir, &opts());
        assert!(res.is_err());
    }
}
