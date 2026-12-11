#![cfg(target_os = "macos")]
//! `float: left` / `float: right`: a floated box leaves the block flow, and what
//! follows narrows beside it — the blocks, and the lines of their text.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, BoxKind, LayoutBox};

fn layout(html: &str) -> LayoutBox {
    let doc = parse(html);
    let sheet = parse_stylesheet("");
    let styles = cascade(&doc, &sheet);
    layout_document(&doc, &styles, 300.0)
}

/// The block box that directly holds the given text.
fn block_of<'a>(b: &'a LayoutBox, text: &str) -> Option<&'a LayoutBox> {
    if b.children.iter().any(|child| child.text.trim() == text) {
        return Some(b);
    }
    b.children.iter().find_map(|child| block_of(child, text))
}

/// Every text box that holds the text `prefix`, in paint order.
fn text_boxes<'a>(b: &'a LayoutBox, prefix: &str, out: &mut Vec<&'a LayoutBox>) {
    if b.kind == BoxKind::Text && b.text.trim_start().starts_with(prefix) {
        out.push(b);
    }
    for child in &b.children {
        text_boxes(child, prefix, out);
    }
}

fn paragraphs<'a>(root: &'a LayoutBox, prefix: &str) -> Vec<&'a LayoutBox> {
    let mut out = Vec::new();
    text_boxes(root, prefix, &mut out);
    out
}

/// The widest line of a text box.
fn widest(b: &LayoutBox) -> f32 {
    b.lines.iter().map(|line| line.width).fold(0.0f32, f32::max)
}

#[test]
fn a_left_float_puts_the_block_after_it_on_its_right() {
    let root = layout(
        "<div style='width: 300px'>\
           <div style='float: left; width: 100px; height: 40px'>F</div>\
           <p style='margin: 0'>para</p>\
         </div>",
    );
    let float = block_of(&root, "F").expect("the floated box");
    let paragraph = block_of(&root, "para").expect("the paragraph");
    let right = float.border_rect().x + float.border_rect().width;

    assert_eq!(
        paragraph.rect.x, right,
        "the paragraph starts at the float's right edge"
    );
    assert_eq!(
        paragraph.rect.width,
        200.0,
        "it takes the 200 px left beside a 100 px float in a 300 px block"
    );
    assert_eq!(
        paragraph.rect.y, float.rect.y,
        "the two start at the same height: the float is out of the flow"
    );
}

#[test]
fn a_right_float_puts_the_block_after_it_on_its_left() {
    let root = layout(
        "<div style='width: 300px'>\
           <div style='float: right; width: 100px; height: 40px'>F</div>\
           <p style='margin: 0'>para</p>\
         </div>",
    );
    let float = block_of(&root, "F").expect("the floated box");
    let paragraph = block_of(&root, "para").expect("the paragraph");

    assert_eq!(
        paragraph.rect.x + paragraph.rect.width,
        float.border_rect().x,
        "the paragraph ends where the float begins"
    );
    assert_eq!(paragraph.rect.width, 200.0);
    assert_eq!(
        paragraph.rect.x,
        float.border_rect().x - 200.0,
        "so it keeps the block's left edge"
    );
}

#[test]
fn the_lines_beside_a_float_are_narrower_than_the_ones_under_it() {
    let text = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi \
omicron pi rho sigma tau upsilon phi chi psi omega";
    let root = layout(&format!(
        "<div style='width: 300px'>\
           <div style='float: left; width: 100px; height: 40px'>F</div>\
           <p style='margin: 0'>{text}</p>\
         </div>"
    ));
    let float = block_of(&root, "F").expect("the floated box");
    let boxes = paragraphs(&root, "alpha");
    assert!(!boxes.is_empty(), "the paragraph text is laid out");

    let beside = boxes[0];
    assert_eq!(
        beside.rect.x,
        float.border_rect().x + float.border_rect().width,
        "the first lines start beside the float"
    );
    assert_eq!(beside.rect.width, 200.0, "so they have 200 px of room");
    assert!(
        widest(beside) <= 200.0,
        "no line beside the float is wider than the room there: {}",
        widest(beside)
    );

    let under = boxes
        .get(1)
        .expect("a second text box holds the lines under the float");
    assert_eq!(
        under.rect.x,
        float.border_rect().x,
        "a line under the float returns to the block's own left edge"
    );
    assert_eq!(under.rect.width, 300.0, "and takes the whole block");
    assert!(
        widest(under) > widest(beside),
        "a line under the float is wider than one beside it: {} / {}",
        widest(under),
        widest(beside)
    );
    assert!(
        under.rect.y >= float.border_rect().y + float.border_rect().height - 0.5,
        "its first line starts below the float's bottom"
    );
}

#[test]
fn float_none_leaves_the_before_layout_alone() {
    let text = "alpha beta gamma delta epsilon zeta";
    let root = layout(&format!(
        "<div style='width: 300px'>\
           <div style='float: none; width: 100px; height: 40px'>F</div>\
           <p style='margin: 0'>{text}</p>\
         </div>"
    ));
    let block = block_of(&root, "F").expect("the block");
    let paragraph = paragraphs(&root, "alpha")
        .into_iter()
        .next()
        .expect("the paragraph");

    assert_eq!(
        block.rect.x, paragraph.rect.x,
        "an unfloated block starts at the same left edge as the paragraph"
    );
    assert_eq!(block.rect.width, 100.0, "and keeps the width it was given");
    assert_eq!(
        paragraph.rect.y,
        block.rect.y + block.rect.height,
        "the paragraph starts below it, never beside it"
    );
    assert_eq!(paragraph.rect.width, 300.0);
    assert_eq!(
        paragraphs(&root, "alpha").len(),
        1,
        "one text box: nothing was split around a float"
    );
}
