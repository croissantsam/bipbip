#![cfg(target_os = "macos")]
//! A `box-shadow` colour's alpha and the box's `opacity` are two numbers in a
//! stylesheet and one in a display list: the paint op has no colour alpha, so the
//! builder multiplies them — `opacity: box_opacity * shadow.color.3`.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_display::{build_display_list, DisplayList, Paint};
use swiftforge_html::parse;
use swiftforge_layout::layout_document;

fn list(html: &str) -> DisplayList {
    let doc = parse(html);
    let sheet = parse_stylesheet("");
    let styles = cascade(&doc, &sheet);
    let root = layout_document(&doc, &styles, 400.0);
    build_display_list(&root)
}

/// The opacity of the one outer shadow op.
fn shadow_opacity(list: &DisplayList) -> f32 {
    list.items
        .iter()
        .find_map(|item| match &item.paint {
            Paint::BoxShadow {
                inset: false,
                opacity,
                ..
            } => Some(*opacity),
            _ => None,
        })
        .expect("the list has an outer shadow")
}

/// Two factors, one op: `rgba(…, 0.5)` on an `opacity: 0.5` box is 0.25, and each
/// factor alone leaves its own value — so a dropped factor cannot pass.
#[test]
fn a_shadow_colour_alpha_is_multiplied_into_its_opacity() {
    for (styles, expected) in [
        ("opacity: 0.5; box-shadow: 0 0 0 rgba(0, 0, 0, 0.5)", 0.25),
        ("box-shadow: 0 0 0 rgba(0, 0, 0, 0.5)", 0.5),
        ("opacity: 0.5; box-shadow: 0 0 0 #000", 0.5),
        ("opacity: 0.5; box-shadow: 0 0 0 rgba(0, 0, 0, 0.8)", 0.4),
    ] {
        let list = list(&format!(
            "<div style='width: 40px; height: 40px; {styles}'>x</div>"
        ));
        let opacity = shadow_opacity(&list);
        assert!(
            (opacity - expected).abs() < 0.001,
            "{styles}: the shadow paints at {opacity}, the two factors multiply to {expected}"
        );
    }
}
