//! The page reports only the text runs its viewport can show: a scroll frame on
//! a long document must not shape and hand over every line in the document.
//!
//! The renderer-level cases (right edge, clipped strips) are in
//! `swiftforge-render/tests/text_culling.rs`.

use swiftforge_page::{InteractivePage, Viewport};

const VIEWPORT: Viewport = Viewport {
    width: 400.0,
    height: 200.0,
};

fn long_page() -> InteractivePage {
    let mut html = String::from("<body style=\"margin:0;font-size:16px;line-height:24px\">");
    for i in 0..200 {
        html.push_str(&format!(
            "<p style=\"margin:0\">para{i} lorem ipsum dolor sit amet</p>"
        ));
    }
    html.push_str("</body>");
    InteractivePage::new(&html, VIEWPORT)
}

fn run_texts(page: &InteractivePage) -> Vec<String> {
    page.text_runs().iter().map(|r| r.text.clone()).collect()
}

#[test]
fn a_long_document_reports_only_its_visible_lines() {
    let mut page = long_page();
    page.render();
    let runs = page.text_runs();
    assert!(!runs.is_empty(), "the page has text on screen");
    assert!(
        runs.len() < 40,
        "200 paragraphs in a 200 px viewport must not all be reported: {} runs",
        runs.len()
    );
    for run in runs {
        assert!(
            run.baseline_y + 0.6 * run.font_size > 0.0
                && run.baseline_y - 1.2 * run.font_size < VIEWPORT.height,
            "a run with nothing inside the viewport was reported at y={}",
            run.baseline_y
        );
    }
    let texts = run_texts(&page);
    assert!(
        texts.iter().any(|t| t.contains("para0 ")),
        "the first paragraph is on screen"
    );
    assert!(
        !texts.iter().any(|t| t.contains("para150 ")),
        "a paragraph near the end is not"
    );
}

#[test]
fn scrolling_replaces_the_reported_lines() {
    let mut page = long_page();
    page.render();
    page.scroll_to(1000.0);
    let runs = page.text_runs();
    assert!(!runs.is_empty(), "the scrolled window has its own text");
    assert!(
        runs.len() < 40,
        "still only what the viewport shows: {}",
        runs.len()
    );
    for run in runs {
        assert!(
            run.baseline_y + 0.6 * run.font_size > 0.0
                && run.baseline_y - 1.2 * run.font_size < VIEWPORT.height,
            "a run with nothing inside the viewport was reported at y={}",
            run.baseline_y
        );
    }
    let texts = run_texts(&page);
    assert!(
        !texts.iter().any(|t| t.contains("para0 ")),
        "the lines that scrolled away are no longer reported"
    );

    // And back up: the top of the document comes back, still culled.
    page.scroll_to(0.0);
    assert!(run_texts(&page).iter().any(|t| t.contains("para0 ")));
}
