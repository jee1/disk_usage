mod scan;

use std::sync::atomic::{AtomicBool, Ordering};

pub static CANCELLED: AtomicBool = AtomicBool::new(false);

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprintln!("사용법: {} <디렉토리>", args[0]);
        std::process::exit(1);
    }

    let root = std::path::PathBuf::from(&args[1]);
    if !root.exists() {
        eprintln!("경로를 찾을 수 없음: {}", root.display());
        std::process::exit(1);
    }

    // Limit rayon threads to keep memory under 20MB
    unsafe {
        std::env::set_var("RAYON_NUM_THREADS", "5");
    }

    let opts = scan::Options {
        top: 20,
        json: false,
        tree: false,
        tree_depth: 3,
    };

    // Set up signal handler
    unsafe {
        libc::signal(libc::SIGINT, signal_handler as *const () as libc::sighandler_t);
        libc::signal(libc::SIGTERM, signal_handler as *const () as libc::sighandler_t);
    }

    let result = scan::scan(&root, &opts);
    scan::print(&result, &opts);
}

extern "C" fn signal_handler(_sig: libc::c_int) {
    CANCELLED.store(true, Ordering::Relaxed);
}