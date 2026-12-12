//! Run one WPT reftest and print one line.
//!
//! Why one process per file: a reftest can run script, and a page that hangs or
//! aborts must not take a 10 000-file run down with it. This binary judges one
//! file and writes `RESULT<TAB>PASS|FAIL|UNSUPPORTED<TAB>detail`.
//!
//! Usage:
//!   wpt_reftest --root DIR [--subset css] --list
//!   wpt_reftest --root DIR <path relative to root>
//!
//! Environment: `SF_WPT_DIR` is the default `--root`.
//!
//! The exit code is 0 unless the arguments are wrong (4): the verdict is the
//! output, not the status.

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use swiftforge_wpt::{discover, reftest, Verdict};

/// The stack the JavaScript interpreter needs for a deeply nested page.
const STACK_BYTES: usize = 64 * 1024 * 1024;
/// How long one file may take before the watchdog answers for it.
const WATCHDOG_SECS: u64 = 60;

/// True once a verdict has been written, so the watchdog cannot split the line.
static VERDICT_WRITTEN: AtomicBool = AtomicBool::new(false);

fn emit(line: &str) {
    VERDICT_WRITTEN.store(true, Ordering::SeqCst);
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "RESULT\t{line}");
    let _ = out.flush();
}

fn usage() {
    eprintln!(
        "Usage: wpt_reftest --root DIR [--subset css] --list\n       wpt_reftest --root DIR <test path>"
    );
}

fn main() -> ExitCode {
    let mut root = PathBuf::from(std::env::var("SF_WPT_DIR").unwrap_or_else(|_| "/tmp/wpt".into()));
    let mut subset = "css".to_string();
    let mut list = false;
    let mut file: Option<String> = None;
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        match arg.as_str() {
            "--root" | "--suite" => {
                let Some(value) = args.get(index + 1) else {
                    usage();
                    return ExitCode::from(4);
                };
                root = PathBuf::from(value);
                index += 2;
            }
            "--subset" => {
                let Some(value) = args.get(index + 1) else {
                    usage();
                    return ExitCode::from(4);
                };
                subset = value.clone();
                index += 2;
            }
            "--list" => {
                list = true;
                index += 1;
            }
            "-h" | "--help" => {
                usage();
                return ExitCode::SUCCESS;
            }
            other if other.starts_with("--root=") => {
                root = PathBuf::from(&other["--root=".len()..]);
                index += 1;
            }
            other if other.starts_with("--subset=") => {
                subset = other["--subset=".len()..].to_string();
                index += 1;
            }
            other if other.starts_with("--") => {
                eprintln!("unknown argument: {other}");
                usage();
                return ExitCode::from(4);
            }
            other => {
                file = Some(other.to_string());
                index += 1;
            }
        }
    }

    if list {
        for path in discover::find_tests(&root, &subset) {
            println!("{path}");
        }
        return ExitCode::SUCCESS;
    }
    let Some(file) = file else {
        usage();
        return ExitCode::from(4);
    };

    // The interpreter needs more stack than the main thread has, and the page
    // must not run on a stack a test can overflow.
    let (sender, receiver) = std::sync::mpsc::channel();
    let worker_root = root.clone();
    let spawned = std::thread::Builder::new()
        .stack_size(STACK_BYTES)
        .spawn(move || {
            let verdict = reftest(&file, &worker_root);
            let _ = sender.send(verdict);
        });
    if let Err(error) = spawned {
        emit(&Verdict::Fail(format!("cannot start the worker: {error}")).line());
        return ExitCode::SUCCESS;
    }

    // A page that never returns is answered for, and the run goes on.
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(WATCHDOG_SECS));
        if !VERDICT_WRITTEN.load(Ordering::SeqCst) {
            emit(&Verdict::Fail(format!("timeout ({WATCHDOG_SECS} s)")).line());
            std::process::exit(0);
        }
    });

    match receiver.recv() {
        Ok(verdict) => emit(&verdict.line()),
        Err(_) => emit(&Verdict::Fail("the worker died without a verdict".into()).line()),
    }
    ExitCode::SUCCESS
}
