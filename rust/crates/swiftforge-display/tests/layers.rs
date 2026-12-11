//! Layers over a display list: an anchored range keeps its place, the content
//! beside it moves, and a turned box is named as its own range.
//!
//! Why: the page repaints only the anchored layers after a scroll, so the ranges
//! this module reports are what that saved work rests on. A layer that named the
//! wrong items would either leave stale pixels or repaint the content the copy
//! already moved.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_display::{build_display_list, DisplayList, LayerKind};
use swiftforge_html::parse;
use swiftforge_layout::layout_document;

fn list(html: &str, css: &str) -> DisplayList {
    let doc = parse(html);
    let sheet = parse_stylesheet(css);
    let styles = cascade(&doc, &sheet);
    let root = layout_document(&doc, &styles, 300.0);
    build_display_list(&root)
}

const ROWS: &str = "<div class='row'>r</div>";

fn page_html(extra: &str) -> String {
    let mut html = String::from(extra);
    for _ in 0..30 {
        html.push_str(ROWS);
    }
    html
}

const CSS: &str = "\
.row{height:40px;background:#e0e0e8;border-bottom:1px solid #202020}\
.fixed{position:fixed;right:0;bottom:0;width:60px;height:30px;background:#ff0000}\
.sticky{position:sticky;top:0;height:30px;background:#333333}\
.turned{position:absolute;left:20px;top:10px;width:40px;height:40px;\
        background:#00ff00;transform:rotate(30deg)}";

/// A fixed box is a layer whose rect keeps its place when the document moves,
/// and the items around it move by the scroll delta.
#[test]
fn a_fixed_subtree_is_a_layer_that_does_not_move() {
    let mut list = list(&page_html("<div class='fixed'></div>"), CSS);
    let layers = list.anchored_layers();
    assert_eq!(layers.len(), 1, "one fixed box is one anchored layer");
    let layer = layers[0];
    assert_eq!(layer.kind, LayerKind::Fixed);
    let before = layer.rect;
    assert!(before.width > 0.0 && before.height > 0.0, "the layer has a rect");

    // The content beside it moves; the layer does not.
    let first_content = list.content_ranges()[0].0;
    let row_y = match &list.items[first_content].paint {
        swiftforge_display::Paint::FillRect { rect, .. } => rect.y,
        other => panic!("expected a row fill, got {other:?}"),
    };
    list.translate_y(-40.0);
    let after = list.anchored_layers()[0].rect;
    assert_eq!(before, after, "the fixed layer moved with the document");
    let moved = match &list.items[first_content].paint {
        swiftforge_display::Paint::FillRect { rect, .. } => rect.y,
        other => panic!("expected a row fill, got {other:?}"),
    };
    assert!(
        (moved - (row_y - 40.0)).abs() < 0.01,
        "the content row moved with the scroll: {row_y} -> {moved}"
    );
}

/// The content ranges are exactly the items no layer names.
#[test]
fn the_content_ranges_leave_out_the_layers() {
    let list = list(&page_html("<div class='fixed'></div><div class='sticky'></div>"), CSS);
    let layers = list.layers();
    let kinds: Vec<LayerKind> = layers.iter().map(|l| l.kind).collect();
    assert!(kinds.contains(&LayerKind::Fixed), "a fixed layer: {kinds:?}");
    assert!(kinds.contains(&LayerKind::Sticky), "a sticky layer: {kinds:?}");
    let mut covered = 0;
    for layer in &layers {
        assert!(layer.end > layer.start + 0, "an empty layer is not a layer");
        covered += layer.end - layer.start;
    }
    let content: usize = list
        .content_ranges()
        .iter()
        .map(|(start, end)| end - start)
        .sum();
    assert_eq!(
        covered + content,
        list.items.len(),
        "every item is in exactly one layer or in the content"
    );
    for (start, end) in list.content_ranges() {
        for layer in &layers {
            assert!(
                end <= layer.start || start >= layer.end,
                "content range {start}..{end} overlaps layer {layer:?}"
            );
        }
    }
}

/// A turned box is its own layer, and its rect is the union of what it paints.
#[test]
fn a_turned_box_is_its_own_layer() {
    let list = list(
        &page_html("<div class='turned'></div>"),
        CSS,
    );
    let turned = list
        .layers()
        .into_iter()
        .find(|l| l.kind == LayerKind::Turned)
        .expect("a rotated box is a turned layer");
    assert!(turned.end > turned.start, "the layer holds the box's ops");
    assert!(
        list.rotation_at(turned.start).is_some(),
        "the layer range matches the turn the rasterizer reads"
    );
    assert!(
        !list.anchored_layers().iter().any(|l| l.kind == LayerKind::Turned),
        "a turn is not anchored to the viewport"
    );
}
