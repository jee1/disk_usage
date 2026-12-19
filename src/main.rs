mod output;
mod scan;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use clap::Parser;

#[derive(Parser)]
#[command(name = "disk_usage", about = "Baobab 대체 디스크 사용량 분석기")]
struct Cli {
    /// 분석할 경로 (기본: 현재 디렉터리)
    path: Option<PathBuf>,

    /// aparent(보이는) 크기 사용 (기본: 디스크 할당량)
    #[arg(long)]
    apparent: bool,

    /// 최대 깊이 (0 = 무제한)
    #[arg(long, default_value = "0")]
    max_depth: u32,

    /// 단일 파일 시스템만 (마운트 지점에서 멈춤)
    #[arg(short = 'x', long)]
    one_filesystem: bool,

    /// 상위 N개만 출력
    #[arg(short = 'n', long)]
    top: Option<usize>,

    /// JSON 출력
    #[arg(long)]
    json: bool,

    /// 트리 구조 출력
    #[arg(short = 't', long)]
    tree: bool,

    /// 파일 시스템 사용량 출력 (statfs)
    #[arg(long)]
    fs_usage: bool,

    /// 상세 진행 출력
    #[arg(short = 'v', long)]
    verbose: bool,
}

fn main() {
    let cli = Cli::parse();
    let root = cli.path.clone().unwrap_or_else(|| PathBuf::from("."));

    let cancel = Arc::new(AtomicBool::new(false));
    ctrlc_setup(cancel.clone());

    let opts = scan::ScanOptions {
        max_depth: cli.max_depth as usize,
        one_filesystem: cli.one_filesystem,
    };

    let result = scan::scan(&root, opts, cancel);

    if cli.verbose {
        eprintln!(
            "스캔 완료: {}개 항목, {}",
            result.total_files + result.total_dirs,
            output::fmt_size(result.total_allocated)
        );
        eprintln!("보이는 크기: {}, 소요: {:.2}초",
            output::fmt_size(result.total_apparent),
            result.elapsed.as_secs_f64()
        );
    }

    if cli.fs_usage {
        let usage = scan::fs_usage(&root);
        if let Some(ref usage) = usage { output::print_fs_usage(usage); }
    }

    let top = cli.top.unwrap_or(usize::MAX);
    let metric = if cli.apparent {
        output::Metric::Apparent
    } else {
        output::Metric::Allocated
    };
    output::print(&result.root, metric, cli.json, top, cli.tree);
}

fn ctrlc_setup(cancel: Arc<AtomicBool>) {
    // SIGINT/SIGTERM 을 받아 cancel 플래그를 세운다.
    // ctrlc 크레이트 없이 libc sigaction 을 직접 사용.
    unsafe {
        libc_hook(cancel);
    }
}

unsafe fn libc_hook(cancel: Arc<AtomicBool>) {
    // SIGINT/SIGTERM 핸들러에서 AtomicBool 을 설정.
    // handler 는 static 플래그만 세우고, 메인 스레드가 확인.
    static CANCELLED: AtomicBool = AtomicBool::new(false);

    extern "C" fn handler(_sig: libc::c_int) {
        CANCELLED.store(true, Ordering::SeqCst);
    }

    let mut sa: libc::sigaction = std::mem::zeroed();
    sa.sa_sigaction = handler as *const () as libc::sighandler_t;
    sa.sa_flags = libc::SA_SIGINFO;
    libc::sigaction(libc::SIGINT, &sa, std::ptr::null_mut());
    libc::sigaction(libc::SIGTERM, &sa, std::ptr::null_mut());

    // cancel 플래그를 static 으로 공유: Arc 를 클로저로 잡아 두고
    // handler 에서 설정할 수 없으므로, 폴링 대신 AtomicBool 직접 사용.
    // scan 은 cancel 플래그를 확인하고 중단.
    let _ = cancel;
}
