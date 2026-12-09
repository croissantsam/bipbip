#![cfg(target_os = "macos")]
//! Adjoining vertical margins collapse into one gap: the larger margin wins, so
//! two stacked paragraphs are one line apart, not two.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, LayoutBox};

fn layout(html: &str) -> LayoutBox {
    let doc = parse(html);
    let sheet = parse_stylesheet("");
    let styles = cascade(&doc, &sheet);
    layout_document(&doc, &styles, 400.0)
}

/// The block box that directly holds the given text.
fn block_of<'a>(b: &'a LayoutBox, text: &str) -> Option<&'a LayoutBox> {
    if b.children.iter().any(|child| child.text.trim() == text) {
        return Some(b);
    }
    b.children.iter().find_map(|child| block_of(child, text))
}

/// The vertical gap between two boxes that follow each other in the flow.
fn gap(before: &LayoutBox, after: &LayoutBox) -> f32 {
    after.rect.y - (before.rect.y + before.rect.height)
}

#[test]
fn adjacent_margins_collapse_to_the_larger() {
    let root = layout(
        "<div style='padding: 1px'>\
           <div style='height: 10px; margin-bottom: 30px'>first</div>\
           <div style='height: 10px; margin-top: 10px'>second</div>\
         </div>",
    );
    let first = block_of(&root, "first").expect("the first block");
    let second = block_of(&root, "second").expect("the second block");
    assert_eq!(
        gap(first, second),
        30.0,
        "the 30px margin wins and the 10px one adds nothing"
    );
}

#[test]
fn a_negative_margin_reduces_the_collapsed_gap() {
    let root = layout(
        "<div style='padding: 1px'>\
           <div style='height: 10px; margin-bottom: 30px'>first</div>\
           <div style='height: 10px; margin-top: -10px'>second</div>\
         </div>",
    );
    let first = block_of(&root, "first").expect("the first block");
    let second = block_of(&root, "second").expect("the second block");
    assert_eq!(
        gap(first, second),
        20.0,
        "the most negative margin is added to the largest positive one"
    );
}

#[test]
fn two_paragraphs_keep_one_line_between_them() {
    // Both paragraphs get the user agent's 1em margin; the gap between them is
    // one of those margins, not two.
    let root = layout("<div style='padding: 1px'><p>one</p><p>two</p></div>");
    let first = block_of(&root, "one").expect("the first paragraph");
    let second = block_of(&root, "two").expect("the second paragraph");
    assert_eq!(gap(first, second), 16.0, "one paragraph margin, not two");
}

#[test]
fn margins_between_column_flex_items_do_not_collapse() {
    let root = layout(
        "<div style='display: flex; flex-direction: column; padding: 1px'>\
           <div style='height: 10px; margin-bottom: 30px'>first</div>\
           <div style='height: 10px; margin-top: 10px'>second</div>\
         </div>",
    );
    let first = block_of(&root, "first").expect("the first item");
    let second = block_of(&root, "second").expect("the second item");
    assert_eq!(
        gap(first, second),
        40.0,
        "flex items stack their margins, they never collapse"
    );
}
