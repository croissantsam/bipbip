//! Multi-site render probe: navigate to several diverse real sites and report
//! what renders (display items, text runs, console errors, failed modules).
//! Ignored by default (needs network). Run with:
//!   cargo test -p swiftforge-bench --test multi_site_render -- --ignored --nocapture

use swiftforge_net::UreqFetcher;
use swiftforge_page::{navigate, Viewport};

struct Site {
    name: &'static str,
    url: &'static str,
}

const SITES: &[Site] = &[
    Site { name: "example", url: "https://example.com/" },
    Site { name: "hn", url: "https://news.ycombinator.com/" },
    Site { name: "wikipedia", url: "https://en.wikipedia.org/wiki/Web_browser" },
    Site { name: "react", url: "https://react.dev/" },
    Site { name: "mdn", url: "https://developer.mozilla.org/en-US/docs/Web/HTML" },
];

#[test]
#[ignore]
fn multi_site_render() {
    let only = std::env::var("SF_SITE").ok();
    for s in SITES {
        if let Some(o) = &only {
            if s.name != o {
                continue;
            }
        }
        let name = s.name;
        let url = s.url;
        let h = std::thread::Builder::new()
            .stack_size(256 * 1024 * 1024)
            .spawn(move || run_site(name, url))
            .unwrap();
        if h.join().is_err() {
            eprintln!("[{name}] PANIC");
        }
    }
}

fn run_site(name: &str, url: &str) {
    let (mut page, report) = match navigate(&UreqFetcher::new(), url, Viewport { width: 1280.0, height: 900.0 }) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("[{name}] NAV ERR: {e}");
            return;
        }
    };
    eprintln!("[{name}] failed={} scripts={} modules={}", report.failed.len(), report.scripts, page.module_count());
    for e in report.failed.iter().take(5) {
        eprintln!("[{name}] FAIL: {e}");
    }
    for _ in 0..300 {
        let _ = page.run_script("0");
    }
    let _ = page.render();
    eprintln!("[{name}] display_items={} text_runs={}", page.display_items(), page.text_runs().len());
    let mut texts: Vec<String> = page.text_runs().iter().map(|r| r.text.clone()).collect();
    texts.sort();
    texts.dedup();
    for t in texts.iter().take(10) {
        eprintln!("[{name}] TEXT {t:?}");
    }
    let console = page.console_output();
    eprintln!("[{name}] console({}):", console.len());
    for m in console.iter().take(10) {
        eprintln!("[{name}] {m}");
    }
}