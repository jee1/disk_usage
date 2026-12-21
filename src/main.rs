mod gui;
mod layout;
mod output;
mod scan;

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

/// Ctrl-C / SIGTERM 수신 여부. 시그널 핸들러에서 직접 설정하고
/// scan 워커들이 폴링한다.
pub static CANCELLED: AtomicBool = AtomicBool::new(false);

/// rayon 스레드 수. 메모리 20MB 이하 목표 때문에 고정한다.
const SCAN_THREADS: usize = 5;

/// 스캔 재귀가 깊은 디렉터리에서 기본 2MB 스택을 넘지 않도록 넉넉히 잡는다(가상 메모리만 예약).
const SCAN_STACK_BYTES: usize = 16 << 20;

extern "C" fn handle_signal(_sig: libc::c_int) {
    CANCELLED.store(true, Ordering::SeqCst);
}

const USAGE: &str = "\
disk_usage — Baobab 대체 디스크 사용량 분석기

사용법: disk_usage [gui] <경로> [옵션]

옵션:
  --json                JSON 출력
  -t, --tree            트리 구조 출력
  --max-depth <n>       최대 깊이 (0=무제한, 기본: 평면 출력 1, 트리/JSON/GUI 무제한)
  -n, --top <n>         각 디렉터리에서 큰 자식 n개만 표시 (0=전부)
  --apparent            apparent(보이는) 크기 사용
  -x, --one-filesystem  같은 파일시스템만 스캔
  -h, --help            도움말 표시

gui 서브커맨드는 treemap/rings 차트를 네이티브 창으로 연다.";

struct Args {
    gui: bool,
    path: PathBuf,
    json: bool,
    tree: bool,
    max_depth: Option<usize>,
    top: usize,
    apparent: bool,
    one_filesystem: bool,
}

enum Parsed {
    Run(Args),
    Help,
}

fn parse_args<I: Iterator<Item = String>>(mut it: I) -> Result<Parsed, String> {
    let mut gui = false;
    let mut path: Option<PathBuf> = None;
    let mut json = false;
    let mut tree = false;
    let mut max_depth = None;
    let mut top = 0;
    let mut apparent = false;
    let mut one_filesystem = false;
    let mut first = true;

    let number = |flag: &str, it: &mut I| -> Result<usize, String> {
        it.next()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| format!("{flag} 에는 0 이상의 정수가 필요합니다"))
    };

    while let Some(arg) = it.next() {
        match arg.as_str() {
            "gui" if first => gui = true,
            "-h" | "--help" => return Ok(Parsed::Help),
            "--json" => json = true,
            "-t" | "--tree" => tree = true,
            "--max-depth" => max_depth = Some(number("--max-depth", &mut it)?),
            "-n" | "--top" => top = number("--top", &mut it)?,
            "--apparent" => apparent = true,
            "-x" | "--one-filesystem" => one_filesystem = true,
            other if other.starts_with('-') => return Err(format!("알 수 없는 옵션: {other}")),
            other if path.is_some() => {
                return Err(format!("경로는 하나만 지정할 수 있습니다: {other}"));
            }
            other => path = Some(PathBuf::from(other)),
        }
        first = false;
    }

    let path = path.ok_or("경로를 지정하세요. --help 참조.")?;
    Ok(Parsed::Run(Args {
        gui,
        path,
        json,
        tree,
        max_depth,
        top,
        apparent,
        one_filesystem,
    }))
}

fn main() {
    // SA_RESTART 없음: 차단된 syscall 은 EINTR 로 깨어난다
    unsafe {
        libc::signal(
            libc::SIGINT,
            handle_signal as *const () as libc::sighandler_t,
        );
        libc::signal(
            libc::SIGTERM,
            handle_signal as *const () as libc::sighandler_t,
        );
    }

    let args = match parse_args(std::env::args().skip(1)) {
        Ok(Parsed::Run(a)) => a,
        Ok(Parsed::Help) => {
            println!("{USAGE}");
            return;
        }
        Err(msg) => {
            eprintln!("{msg}\n\n{USAGE}");
            std::process::exit(1);
        }
    };

    let flat = !args.gui && !args.json && !args.tree;
    if flat && args.max_depth.is_some() {
        eprintln!("--max-depth 는 --tree, --json, gui 에서만 쓰입니다 (기본 출력은 1단계)");
    }
    let opts = scan::Options {
        max_depth: if flat { 1 } else { args.max_depth.unwrap_or(0) },
        one_filesystem: args.one_filesystem,
        metric: if args.apparent {
            scan::Metric::Apparent
        } else {
            scan::Metric::Allocated
        },
        top: args.top,
    };

    if args.gui {
        if let Err(e) = gui::run(args.path, opts) {
            eprintln!("GUI 실패: {e}");
            std::process::exit(1);
        }
        return;
    }

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(SCAN_THREADS)
        .stack_size(SCAN_STACK_BYTES)
        .build()
        .expect("rayon 스레드 풀 생성 실패");
    let result = match pool.install(|| scan::scan(&args.path, &opts)) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{}: {e}", args.path.display());
            std::process::exit(1);
        }
    };

    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());
    let written = if args.json {
        output::print_json(&mut out, &result.root)
    } else if args.tree {
        output::print_tree(&mut out, &result.root)
    } else {
        output::print_flat(&mut out, &result.root)
    }
    .and_then(|()| out.flush());
    match written {
        Ok(()) => {}
        // `| head` 처럼 읽는 쪽이 먼저 닫은 경우는 오류가 아니다
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => return,
        Err(e) => {
            eprintln!("출력 실패: {e}");
            std::process::exit(1);
        }
    }

    if result.unreadable > 0 {
        eprintln!("읽지 못한 항목 {}개", result.unreadable);
    }
    if result.cancelled {
        eprintln!("중단됨 (스캔 완료분은 출력합니다)");
        std::process::exit(130);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Parsed, String> {
        parse_args(args.iter().map(|s| s.to_string()))
    }

    fn run_args(args: &[&str]) -> Args {
        match parse(args) {
            Ok(Parsed::Run(a)) => a,
            _ => panic!("Run 이어야 한다"),
        }
    }

    #[test]
    fn parses_path_and_flags() {
        let a = run_args(&[
            "/usr",
            "--json",
            "-n",
            "3",
            "--max-depth",
            "2",
            "-x",
            "--apparent",
        ]);
        assert!(!a.gui && a.json && a.apparent && a.one_filesystem);
        assert_eq!((a.top, a.max_depth), (3, Some(2)));
        assert_eq!(a.path, PathBuf::from("/usr"));
    }

    #[test]
    fn gui_only_as_first_word() {
        assert!(run_args(&["gui", "/usr"]).gui);
        assert!(parse(&["/usr", "gui"]).is_err());
    }

    #[test]
    fn rejects_bad_input() {
        assert!(parse(&["--bogus", "/usr"]).is_err());
        assert!(parse(&["/usr", "--top", "abc"]).is_err());
        assert!(parse(&["/usr", "--max-depth"]).is_err());
        assert!(parse(&[]).is_err());
    }

    #[test]
    fn help_wins() {
        assert!(matches!(parse(&["gui", "--help"]), Ok(Parsed::Help)));
    }
}
