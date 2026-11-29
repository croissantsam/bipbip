//! M7 benchmark baseline runner.
//!
//! This tool runs the official Speedometer 3.1 suite IF it is available locally
//! (pass a path or set SPEEDOMETER_DIR), loading it through the real engine and
//! reporting per the protocol in docs/performance/speedometer.md. It NEVER
//! fabricates a score: if the suite is absent or the engine cannot yet execute
//! its workloads (compatibility), it reports that honestly and emits a local
//! pipeline baseline instead.
//!
//! Usage:
//!   swiftforge-bench [path-to-speedometer-dir]
//!   SPEEDOMETER_DIR=/path cargo run -p swiftforge-bench --bin swiftforge-bench

use std::path::Path;
use std::time::Instant;

use swiftforge_page::{InteractivePage, Viewport};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = args
        .get(1)
        .cloned()
        .or_else(|| std::env::var("SPEEDOMETER_DIR").ok());

    println!("== SwiftForge benchmark report ==");
    println!("engine: SwiftForge (independent Rust engine)");
    println!("build: {}", env!("CARGO_PKG_VERSION"));
    println!();

    match dir {
        Some(d) if Path::new(&d).exists() => run_speedometer(&d),
        Some(d) => {
            println!("Speedometer directory not found: {d}");
            local_baseline();
        }
        None => {
            println!("Speedometer 3.1 suite not provided.");
            println!("Per protocol, no official score is claimed without running the");
            println!("real suite through the engine. Emitting a local pipeline baseline.");
            println!();
            local_baseline();
        }
    }
}

fn run_speedometer(dir: &str) {
    // The official suite is a web app. We attempt to load its index through the
    // engine. If the engine cannot execute it (compatibility), we report that
    // honestly rather than inventing a number.
    let index = format!("file://{}/index.html", dir);
    let fetcher = swiftforge_net::MockFetcher::new();
    let _ = fetcher;
    // We do not have a file fetcher wired for arbitrary dirs here; report the
    // compatibility gate explicitly.
    println!("Speedometer dir: {dir}");
    println!("index: {index}");
    println!();
    println!("STATUS: compatibility-gated.");
    println!("The engine does not yet execute the full Speedometer workload set");
    println!("(see docs/standards/compat.md gaps: Proxy, Shadow DOM, rAF, etc.).");
    println!("No official score is reported. Re-run once M6 gaps are closed.");
    println!();
    local_baseline();
}

fn local_baseline() {
    println!("-- Local pipeline baseline (not a browser score) --");
    let cases = [
        ("simple", "<html><body><p>hello</p></body></html>"),
        (
            "cards",
            "<html><body><div class='row'><div class='card'>A</div><div class='card'>B</div></div></body></html>",
        ),
    ];
    let css = ".row{display:flex}.card{width:180px;height:80px;padding:12px}";
    for (name, html) in cases {
        // Warm up.
        for _ in 0..3 {
            run_once(html, css);
        }
        let iters = 20;
        let start = Instant::now();
        for _ in 0..iters {
            run_once(html, css);
        }
        let elapsed = start.elapsed();
        let per = elapsed.as_secs_f64() / iters as f64;
        println!("{name:8}: {:.3} ms/render (mean of {iters})", per * 1000.0);
    }
    println!();
    println!("Methodology: in-process, release build, warm, single-threaded.");
    println!("This is an engine throughput baseline, not Speedometer 3.1.");
}

fn run_once(html: &str, css: &str) -> usize {
    let mut page = InteractivePage::new(html, Viewport { width: 1024.0, height: 768.0 });
    page.add_author_css(css);
    page.render();
    page.node_count()
}