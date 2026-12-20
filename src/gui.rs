//! GUI: 로컬 웹 서버 + 브라우저. treemap/rings 차트를 캔버스로 그린다.
//!
//! 선택 이유: egui/eframe 는 데스크톱 GUI 스택을 통째로 데려와서 단일 바이너리
//! CLI 흐름에 무겁다. 웹 방식은 표준 라이브러리 TCP 서버와 정적 HTML 한 장으로
//! 끝난다. 차트 로직은 브라우저 JS 가 그리고, Rust 는 스캔 결과를 JSON 으로
//! 내려주는 역할만 한다.
//!
//! GUI 는 트리 전체가 필요하다. CLI 스캔은 1단계 디렉토리만 모으므로
//! `scan_tree` (중첩 트리, 깊이 제한, 파일 수 포함) 를 따로 쓴다.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::thread;

use crate::scan;

const INDEX_HTML: &str = include_str!("gui/index.html");
const APP_JS: &str = include_str!("gui/app.js");

/// GUI 용 중첩 트리 노드. `build_node` 가 만든다.
#[derive(serde::Serialize)]
struct GuiNode {
    name: String,
    path: String,
    size: u64,
    file_count: u64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    children: Vec<GuiNode>,
}

/// `path` 아래를 재귀로 훑어 중첩 트리를 만든다. 경로는 여기서 함께 채운다.
///
/// CLI 스캔(scan::scan)은 1단계 디렉토리만 모은 평면 결과라 treemap/rings 에
/// 쓸 수 없다. GUI 는 중첩 트리가 필요하므로 별도 경로를 쓴다. 스캔 옵션
/// (max_depth, one_filesystem, metric, top) 은 CLI 와 같은 의미를 따른다.
fn build_node(path: &std::path::Path, opts: &scan::Options, depth: usize) -> GuiNode {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    let mut size = 0u64;
    let mut file_count = 0u64;
    let mut children = Vec::new();

    if let Ok(entries) = std::fs::read_dir(path) {
        for entry in entries.flatten() {
            if crate::CANCELLED.load(Ordering::Relaxed) {
                break;
            }
            let meta = match entry.metadata() {
                Ok(m) => m,
                Err(_) => continue,
            };
            let p = entry.path();
            if meta.is_file() {
                size += scan::file_size(&meta, opts.metric);
                file_count += 1;
            } else if meta.is_dir() {
                if opts.max_depth == 0 || depth + 1 < opts.max_depth {
                    let child = build_node(&p, opts, depth + 1);
                    size += child.size;
                    file_count += child.file_count;
                    children.push(child);
                }
            }
        }
    }

    // 큰 디렉토리가 먼저 오게 정렬 (treemap/rings 에서 크기 순 배치)
    children.sort_by(|a, b| b.size.cmp(&a.size));
    if opts.top > 0 {
        children.truncate(opts.top);
    }

    let node_path = path.to_string_lossy().into_owned();
    GuiNode {
        name,
        path: node_path,
        size,
        file_count,
        children,
    }
}

pub fn run(root: &str, opts: &scan::Options, port: u16, open_browser: bool) {
    let root_node = build_node(std::path::Path::new(root), opts, 0);
    let json = Arc::new(serde_json::to_string(&root_node).unwrap());

    let listener = match TcpListener::bind(("127.0.0.1", port)) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("포트 {} 대기 실패: {}", port, e);
            std::process::exit(1);
        }
    };
    let actual_port = listener.local_addr().map(|a| a.port()).unwrap_or(port);

    println!("GUI: http://127.0.0.1:{}/ (중단: Ctrl-C)", actual_port);
    if open_browser {
        let url = format!("http://127.0.0.1:{}/", actual_port);
        thread::spawn(move || {
            let _ = std::process::Command::new("xdg-open").arg(&url).status();
        });
    }

    for stream in listener.incoming() {
        if crate::CANCELLED.load(Ordering::Relaxed) {
            break;
        }
        match stream {
            Ok(s) => {
                let json = Arc::clone(&json);
                // 요청 하나마다 스레드: 동시 접속이 여러 개라도 막히지 않는다
                thread::spawn(move || handle(s, &json));
            }
            Err(_) => break,
        }
    }
    println!("GUI 종료");
}

fn handle(mut stream: std::net::TcpStream, json: &str) {
    let mut buf = [0u8; 4096];
    let mut req_len = 0;
    loop {
        match stream.read(&mut buf[req_len..]) {
            Ok(0) => return,
            Ok(n) => {
                req_len += n;
                if req_len >= buf.len() || buf[..req_len].windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            Err(_) => return,
        }
    }
    let request = String::from_utf8_lossy(&buf[..req_len]);
    let path = request
        .lines()
        .next()
        .and_then(|l| l.split(' ').nth(1))
        .unwrap_or("/");

    let (status, body, ctype) = match path {
        "/" | "/index.html" => ("200 OK", INDEX_HTML, "text/html; charset=utf-8"),
        "/app.js" => ("200 OK", APP_JS, "application/javascript; charset=utf-8"),
        "/data.json" => ("200 OK", json, "application/json; charset=utf-8"),
        _ => ("404 Not Found", "not found", "text/plain; charset=utf-8"),
    };

    let resp = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        status,
        ctype,
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.write_all(body.as_bytes());
    let _ = stream.flush();
}