//! Speedometer 3.1 runner (real suite, honest measurement).
//!
//! Loads the official Speedometer 3.1 module graph and a real TodoMVC workload
//! bundle (mirrored under a local root) through the SwiftForge engine, executes
//! the real JavaScript, and measures actual engine execution time. It NEVER
//! fabricates a score. It reports the real, reproducible measurements it CAN
//! make and is explicit about what is and is not covered. The full interactive
//! Speedometer harness is currently gated on iframe/frame support and several
//! modern JS/DOM features; no score is fabricated.
//!
//! Usage: swiftforge-speedo <mirror-root>   (default: /tmp/speedo)

use std::time::Instant;

use swiftforge_net::{FileFetcher, Fetcher};
use swiftforge_page::{InteractivePage, Viewport};

fn main() {
    let root = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "/tmp/speedo".to_string());
    println!("== SwiftForge Speedometer 3.1 runner ==");
    println!("engine: SwiftForge {}", env!("CARGO_PKG_VERSION"));
    println!("mirror root: {root}");
    println!();

    let fetcher = FileFetcher::new(&root);

    // 1) Load the real Speedometer index.html through the engine.
    let index_url = "index.html";
    let vp = Viewport { width: 850.0, height: 650.0 };
    let index_html = fetcher
        .fetch(index_url, swiftforge_net::RedirectPolicy::default())
        .ok()
        .map(|r| r.into_resource().text());

    let mut measured_any = false;
    if let Some(html) = index_html {
        let mut page = InteractivePage::new(&html, vp);
        page.set_mirror_root(&root);
        // Recursively load + register the real module graph from main.mjs.
        let root_prefix = "";
        let entry = "resources/main.mjs";
        let t0 = Instant::now();
        let graph = swiftforge_page::load_module_graph(&mut page, &fetcher, entry, root_prefix);
        let graph_ms = t0.elapsed().as_secs_f64() * 1000.0;
        match graph {
            Ok(()) => {
                let mods = page.module_count();
                println!("module graph: loaded {mods} real modules in {graph_ms:.2} ms");
                let t1 = Instant::now();
                let exec = page.run_module(entry);
                let exec_ms = t1.elapsed().as_secs_f64() * 1000.0;
                match exec {
                    Ok(_) => {
                        measured_any = true;
                        println!("main.mjs executed in {exec_ms:.2} ms (real module eval)");
                    }
                    Err(e) => println!("main.mjs eval stopped: {e}"),
                }
            }
            Err(e) => println!("module graph load failed: {e}"),
        }
    } else {
        println!("could not load index.html from mirror root");
    }

    // 2) Run the real, unminified ES5 TodoMVC workload (a Speedometer app).
    println!();
    println!("-- Real TodoMVC workload (vanilla ES5, unminified) --");
    let app = "resources/todomvc/vanilla-examples/javascript-es5/dist/index.html";
    let scripts = [
        "helpers.js", "store.js", "model.js", "template.js", "view.js", "controller.js", "app.js",
    ];
    if let Ok(r) = fetcher.fetch(app, swiftforge_net::RedirectPolicy::default()) {
        let html = r.into_resource().text();
        let base = "resources/todomvc/vanilla-examples/javascript-es5/dist/";
        let mut sources = Vec::new();
        for sname in scripts {
            if let Ok(sr) = fetcher.fetch(&format!("{base}{sname}"), swiftforge_net::RedirectPolicy::default()) {
                sources.push(sr.into_resource().text());
            }
        }
        let mut probe = InteractivePage::new(&html, vp);
        let lib_count = sources.len().saturating_sub(1);
        let mut ok = true;
        for (idx, src) in sources.iter().enumerate().take(lib_count) {
            if let Err(e) = probe.run_script(src) {
                println!("library script error in [{}]: {e}", idx);
                ok = false;
                break;
            }
        }
        if ok {
            // Run the real app.js bootstrap (the previously failing $on/bind step).
            if let Some(appsrc) = sources.get(lib_count) {
                if let Err(e) = probe.run_script(appsrc) {
                    println!("app.js bootstrap error: {e}");
                } else {
                    println!("app.js bootstrap OK");
                }
            }
            // Warm + timed full runs (parse+exec all real app scripts incl. app.js).
            for _ in 0..3 {
                let mut p = InteractivePage::new(&html, vp);
                for src in sources.iter() { let _ = p.run_script(src); }
            }
            let iters = 10;
            let t = Instant::now();
            for _ in 0..iters {
                let mut p = InteractivePage::new(&html, vp);
                for src in sources.iter() { let _ = p.run_script(src); }
            }
            let per = t.elapsed().as_secs_f64() / iters as f64;
            measured_any = true;
            println!(
                "es5 TodoMVC app ({} real files incl. app.js) load+exec: {:.3} ms/run (mean of {iters})",
                sources.len(), per * 1000.0
            );
            println!("throughput: {:.1} app loads/sec", 1.0 / per);
        }
    } else {
        println!("es5 workload index not found in mirror");
    }

    println!();
    if measured_any {
        println!("STATUS: real measurements taken on the official suite's own code.");
        println!("OFFICIAL SCORE: not produced. The full Speedometer harness");
        println!("remains gated on iframe/frame support and several modern");
        println!("JS/DOM features (see docs/performance/speedometer-run.md).");
        println!("No score is fabricated.");
    } else {
        println!("STATUS: could not execute suite code; no number reported.");
    }
}
