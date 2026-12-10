//! Layout tests: block stacking, width resolution, wrapping, margins.

use std::collections::HashMap;

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_dom::NodeId;
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, BoxKind, LayoutBox};

fn find<'a>(b: &'a LayoutBox, tag: &str, doc: &swiftforge_dom::Document) -> Option<&'a LayoutBox> {
    if doc.node(b.node).tag() == Some(tag) {
        return Some(b);
    }
    for c in &b.children {
        if let Some(f) = find(c, tag, doc) {
            return Some(f);
        }
    }
    None
}

fn layout(html: &str, css: &str, width: f32) -> (swiftforge_dom::Document, LayoutBox) {
    let doc = parse(html);
    let sheet = parse_stylesheet(&format!("body{{margin:0}}{css}"));
    let styles = cascade(&doc, &sheet);
    let root = layout_document(&doc, &styles, width);
    (doc, root)
}

#[test]
fn blocks_stack_vertically() {
    let (doc, root) = layout("<div><p>a</p><p>b</p></div>", "", 800.0);
    let p1 = find(&root, "p", &doc).unwrap();
    // Find both p's.
    let div = find(&root, "div", &doc).unwrap();
    assert_eq!(div.children.len(), 2);
    let first = &div.children[0];
    let second = &div.children[1];
    assert!(second.rect.y > first.rect.y, "second block below first");
    let _ = p1;
}

#[test]
fn width_fills_container() {
    let (doc, root) = layout("<div><p>x</p></div>", "", 640.0);
    let div = find(&root, "div", &doc).unwrap();
    assert!((div.rect.width - 640.0).abs() < 0.5);
}

#[test]
fn explicit_width_and_padding() {
    let (doc, root) = layout(
        "<div><p>x</p></div>",
        "div { width: 300px; padding: 10px; }",
        800.0,
    );
    let div = find(&root, "div", &doc).unwrap();
    assert!((div.rect.width - 300.0).abs() < 0.5);
    assert!((div.padding.left - 10.0).abs() < 0.5);
}

#[test]
fn text_wraps_within_width() {
    // Many words in a narrow box should produce multiple lines.
    let words = "alpha beta gamma delta epsilon zeta eta theta";
    let html = format!("<p>{words}</p>");
    let (doc, root) = layout(&html, "p { width: 100px; font-size: 16px; }", 400.0);
    let p = find(&root, "p", &doc).unwrap();
    // Inline text becomes a text box child of the paragraph.
    let text_box = p
        .children
        .iter()
        .find(|c| c.kind == BoxKind::Text)
        .expect("paragraph text box");
    assert!(
        text_box.lines.len() > 1,
        "expected wrapping, got {} lines",
        text_box.lines.len()
    );
}

#[test]
fn margin_offsets_position() {
    let (doc, root) = layout(
        "<div><p>a</p><p>b</p></div>",
        "p { margin: 20px; }",
        800.0,
    );
    let div = find(&root, "div", &doc).unwrap();
    let first = &div.children[0];
    // First child's content y includes its top margin.
    assert!((first.rect.y - 20.0).abs() < 0.5);
}

#[test]
fn text_box_kind() {
    let (doc, root) = layout("<p>hi</p>", "", 400.0);
    let p = find(&root, "p", &doc).unwrap();
    // The paragraph stays a block; its text lives in a text box child.
    assert_eq!(p.kind, BoxKind::Block);
    let text_box = p
        .children
        .iter()
        .find(|c| c.kind == BoxKind::Text)
        .expect("paragraph text box");
    assert_eq!(text_box.text, "hi");
}

#[test]
fn ids_are_stable() {
    let doc = parse("<div><span>x</span></div>");
    let sheet = parse_stylesheet("");
    let styles: HashMap<NodeId, swiftforge_css::ComputedStyle> = cascade(&doc, &sheet);
    let root = layout_document(&doc, &styles, 800.0);
    // Root node id must match the document root.
    assert_eq!(root.node, doc.root());
}
#[test]
fn display_none_zero_size() {
    let doc = parse("<div><p style='display:none'>x</p><p>y</p></div>");
    let sheet = parse_stylesheet("p { display: none; }");
    let styles = cascade(&doc, &sheet);
    let root = layout_document(&doc, &styles, 800.0);
    let div = find(&root, "div", &doc).unwrap();
    // First p is display:none -> zero height.
    assert_eq!(div.children[0].rect.height, 0.0);
}

#[test]
fn flex_grow_distributes_free_space() {
    // Two items with flex-grow:1 share the container width equally.
    let (doc, root) = layout(
        "<div class='c'><span class='a'>a</span><span class='b'>b</span></div>",
        ".c{display:flex;width:300px}.a{flex-grow:1}.b{flex-grow:1}",
        800.0,
    );
    let c = find(&root, "div", &doc).unwrap();
    assert_eq!(c.children.len(), 2);
    let a = &c.children[0];
    let b = &c.children[1];
    assert!((a.rect.width - 150.0).abs() < 1.0, "a width={}", a.rect.width);
    assert!((b.rect.width - 150.0).abs() < 1.0, "b width={}", b.rect.width);
    assert!(b.rect.x >= a.rect.x + a.rect.width - 1.0, "b should be after a");
}

#[test]
fn flex_grow_proportional() {
    // grow 1 and 3 -> 1/4 and 3/4 of free space.
    let (doc, root) = layout(
        "<div class='c'><span class='a'></span><span class='b'></span></div>",
        ".c{display:flex;width:400px}.a{flex-grow:1}.b{flex-grow:3}",
        800.0,
    );
    let c = find(&root, "div", &doc).unwrap();
    let a = &c.children[0];
    let b = &c.children[1];
    assert!((a.rect.width - 100.0).abs() < 1.0, "a width={}", a.rect.width);
    assert!((b.rect.width - 300.0).abs() < 1.0, "b width={}", b.rect.width);
}

#[test]
fn grid_template_columns_fr() {
    let (doc, root) = layout(
        "<div class='g'><span class='a'>a</span><span class='b'>b</span></div>",
        ".g{display:grid;grid-template-columns:1fr 2fr;width:300px}.a{}.b{}",
        800.0,
    );
    let g = find(&root, "div", &doc).unwrap();
    assert_eq!(g.children.len(), 2);
    // 1fr 2fr of 300px -> 100px and 200px
    assert!((g.children[0].rect.width - 100.0).abs() < 1.0, "a width={}", g.children[0].rect.width);
    assert!((g.children[1].rect.width - 200.0).abs() < 1.0, "b width={}", g.children[1].rect.width);
    assert!(g.children[1].rect.x >= g.children[0].rect.x + g.children[0].rect.width - 1.0, "b after a");
}

#[test]
fn absolute_positioning_offsets() {
    let (doc, root) = layout(
        "<div class='p'><span class='a'>a</span></div>",
        ".p{position:relative;width:200px;height:200px}.a{position:absolute;top:10px;left:20px}",
        800.0,
    );
    let a = find(&root, "span", &doc).unwrap();
    assert!((a.rect.x - 20.0).abs() < 1.0, "x={}", a.rect.x);
    assert!((a.rect.y - 10.0).abs() < 1.0, "y={}", a.rect.y);
}

#[test]
fn transform_translate_offsets() {
    let (doc, root) = layout(
        "<div class='p'><span class='a'>a</span></div>",
        ".p{width:200px;height:100px}.a{display:block;width:50px;height:20px;transform:translate(30px, 15px)}",
        800.0,
    );
    let a = find(&root, "span", &doc).unwrap();
    assert!((a.rect.x - 30.0).abs() < 1.0, "x={}", a.rect.x);
    assert!((a.rect.y - 15.0).abs() < 1.0, "y={}", a.rect.y);
}

#[test]
fn transform_scale_scales_box() {
    let (doc, root) = layout(
        "<div class='p'><span class='a'>a</span></div>",
        ".p{width:200px;height:100px}.a{display:block;width:50px;height:20px;transform:scale(2)}",
        800.0,
    );
    let a = find(&root, "span", &doc).unwrap();
    assert!((a.rect.width - 100.0).abs() < 1.0, "w={}", a.rect.width);
    assert!((a.rect.height - 40.0).abs() < 1.0, "h={}", a.rect.height);
}

#[test]
fn before_after_content_generated() {
    let (doc, root) = layout(
        "<div class='x'>body</div>",
        ".x::before{content:\"pre-\"}.x::after{content:\"-post\"}",
        800.0,
    );
    let x = find(&root, "div", &doc).unwrap();
    // before + body text + after
    let texts: Vec<String> = x.children.iter().map(|c| c.text.clone()).collect();
    assert!(texts.iter().any(|t| t.contains("pre-")), "before content missing: {texts:?}");
    assert!(texts.iter().any(|t| t.contains("body")), "body missing: {texts:?}");
    assert!(texts.iter().any(|t| t.contains("-post")), "after content missing: {texts:?}");
}

#[test]
fn border_shorthand_resolves_width_and_color() {
    let (doc, root) = layout(
        "<div class='c'>x</div>",
        ".c{width:100px;height:40px;border:2px solid #ff0000}",
        400.0,
    );
    let c = find(&root, "div", &doc).unwrap();
    assert_eq!(c.border.top, 2.0);
    assert_eq!(c.border.right, 2.0);
    assert_eq!(c.border.bottom, 2.0);
    assert_eq!(c.border.left, 2.0);
    assert_eq!(
        c.border_colors,
        [Some((255, 0, 0, 1.0)); 4],
        "one color per side, all four the same here"
    );
    // The border is part of the box's outer size.
    assert!((c.border_rect().width - 104.0).abs() < 0.5, "w={}", c.border_rect().width);
}

#[test]
fn border_side_without_style_is_not_drawn() {
    // CSS: a border only exists when a style other than `none` is set.
    let (doc, root) = layout("<div class='c'>x</div>", ".c{border-bottom-width:3px}", 400.0);
    let c = find(&root, "div", &doc).unwrap();
    assert_eq!(c.border.bottom, 0.0);
    assert!(
        c.border_colors.iter().all(|color| color.is_none()),
        "no side paints, so no side has a color"
    );
}

#[test]
fn border_side_utility_and_color() {
    let (doc, root) = layout(
        "<div class='c'>x</div>",
        ".c{border-style:solid;border-bottom-width:1px;border-color:#00ff00}",
        400.0,
    );
    let c = find(&root, "div", &doc).unwrap();
    assert_eq!(c.border.bottom, 1.0);
    assert_eq!(c.border.top, 0.0);
    assert_eq!(
        c.border_colors[2],
        Some((0, 255, 0, 1.0)),
        "the bottom side is index 2"
    );
}

#[test]
fn translucent_border_keeps_alpha() {
    let (doc, root) = layout(
        "<div class='c'>x</div>",
        ".c{border-style:solid;border-width:1px;border-color:oklch(100% 0 0/.12)}",
        400.0,
    );
    let c = find(&root, "div", &doc).unwrap();
    assert_eq!(c.border.top, 1.0);
    let (r, g, b, a) = c.border_colors[0].unwrap();
    assert_eq!((r, g, b), (255, 255, 255));
    assert!((a - 0.12).abs() < 0.01, "alpha={a}");
}

#[test]
fn flex_basis_zero_item_grows_into_free_space() {
    let (doc, root) = layout(
        "<div class='row'><div class='a'>a</div><div class='fill'></div><div class='b'>b</div></div>",
        ".row{display:flex;width:300px;gap:10px}.a{width:50px}.b{width:40px}.fill{flex:1}",
        300.0,
    );
    let row = find(&root, "div", &doc).unwrap();
    let widths: Vec<f32> = row.children.iter().map(|c| c.rect.width).collect();
    // 300 - 50 - 40 - 2 gaps of 10 = 190 for the `flex: 1` item.
    assert!((widths[1] - 190.0).abs() < 0.5, "widths={widths:?}");
    // The fixed items keep their size: the flexed item must not push them.
    assert!((widths[0] - 50.0).abs() < 0.5, "widths={widths:?}");
    assert!((widths[2] - 40.0).abs() < 0.5, "widths={widths:?}");
}

#[test]
fn intrinsic_flex_width_includes_gaps() {
    // A shrink-to-fit row must be wide enough for its items plus the gaps,
    // otherwise its own line overflows and wraps.
    let (doc, root) = layout(
        "<div class='wrap'><div class='row'><div class='a'>aa</div><div class='b'>bb</div></div></div>",
        ".wrap{display:flex;width:800px}.row{display:flex;gap:20px}.a,.b{width:50px}",
        800.0,
    );
    let wrap = find(&root, "div", &doc).unwrap();
    let row = &wrap.children[0];
    assert!((row.rect.width - 120.0).abs() < 0.5, "row width={}", row.rect.width);
    assert_eq!(row.children.len(), 2);
    assert!(
        (row.children[0].rect.y - row.children[1].rect.y).abs() < 0.5,
        "items must stay on one line"
    );
}

#[test]
fn link_color_is_inherited_not_black() {
    // A flex parent blockifies the link so it gets its own box.
    let (doc, root) = layout(
        "<div class='muted row'><a href='/x'>link</a></div>",
        "a{color:inherit}.muted{color:#5f4739}.row{display:flex}",
        400.0,
    );
    let link = find(&root, "a", &doc).unwrap();
    assert_eq!(link.color, (95, 71, 57));
}

#[test]
fn gradient_background_builds_paint_layers() {
    let (doc, root) = layout(
        "<div class='glassish'>x</div>",
        ".glassish{background:linear-gradient(135deg,oklab(100% 0 5.96046e-8/.55),oklab(100% 0 5.96046e-8/.15))}",
        400.0,
    );
    let b = find(&root, "div", &doc).unwrap();
    // The gradient is painted as a layer, not approximated by a flat fill.
    assert!(b.background.is_none(), "gradients must not become a flat background");
    assert_eq!(b.background_gradients.len(), 1);
    let g = &b.background_gradients[0];
    match g.kind {
        swiftforge_css::GradientKind::Linear { angle } => assert!((angle - 135.0).abs() < 0.01),
        other => panic!("expected a linear gradient, got {other:?}"),
    }
    assert!((g.stops[0].color[3] - 0.55).abs() < 0.01, "alpha={}", g.stops[0].color[3]);
    assert!((g.stops[1].color[3] - 0.15).abs() < 0.01, "alpha={}", g.stops[1].color[3]);
}

#[test]
fn multi_layer_radial_gradient_keeps_every_layer() {
    let css = ".body{background-image:radial-gradient(at 12% 8%,#f0a 0,#0000 55%),\
         radial-gradient(at 88% 15%,#0af 0,#0000 55%),\
         radial-gradient(at 75% 85%,#fa0 0,#0000 55%)}";
    let (doc, root) = layout("<div class='body'>x</div>", css, 400.0);
    let b = find(&root, "div", &doc).unwrap();
    assert_eq!(b.background_gradients.len(), 3, "all layers paint, topmost first");
    match b.background_gradients[0].kind {
        swiftforge_css::GradientKind::Radial { cx, cy, .. } => {
            assert!((cx - 0.12).abs() < 0.01 && (cy - 0.08).abs() < 0.01)
        }
        other => panic!("expected radial, got {other:?}"),
    }
}

/// Speedometer 3.1 centres its test frame with
/// `left:50%; top:50%; transform:translate(-50%,-50%)`. A `%` in `translate`
/// is a share of the box's own border box, so the frame lands centred and not
/// in the bottom-right quadrant.
#[test]
fn a_percentage_translate_moves_a_box_by_its_own_size() {
    let (doc, root) = layout(
        "<div class='p'><span class='a'>a</span></div>",
        ".p{position:relative;width:400px;height:300px}\
         .a{display:block;position:absolute;left:50%;top:50%;width:200px;height:100px;\
             transform:translate(-50%, -50%)}",
        800.0,
    );
    let a = find(&root, "span", &doc).unwrap();
    assert!((a.rect.x - 100.0).abs() < 1.0, "x={}", a.rect.x);
    assert!((a.rect.y - 100.0).abs() < 1.0, "y={}", a.rect.y);
}

/// An out-of-flow box carries its own translate: a 200x100 box pinned to
/// `left:50%; top:300px` of an 800px-wide document and shifted by half its own
/// size sits at (300, 250), not against the right edge.
#[test]
fn an_absolute_box_carries_its_own_translate() {
    let (doc, root) = layout(
        "<span class='a'>a</span>",
        ".a{display:block;position:absolute;left:50%;top:300px;width:200px;height:100px;\
            transform:translate(-50%, -50%)}",
        800.0,
    );
    let a = find(&root, "span", &doc).unwrap();
    assert!((a.rect.x - 300.0).abs() < 1.0, "x={}", a.rect.x);
    assert!((a.rect.y - 250.0).abs() < 1.0, "y={}", a.rect.y);
}
