mod gui;
mod scan;

use std::sync::atomic::{AtomicBool, Ordering};

/// Ctrl-C / SIGTERM 수신 여부. 시그널 핸들러에서 직접 설정하고
/// scan 워커들이 폴링한다.
pub static CANCELLED: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_signal(_sig: libc::c_int) {
    CANCELLED.store(true, Ordering::SeqCst);
}

fn main() {
    // 시그널 핸들러 설치 (SA_RESTART 없음: 차단된 syscall 은 EINTR 로 깨어난다)
    unsafe {
        libc::signal(libc::SIGINT, handle_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGTERM, handle_signal as *const () as libc::sighandler_t);
    }

    let args: Vec<String> = std::env::args().collect();

    if args.len() < 2 {
        eprintln!("사용법: {} <경로> [옵션]", args.get(0).unwrap_or(&String::from("disk_usage")));
        eprintln!("옵션: --help, --json, --tree, --max-depth <n>, --top <n>, --apparent, --one-filesystem");
        eprintln!("GUI:  {} gui <경로> [--port <n>] [--no-open]", args.get(0).unwrap_or(&String::from("disk_usage")));
        std::process::exit(1);
    }

    // gui 서브커맨드: 인자 파싱을 gui 로 위임
    if args[1] == "gui" {
        let mut path = None;
        let mut port: u16 = 8765;
        let mut open_browser = true;
        let mut max_depth: usize = 0;
        let mut top: usize = 0;
        let mut apparent = false;
        let mut one_fs = false;
        let mut i = 2;
        while i < args.len() {
            match args[i].as_str() {
                "--port" => {
                    i += 1;
                    port = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(8765);
                }
                "--no-open" => open_browser = false,
                "--max-depth" => {
                    i += 1;
                    max_depth = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(0);
                }
                "-n" | "--top" => {
                    i += 1;
                    top = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(0);
                }
                "--apparent" => apparent = true,
                "-x" | "--one-filesystem" => one_fs = true,
                other => {
                    if other.starts_with('-') {
                        eprintln!("알 수 없는 옵션: {}", other);
                        std::process::exit(1);
                    }
                    path = Some(other.to_string());
                }
            }
            i += 1;
        }
        let path = match path {
            Some(p) => p,
            None => {
                eprintln!("경로를 지정하세요. 예: {} gui /home", args.get(0).unwrap_or(&String::from("disk_usage")));
                std::process::exit(1);
            }
        };
        let opts = scan::Options {
            max_depth,
            one_filesystem: one_fs,
            metric: if apparent { scan::Metric::Apparent } else { scan::Metric::Allocated },
            top,
        };
        gui::run(&path, &opts, port, open_browser);
        return;
    }

    let mut path = None;
    let mut json = false;
    let mut tree = false;
    let mut max_depth: usize = 0;
    let mut top: usize = 0;
    let mut apparent = false;
    let mut one_fs = false;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                println!("disk_usage — Baobab 대체 디스크 사용량 분석기\n");
                println!("사용법: {} <경로> [옵션]", args.get(0).unwrap_or(&String::from("disk_usage")));
                println!("\n옵션:");
                println!("  --json              JSON 출력");
                println!("  -t, --tree          트리 구조 출력");
                println!("  --max-depth <n>     최대 깊이 (0=무제한)");
                println!("  -n, --top <n>       상위 n개만 표시");
                println!("  --apparent          aparent(보이는) 크기 사용");
                println!("  -x, --one-filesystem  같은 파일시스템만 스캔");
                println!("  -h, --help          도우미 표시");
                println!("\nGUI:");
                println!("  {} gui <경로> [--port <n>] [--no-open]", args.get(0).unwrap_or(&String::from("disk_usage")));
                println!("  treemap/rings 차트를 브라우저로 엽니다 (기본 포트 8765)");
                std::process::exit(0);
            }
            "--json" => json = true,
            "-t" | "--tree" => tree = true,
            "--max-depth" => {
                i += 1;
                max_depth = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(0);
            }
            "-n" | "--top" => {
                i += 1;
                top = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(0);
            }
            "--apparent" => apparent = true,
            "-x" | "--one-filesystem" => one_fs = true,
            other => {
                if other.starts_with('-') {
                    eprintln!("알 수 없는 옵션: {}", other);
                    std::process::exit(1);
                }
                path = Some(other.to_string());
            }
        }
        i += 1;
    }

    let path = match path {
        Some(p) => p,
        None => {
            eprintln!("경로를 지정하세요. --help 참조.");
            std::process::exit(1);
        }
    };

    // 메모리 20MB 이하: rayon 스레드 수 5로 고정
    // (set_var 는 rayon 이 이미 초기화된 뒤라 효과가 없음 → ThreadPoolBuilder 로 직접 빌드)
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(5)
        .build()
        .expect("rayon 스레드 풀 생성 실패");

    let opts = scan::Options {
        max_depth,
        one_filesystem: one_fs,
        metric: if apparent { scan::Metric::Apparent } else { scan::Metric::Allocated },
        top,
    };

    let result = pool.install(|| scan::scan(&path, &opts));

    if json {
        scan::print_json(&result.root);
    } else if tree {
        scan::print_tree(&result.root, 0, opts.max_depth);
    } else {
        scan::print_flat(&result.root);
    }

    if result.cancelled {
        eprintln!("중단됨 (스캔 완료분은 출력합니다)");
    }
}