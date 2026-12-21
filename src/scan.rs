use std::collections::HashSet;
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

/// 깊이 우선 재귀로 디렉터리 하나를 처리한다. (size, self_size, file_count,
/// children) 를 반환. depth >= max_depth 이면 children 을 비우고 크기만 합산.
fn scan_dir(
    path: &std::path::Path,
    depth: usize,
    opts: &Options,
    root_dev: u64,
    seen: &Mutex<HashSet<(u64, u64)>>,
    unreadable: &AtomicU64,
) -> (u64, u64, u64, Vec<Node>) {
    if CANCELLED.load(Ordering::Relaxed) {
        return (0, 0, 0, Vec::new());
    }

    let mut size = 0u64;
    let mut self_size = 0u64;
    let mut file_count = 0u64;
    let mut subdirs: Vec<std::path::PathBuf> = Vec::new();

    let entries = match std::fs::read_dir(path) {
        Ok(rd) => rd,
        Err(_) => {
            unreadable.fetch_add(1, Ordering::Relaxed);
            return (0, 0, 0, Vec::new());
        }
    };

    for entry in entries {
        if CANCELLED.load(Ordering::Relaxed) {
            return (size, self_size, file_count, Vec::new());
        }
        let entry = match entry {
            Ok(e) => e,
            Err(_) => {
                unreadable.fetch_add(1, Ordering::Relaxed);
                continue;
            }
        };

        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(_) => {
                unreadable.fetch_add(1, Ordering::Relaxed);
                continue;
            }
        };

        let ft = match entry.file_type() {
            Ok(t) => t,
            Err(_) => {
                unreadable.fetch_add(1, Ordering::Relaxed);
                continue;
            }
        };

        if ft.is_file() || ft.is_symlink() {
            // 하드링크 중복 제외: nlink > 1 인 일반 파일만 (dev, ino) 튜플로 검사
            if ft.is_file() && meta.nlink() > 1 {
                let key = (meta.dev(), meta.ino());
                let already = seen.lock().map(|mut s| !s.insert(key)).unwrap_or(false);
                if already {
                    continue;
                }
            }
            let s = file_size(&meta, opts.metric);
            size += s;
            self_size += s;
            file_count += 1;
        } else if ft.is_dir() {
            if opts.one_filesystem && meta.dev() != root_dev {
                continue;
            }
            subdirs.push(entry.path());
        }
    }

    // 깊이 초과면 하위를 세되 Node 는 만들지 않는다.
    let fold = opts.max_depth != 0 && depth >= opts.max_depth;

    let results: Vec<(String, u64, u64, u64, Vec<Node>)> = subdirs
        .par_iter()
        .map(|p| {
            let (s, ss, fc, kids) = scan_dir(p, depth + 1, opts, root_dev, seen, unreadable);
            (dir_name(p), s, ss, fc, kids)
        })
        .collect();

    let mut children: Vec<Node> = Vec::with_capacity(if fold { 0 } else { results.len() });
    for (name, s, ss, fc, kids) in results {
        size += s;
        file_count += fc;
        if !fold {
            children.push(Node {
                name,
                size: s,
                self_size: ss,
                file_count: fc,
                children: kids,
            });
        }
    }

    children.sort_by_key(|c| std::cmp::Reverse(c.size));
    if opts.top > 0 {
        children.truncate(opts.top);
    }

    (size, self_size, file_count, children)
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
    let seen: Mutex<HashSet<(u64, u64)>> = Mutex::new(HashSet::new());
    let unreadable = AtomicU64::new(0);

    let (size, self_size, file_count, children) =
        scan_dir(root, 0, opts, root_dev, &seen, &unreadable);

    Ok(ScanResult {
        root: Node {
            name: dir_name(root),
            size,
            self_size,
            file_count,
            children,
        },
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
