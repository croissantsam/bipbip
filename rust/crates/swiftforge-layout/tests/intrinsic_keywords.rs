//! `width: min-content / max-content / fit-content` coverage.
//!
//! None of the three is a length: the box is measured against its content first
//! and then laid out at the width that measurement chose, all within the
//! containing block's line.

use std::collections::HashMap;

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_dom::{Document, NodeId};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, LayoutBox};

fn by_class<'a>(b: &'a LayoutBox, class: &str, doc: &Document) -> Option<&'a LayoutBox> {
    if doc.node(b.node).attributes().get("class") == Some(class) {
        return Some(b);
    }
    for c in &b.children {
        if let Some(f) = by_class(c, class, doc) {
            return Some(f);
        }
    }
    None
}

fn layout(html: &str, css: &str) -> (Document, LayoutBox) {
    let doc = parse(html);
    let sheet = parse_stylesheet(css);
    let styles: HashMap<NodeId, swiftforge_css::ComputedStyle> = cascade(&doc, &sheet);
    let root = layout_document(&doc, &styles, 800.0);
    (doc, root)
}

// Long enough to wrap several times in a 400px line at 16px.
const LONG: &str = "one two three four five six seven eight nine ten eleven twelve";

#[test]
fn max_content_is_the_longest_line_unwrapped() {
    let (doc, root) = layout(
        &format!("<div class='p'><section class='b'>{LONG}</section></div>"),
        ".p{width:400px}.b{width:max-content}",
    );
    let b = by_class(&root, "b", &doc).expect("max-content box");
    // max-content is the whole run: it may be wider than the line, which a
    // block does not shrink to (that is `fit-content`'s job).
    assert!(
        b.rect.width > 400.0,
        "the box takes its text's width, over the 400px line: {}",
        b.rect.width
    );
    let text = b.children.first().expect("text box");
    assert_eq!(text.lines.len(), 1, "max-content does not wrap");
    assert!(
        (text.rect.width - b.rect.width).abs() < 1.0,
        "the whole line fits the box: line {} vs box {}",
        text.rect.width,
        b.rect.width
    );
}

#[test]
fn fit_content_is_max_content_clamped_to_the_containing_block() {
    // The same pair in a 700px line and in a 120px one: `fit-content` is the
    // text's own width while it fits, and the line's width once it does not.
    // A box that ignored the keyword would fill both lines, so the wide pair is
    // what tells the two apart.
    let (doc, root) = layout(
        &format!(
            "<div class='wide-p'>\
             <section class='fit'>{LONG}</section>\
             <section class='max'>{LONG}</section>\
             </div>\
             <div class='narrow-p'>\
             <section class='fit'>{LONG}</section>\
             <section class='max'>{LONG}</section>\
             </div>"
        ),
        ".wide-p{width:700px}.narrow-p{width:120px}\
         .fit{width:fit-content}.max{width:max-content}",
    );
    let wide = by_class(&root, "wide-p", &doc).expect("wide parent");
    let narrow = by_class(&root, "narrow-p", &doc).expect("narrow parent");
    let (fit_wide, max_wide) = (&wide.children[0], &wide.children[1]);
    let (fit_narrow, max_narrow) = (&narrow.children[0], &narrow.children[1]);
    assert!(
        (fit_wide.rect.width - max_wide.rect.width).abs() < 1.0,
        "while the text fits the line, fit-content is max-content: {} vs {}",
        fit_wide.rect.width,
        max_wide.rect.width
    );
    assert!(
        fit_wide.rect.width < 700.0,
        "and neither fills the line: {}",
        fit_wide.rect.width
    );
    assert!(
        (fit_narrow.rect.width - 120.0).abs() < 1.0,
        "once max-content is wider than the line, fit-content is clamped to it: {}",
        fit_narrow.rect.width
    );
    assert!(
        max_narrow.rect.width > 120.0,
        "while max-content itself overflows it: {}",
        max_narrow.rect.width
    );
    let text = fit_narrow.children.first().expect("text box");
    assert!(
        text.lines.len() > 1,
        "and the text wraps at the clamped width: {} lines",
        text.lines.len()
    );
}

#[test]
fn min_content_is_the_widest_word() {
    // The same words, twice: the wide box is `max-content` (the whole line) and
    // the narrow one `min-content` (its widest single word, "bbbbbbb").
    let (doc, root) = layout(
        "<div class='p'>\
         <section class='wide'>aaa bbbbbbb c</section>\
         <section class='narrow'>aaa bbbbbbb c</section>\
         </div>",
        ".p{width:400px}.wide{width:max-content}.narrow{width:min-content}",
    );
    let wide = by_class(&root, "wide", &doc).expect("max-content box");
    let narrow = by_class(&root, "narrow", &doc).expect("min-content box");
    assert!(
        narrow.rect.width > 0.0 && narrow.rect.width < wide.rect.width - 1.0,
        "min-content is narrower than max-content: {} vs {}",
        narrow.rect.width,
        wide.rect.width
    );
    let text = narrow.children.first().expect("text box");
    assert_eq!(
        text.lines.len(),
        3,
        "the text breaks at every word, one line each"
    );
    assert!(
        (narrow.rect.width - text.lines.iter().map(|l| l.width).fold(0.0f32, f32::max)).abs() < 1.0,
        "the box is as wide as its widest word: {}",
        narrow.rect.width
    );
}
