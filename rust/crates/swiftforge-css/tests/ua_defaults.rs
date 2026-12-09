//! An unstyled document still has vertical rhythm and type scale. These are the
//! user agent's own defaults: without them every paragraph sits flush against
//! its neighbour and every heading is body-sized, which is the first thing that
//! makes a page look wrong next to a real browser.

use swiftforge_css::{cascade, parse_stylesheet, ComputedStyle, Value};

/// The computed style of the first element with `tag`.
fn style_of(html: &str, tag: &str) -> ComputedStyle {
    let doc = swiftforge_html::parse(html);
    let sheet = parse_stylesheet("");
    let styles = cascade(&doc, &sheet);
    let id = doc
        .descendants(doc.root())
        .into_iter()
        .find(|&i| doc.node(i).tag() == Some(tag))
        .unwrap_or_else(|| panic!("no <{tag}> in the document"));
    styles
        .get(&id)
        .cloned()
        .expect("a computed style for the element")
}

fn font_size_px(style: &ComputedStyle) -> f32 {
    style
        .get("font-size")
        .map(|v| v.to_px(16.0, 0.0))
        .unwrap_or(f32::NAN)
}

/// The computed margin on one side, in px. `em` resolves against the element's
/// own font size, as the used value does; `auto` is reported as NaN.
fn margin_px(style: &ComputedStyle, side: &str) -> f32 {
    match style.get(&format!("margin-{side}")) {
        Some(Value::Ident(s)) | Some(Value::Raw(s)) if s.trim() == "auto" => f32::NAN,
        Some(v) => v.to_px(font_size_px(style), 0.0),
        None => f32::NAN,
    }
}

#[test]
fn the_body_keeps_an_eight_pixel_margin() {
    let style = style_of("<body><p>x</p></body>", "body");
    assert_eq!(margin_px(&style, "top"), 8.0, "top gutter");
    assert_eq!(margin_px(&style, "left"), 8.0, "left gutter");
}

#[test]
fn a_paragraph_gets_one_line_of_vertical_margin() {
    let style = style_of("<body><p>x</p></body>", "p");
    assert_eq!(margin_px(&style, "top"), 16.0, "one em above");
    assert_eq!(margin_px(&style, "bottom"), 16.0, "one em below");
    assert_eq!(margin_px(&style, "left"), 0.0, "no side margin");
}

#[test]
fn a_heading_is_larger_than_body_text() {
    // The size must reach the heading itself: inheritance used to fill
    // `font-size` first, so every heading rendered at body size.
    assert_eq!(font_size_px(&style_of("<body><h1>x</h1></body>", "h1")), 32.0);
    assert_eq!(font_size_px(&style_of("<body><h2>x</h2></body>", "h2")), 24.0);
    assert_eq!(font_size_px(&style_of("<body><p>x</p></body>", "p")), 16.0);
}

#[test]
fn a_heading_margin_scales_with_its_own_font_size() {
    // 0.67em of a 32px h1, 0.83em of a 24px h2.
    let h1 = margin_px(&style_of("<body><h1>x</h1></body>", "h1"), "top");
    assert!((h1 - 21.44).abs() < 0.01, "h1 got {h1}");
    let h2 = margin_px(&style_of("<body><h2>x</h2></body>", "h2"), "top");
    assert!((h2 - 19.92).abs() < 0.01, "h2 got {h2}");
}

#[test]
fn a_list_is_indented_by_its_marker_gutter() {
    let style = style_of("<body><ul><li>x</li></ul></body>", "ul");
    assert_eq!(margin_px(&style, "top"), 16.0, "one em above");
    let gutter = style
        .get("padding-left")
        .map(|v| v.to_px(16.0, 0.0))
        .unwrap_or(f32::NAN);
    assert_eq!(gutter, 40.0, "the marker gutter");
}

#[test]
fn an_author_margin_replaces_the_user_agent_one() {
    let style = style_of("<body><p style='margin:0'>x</p></body>", "p");
    assert_eq!(margin_px(&style, "top"), 0.0, "the author's zero wins");
    assert_eq!(margin_px(&style, "left"), 0.0, "and on every side");
}
