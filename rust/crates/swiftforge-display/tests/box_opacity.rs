#![cfg(target_os = "macos")]
//! `opacity` on a box reaches its own background fill, not only its shadow.
//!
//! `shadow_opacity.rs` covers the shadow factor; this pins the background op so a
//! dropped `b.opacity` in the fill path cannot pass.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_display::{build_display_list, DisplayList, Paint};
use swiftforge_html::parse;
use swiftforge_layout::layout_document;

fn list(html: &str, css: &str) -> DisplayList {
    let doc = parse(html);
    let sheet = parse_stylesheet(css);
    let styles = cascade(&doc, &sheet);
    let root = layout_document(&doc, &styles, 400.0);
    build_display_list(&root)
}

fn fill_opacity(list: &DisplayList, color: (u8, u8, u8)) -> f32 {
    list.items
        .iter()
        .find_map(|item| match &item.paint {
            Paint::FillRect {
                color: c,
                opacity,
                ..
            } if *c == color => Some(*opacity),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no fill of {color:?} in the list"))
}

#[test]
fn a_box_background_is_drawn_at_its_own_opacity() {
    let list = list(
        "<div class='b'>x</div>",
        ".b{width:40px;height:40px;background-color:#ff0000;opacity:0.5}",
    );
    let opacity = fill_opacity(&list, (255, 0, 0));
    assert!(
        (opacity - 0.5).abs() < 0.001,
        "the background paints at {opacity}, not the box opacity 0.5"
    );
}

#[test]
fn an_opaque_box_paints_its_background_at_full_opacity() {
    let list = list(
        "<div class='b'>x</div>",
        ".b{width:40px;height:40px;background-color:#00ff00}",
    );
    assert!((fill_opacity(&list, (0, 255, 0)) - 1.0).abs() < 0.001);
}
