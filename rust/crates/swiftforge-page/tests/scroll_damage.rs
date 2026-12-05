//! Scroll damage tracking: a frame built by shifting the previous one and
//! painting only the revealed strip must be pixel-identical to a full repaint.

use swiftforge_page::{InteractivePage, Viewport};

fn fixture() -> InteractivePage {
    let mut html = String::from("<body style=\"margin:0\">");
    for i in 0..60 {
        html.push_str(&format!(
            "<div style=\"height:47px;background:#{:02x}{:02x}{:02x};\
             border-bottom:2px solid #101010\">row {i}</div>",
            (i * 17) % 256,
            (i * 41) % 256,
            (i * 73) % 256
        ));
    }
    html.push_str("</body>");
    InteractivePage::new(
        &html,
        Viewport {
            width: 100.0,
            height: 120.0,
        },
    )
}

fn pixels(page: &InteractivePage) -> Vec<u8> {
    page.canvas().expect("a rendered frame").pixels.clone()
}

/// A full pipeline run at the current offset is the reference the damaged
/// frame has to match.
fn assert_matches_a_full_repaint(page: &mut InteractivePage, what: &str) {
    let damaged = pixels(page);
    page.render();
    let full = pixels(page);
    assert_eq!(damaged.len(), full.len(), "{what}: frame size");
    assert_eq!(
        damaged, full,
        "{what}: damaged frame differs from a full repaint"
    );
}

#[test]
fn scrolling_down_matches_a_full_repaint() {
    let mut page = fixture();
    page.render();
    for step in 1..=6 {
        page.scroll_to(step as f32 * 17.0);
    }
    assert_matches_a_full_repaint(&mut page, "scrolling down");
}

#[test]
fn scrolling_back_up_matches_a_full_repaint() {
    let mut page = fixture();
    page.render();
    page.scroll_to(200.0);
    page.scroll_to(120.0);
    page.scroll_to(31.0);
    assert_matches_a_full_repaint(&mut page, "scrolling up");
}

#[test]
fn a_jump_past_the_viewport_matches_a_full_repaint() {
    let mut page = fixture();
    page.render();
    // Larger than the 120 px viewport: there is no overlap to copy, so this
    // must fall back to a full repaint rather than copy nothing.
    page.scroll_to(900.0);
    assert_matches_a_full_repaint(&mut page, "a jump");
}

#[test]
fn fractional_deltas_add_up() {
    let mut page = fixture();
    page.render();
    for _ in 0..5 {
        let next = page.scroll_y() + 0.4;
        page.scroll_to(next);
    }
    // 5 × 0.4 = 2 px of travel: the frame must be at 2 px, not at 1 px.
    page.render();
    let expected = {
        let mut reference = fixture();
        reference.render();
        reference.scroll_to(2.0);
        pixels(&reference)
    };
    assert_eq!(pixels(&page), expected, "the sub-pixel deltas were lost");
}

#[test]
fn a_scroll_keeps_the_text_runs_in_step() {
    let mut page = fixture();
    page.render();
    let before: Vec<(String, f32)> = page
        .text_runs()
        .iter()
        .map(|r| (r.text.clone(), r.baseline_y))
        .collect();
    assert!(
        !before.is_empty(),
        "the fixture must paint text for this check to mean anything"
    );

    page.scroll_to(17.0);
    let after: Vec<(String, f32)> = page
        .text_runs()
        .iter()
        .map(|r| (r.text.clone(), r.baseline_y))
        .collect();
    assert!(!after.is_empty(), "the scrolled frame still has text");

    // Every line visible before and after moved up by exactly the scroll delta;
    // lines that left the viewport (or entered it) are simply not in both sets.
    let mut matched = 0;
    for (text, y) in &after {
        if let Some((_, was)) = before.iter().find(|(t, _)| t == text) {
            assert!(
                (was - y - 17.0).abs() < 0.01,
                "run {text:?} moved by the scroll delta: {was} -> {y}"
            );
            matched += 1;
        }
    }
    assert!(
        matched >= 2,
        "at least two lines are visible before and after, so the check is real: {matched}"
    );
}
