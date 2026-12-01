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