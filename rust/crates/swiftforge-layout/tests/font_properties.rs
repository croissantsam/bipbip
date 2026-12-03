#![cfg(target_os = "macos")]
//! `font-family`, `font-weight` and `font-style` reach layout: the face a box's
//! text is set in is carried on the box, and the lines wrap where the drawn face
//! wraps.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, LayoutBox};

fn layout(html: &str) -> LayoutBox {
    let doc = parse(html);
    let sheet = parse_stylesheet("");
    let styles = cascade(&doc, &sheet);
    layout_document(&doc, &styles, 800.0)
}

fn text_box(b: &LayoutBox) -> &LayoutBox {
    if !b.lines.is_empty() {
        return b;
    }
    b.children
        .iter()
        .find_map(|child| {
            if child.lines.is_empty() && child.children.is_empty() {
                None
            } else {
                Some(text_box(child))
            }
        })
        .expect("a box with laid out lines")
}

#[test]
fn the_cascade_reaches_the_box() {
    let root = layout(
        "<p style='font-family: Menlo; font-weight: 700; font-style: italic'>Hello</p>",
    );
    let b = text_box(&root);
    assert_eq!(b.font.family, "Menlo");
    assert_eq!(b.font.weight, 700);
    assert!(b.font.italic);
}

#[test]
fn an_unstyled_paragraph_keeps_the_system_face() {
    let root = layout("<p>Hello</p>");
    let b = text_box(&root);
    assert!(b.font.is_default(), "{}", b.font.family);
}

#[test]
fn a_monospace_family_changes_the_line_width() {
    let text = "iiiiiiii";
    let default_root = layout(&format!("<p>{text}</p>"));
    let mono_root = layout(&format!("<p style='font-family: monospace'>{text}</p>"));
    let default_width = text_box(&default_root).lines[0].width;
    let mono_width = text_box(&mono_root).lines[0].width;
    assert!(
        (default_width - mono_width).abs() > 1.0,
        "monospace must change the measure: {default_width} vs {mono_width}"
    );
    // In a monospace face those eight slim glyphs are as wide as eight wide ones.
    let mono_wide = layout("<p style='font-family: monospace'>WWWWWWWW</p>");
    assert!(
        (mono_width - text_box(&mono_wide).lines[0].width).abs() < 0.01,
        "Menlo is monospaced, so layout must measure i and W alike"
    );
}

#[test]
fn bold_text_wraps_earlier_than_regular_text() {
    let text = "wrapper wrapper";
    let one_line = |style: &str| -> f32 {
        text_box(&layout(&format!("<p style='{style}'>{text}</p>"))).lines[0].width
    };
    let regular_width = one_line("");
    let bold_width = one_line("font-weight: 700");
    assert!(
        bold_width > regular_width,
        "bold must measure wider: {bold_width} vs {regular_width}"
    );

    // A box they disagree about: wide enough for the regular line, too narrow
    // for the bold one. One extra word must fall to a second line, bold only.
    let limit = f32::midpoint(regular_width, bold_width);
    let regular = layout(&format!("<p style='width: {limit}px'>{text}</p>"));
    let bold = layout(&format!("<p style='width: {limit}px; font-weight: 700'>{text}</p>"));
    assert_eq!(
        text_box(&regular).lines.len(),
        1,
        "the regular line must still fit in {limit}px"
    );
    assert_eq!(
        text_box(&bold).lines.len(),
        2,
        "the bold line cannot fit in {limit}px; layout must wrap it"
    );
}

#[test]
fn an_inherited_bold_reaches_children() {
    let root = layout("<div style='font-weight: 700'><p>Hello</p></div>");
    let b = text_box(&root);
    assert_eq!(b.font.weight, 700, "font-weight inherits into the paragraph");
}
