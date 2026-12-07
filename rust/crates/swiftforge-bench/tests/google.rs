//! Headless "start" smoke test: load the real Google.com home page HTML
//! (saved fixture, fetched from https://www.google.com) through the engine,
//! then lay out and paint it.
//!
//! This is the Phase-0 success criterion from docs/plans/google-com.md:
//! "Page charge sans crash; layout visuellement correct (header, search bar,
//! footer)". No network is required; the fixture is the real 287 KB page.
//!
//! Note: the software rasterizer paints boxes/images only; glyphs are emitted
//! as `TextRun`s for the Swift host to rasterize with CoreText. So a mostly
//! white page legitimately has 0 non-white pixels in the software canvas.
//!
//! Inline JS is opt-in (`SF_GOOGLE_JS=1`): Google ships ~287 KB of minified
//! script whose parse alone costs minutes, and full JS execution is Phase 2.

use swiftforge_page::{InteractivePage, Viewport};

const GOOGLE_HTML: &str = include_str!("google_home.html");

/// What an observer flush costs on a real page: nothing while the host has not
/// republished a frame, and the delivery path itself when it has. Geometry comes
/// from the page's own layout (the boxes it painted), so the numbers include a
/// full page's box list (~2 000 nodes for this fixture).
#[test]
fn observer_flush_cost_on_the_google_home() {
    use std::time::Instant;

    let mut page = InteractivePage::new(
        GOOGLE_HTML,
        Viewport {
            width: 1024.0,
            height: 768.0,
        },
    );
    page.set_max_nodes(200_000);
    page.render();
    page.run_script(
        "window.__obs = 0;\
         var io = new IntersectionObserver(function(entries) { window.__obs += entries.length; });\
         io.observe(document.body);",
    )
    .expect("observer script");
    page.flush_observers();
    let delivered = page
        .run_script("window.__obs")
        .expect("read counter")
        .to_string();
    assert_eq!(delivered, "1", "the first flush must report the observed body");

    // Unchanged frame: one revision comparison, no work.
    const IDLE: u32 = 200;
    let t = Instant::now();
    for _ in 0..IDLE {
        page.flush_observers();
    }
    let idle = t.elapsed();
    let after_idle = page
        .run_script("window.__obs")
        .expect("read counter")
        .to_string();
    assert_eq!(after_idle, "1", "an unchanged frame must not report again");

    // Republished frames (render + flush) against the same renders with no
    // observer, so the delta is the observer path and not the render.
    const FRAMES: u32 = 10;
    let t = Instant::now();
    for _ in 0..FRAMES {
        page.render();
        page.flush_observers();
    }
    let with_observers = t.elapsed();

    page.run_script("io.disconnect();").ok();
    let t = Instant::now();
    for _ in 0..FRAMES {
        page.render();
    }
    let without = t.elapsed();

    println!(
        "observer flush on google: idle={:.0}ns/flush, render+flush={:.2}ms/frame, render={:.2}ms/frame, observer delta={:.3}ms/frame",
        idle.as_nanos() as f64 / f64::from(IDLE),
        with_observers.as_secs_f64() * 1000.0 / f64::from(FRAMES),
        without.as_secs_f64() * 1000.0 / f64::from(FRAMES),
        (with_observers.as_secs_f64() - without.as_secs_f64()) * 1000.0 / f64::from(FRAMES),
    );
}

#[test]
fn google_home_loads_and_renders() {
    let vp = Viewport {
        width: 1024.0,
        height: 768.0,
    };
    let mut page = InteractivePage::new(GOOGLE_HTML, vp);
    page.set_step_budget(150_000);
    page.set_pump_budget(1000);
    page.set_max_nodes(200_000);

    // Optionally run inline scripts (slow: parsing Google's bundle dominates).
    let (script_errors, ran) = if std::env::var("SF_GOOGLE_JS").is_ok() {
        (page.run_inline_scripts(), page.module_count())
    } else {
        (Vec::new(), 0)
    };
    for (i, e) in script_errors.iter().take(12).enumerate() {
        eprintln!("script_err[{i}]: {e}");
    }

    // Paint, reading the canvas dimensions, then release the borrow.
    let (canvas_w, canvas_h) = {
        let canvas = page.render();
        (canvas.width, canvas.height)
    };
    let display_items = page.display_items();

    let mut all_text = String::new();
    for run in page.text_runs() {
        all_text.push_str(&run.text);
        all_text.push(' ');
    }
    let lower = all_text.to_lowercase();
    let text_run_count = page.text_runs().len();

    println!(
        "google: display_items={display_items} text_runs={text_run_count} canvas={canvas_w}x{canvas_h} inline_script_errors={} modules={ran}",
        script_errors.len()
    );
    println!("google text: {}", &all_text[..all_text.len().min(300)]);

    assert_eq!(
        (canvas_w, canvas_h),
        (1024, 768),
        "canvas size does not match the viewport"
    );
    assert!(
        display_items > 0,
        "google.com produced no display items (layout failed)"
    );
    assert!(
        text_run_count > 0,
        "google.com produced no text runs (no glyphs to rasterize)"
    );
    // The page is the real Google home page: it must contain its own name.
    assert!(
        lower.contains("google"),
        "rendered text does not contain 'Google'; got: {}",
        &all_text[..all_text.len().min(400)]
    );
}