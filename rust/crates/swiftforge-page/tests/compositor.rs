//! Scroll frames with anchored layers: the content is moved by a pixel copy and
//! only the anchored layers are repainted, and the result is the same pixels a
//! full repaint gives.
//!
//! Why: a page with a `position: fixed` or `position: sticky` box used to
//! repaint the whole canvas on every scroll step, because the copy would carry
//! the anchored pixels away. The engine now treats those ranges as layers
//! (`docs/performance/scroll-and-layers.md`). A wrong damage rect leaves stale
//! pixels, so every scroll here is compared byte for byte with a full repaint.

use swiftforge_page::{InteractivePage, Viewport};

fn rows(n: usize, fixed: bool, sticky: bool) -> InteractivePage {
    let mut html = String::from("<body style=\"margin:0;background:#f5f5f7\">");
    if sticky {
        html.push_str("<div style=\"position:sticky;top:0;height:30px;background:#333\"></div>");
    }
    for i in 0..n {
        html.push_str(&format!(
            "<div style=\"height:40px;background:#{:02x}{:02x}{:02x};\
             border-bottom:1px solid #101010\">row {i}</div>",
            (i * 17) % 200 + 40,
            (i * 41) % 200 + 40,
            (i * 73) % 200 + 40
        ));
    }
    if fixed {
        html.push_str(
            "<div style=\"position:fixed;right:8px;bottom:8px;width:60px;height:30px;\
             background:#ff0000\"></div>",
        );
    }
    html.push_str("</body>");
    InteractivePage::new(
        &html,
        Viewport {
            width: 300.0,
            height: 200.0,
        },
    )
}

fn pixels(page: &InteractivePage) -> Vec<u8> {
    page.canvas().expect("a rendered frame").pixels.clone()
}

/// A full pipeline run at `offset` on a fresh page: the reference a copied
/// frame must match.
fn full_repaint(build: impl Fn() -> InteractivePage, offset: f32) -> Vec<u8> {
    let mut page = build();
    page.render();
    page.set_scroll(offset);
    page.render();
    pixels(&page)
}

fn assert_copy_matches_a_full_repaint(
    build: impl Fn() -> InteractivePage,
    offsets: &[f32],
    what: &str,
) {
    let mut page = build();
    page.render();
    for &offset in offsets {
        page.scroll_to(offset);
        let copied = pixels(&page);
        let full = full_repaint(&build, offset);
        assert_eq!(
            copied, full,
            "{what}: the copied frame at {offset} differs from a full repaint"
        );
    }
}

#[test]
fn a_fixed_layer_scrolls_by_copy_and_repaints_only_itself() {
    let mut page = rows(30, true, false);
    page.render();
    let total = page.display_items();
    page.scroll_to(40.0);
    assert!(
        page.last_frame_is_full(),
        "the host still gets a whole surface: the rows moved"
    );
    let (painted, regions) = page.last_scroll_paint().expect("a scroll frame");
    assert!(!regions.is_empty(), "the frame repainted something");
    assert!(
        painted < total / 2,
        "a fixed layer scroll painted {painted} of {total} ops: the content was not moved by copy"
    );
    assert_copy_matches_a_full_repaint(|| rows(30, true, false), &[40.0, 80.0, 400.0, 55.0], "fixed");
}

#[test]
fn a_sticky_layer_scrolls_by_copy_and_repaints_only_itself() {
    let mut page = rows(30, false, true);
    page.render();
    let total = page.display_items();
    page.scroll_to(40.0);
    let (painted, regions) = page.last_scroll_paint().expect("a scroll frame");
    assert!(!regions.is_empty(), "the frame repainted something");
    assert!(
        painted < total / 2,
        "a sticky layer scroll painted {painted} of {total} ops"
    );
    assert_copy_matches_a_full_repaint(
        || rows(30, false, true),
        &[40.0, 80.0, 120.0, 45.0],
        "sticky",
    );
}

#[test]
fn both_anchored_layers_are_repainted_and_nothing_else_is() {
    // A fixed box at the bottom edge and a sticky header at the top: the copy
    // leaves the sticky layer's stale pixels above it and the fixed layer's
    // below it, and both are in the damage.
    assert_copy_matches_a_full_repaint(
        || rows(30, true, true),
        &[40.0, 80.0, 120.0, 160.0],
        "fixed and sticky",
    );
}

#[test]
fn a_page_without_anchored_paint_repaints_only_the_revealed_strip() {
    let mut page = rows(30, false, false);
    page.render();
    let total = page.display_items();
    let height = page.canvas().expect("a frame").height as f32;
    page.scroll_to(40.0);
    let (painted, regions) = page.last_scroll_paint().expect("a scroll frame");
    assert_eq!(regions.len(), 1, "only the revealed strip: {regions:?}");
    let strip = regions[0];
    assert!(
        (strip.y + strip.height - height).abs() < 0.01,
        "scrolling down reveals the bottom strip: {strip:?} of {height}"
    );
    assert!(
        painted < total / 2,
        "the copy moved every row, so only the {painted} ops in the strip repainted, of {total}"
    );
}

#[test]
fn a_scroll_at_device_scale_two_matches_a_full_repaint() {
    let build = || {
        let mut page = rows(30, true, true);
        page.set_device_scale(2.0);
        page
    };
    let mut page = build();
    page.render();
    for offset in [40.0, 80.0, 120.0] {
        page.scroll_to(offset);
        assert_eq!(
            pixels(&page),
            full_repaint(build, offset),
            "at 2x, the copied frame at {offset} differs from a full repaint"
        );
    }
}
