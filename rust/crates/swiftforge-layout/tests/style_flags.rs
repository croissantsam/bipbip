//! The style flags a layout box carries for the paint stage: `display: inline`
//! folding, `text-align`, `text-decoration`, `visibility` and
//! `clip-path: inset(50%)`.
//!
//! These rows in `docs/standards/css.md` had code but no test. Text metrics come
//! from the platform shaper, so the file runs on macOS only.
#![cfg(target_os = "macos")]

use std::collections::HashMap;

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_dom::{Document, NodeId};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, LayoutBox};

fn layout(html: &str, css: &str) -> (Document, LayoutBox) {
    let doc = parse(html);
    let sheet = parse_stylesheet(css);
    let styles: HashMap<NodeId, swiftforge_css::ComputedStyle> = cascade(&doc, &sheet);
    let root = layout_document(&doc, &styles, 800.0);
    (doc, root)
}

fn find<'a>(b: &'a LayoutBox, tag: &str, doc: &Document) -> Option<&'a LayoutBox> {
    if doc.node(b.node).tag() == Some(tag) {
        return Some(b);
    }
    b.children.iter().find_map(|c| find(c, tag, doc))
}

fn all_text(b: &LayoutBox) -> String {
    let mut text = b.text.clone();
    for child in &b.children {
        text.push_str(&all_text(child));
    }
    text
}

#[test]
fn an_authored_inline_display_keeps_the_span_in_the_text_flow() {
    let (doc, root) = layout(
        "<p class='t'>a<span class='i'>b</span>c</p>",
        ".t{margin:0}.i{display:inline;color:red}",
    );
    let p = find(&root, "p", &doc).expect("the paragraph");
    assert_eq!(all_text(p), "abc", "the span joins the paragraph's text");
    assert!(
        find(&root, "span", &doc).is_none(),
        "an inline span gets no box of its own"
    );
}

#[test]
fn text_align_right_and_end_are_recorded_on_the_box() {
    for value in ["right", "end"] {
        let (doc, root) = layout(
            "<p class='t'>x</p>",
            &format!(".t{{margin:0;text-align:{value}}}"),
        );
        let p = find(&root, "p", &doc).expect("the paragraph");
        assert_eq!(p.text_align, 2, "text-align: {value} must right-align");
    }
}

#[test]
fn text_align_left_is_the_default() {
    let (doc, root) = layout("<p class='t'>x</p>", ".t{margin:0}");
    let p = find(&root, "p", &doc).expect("the paragraph");
    assert_eq!(p.text_align, 0);
}

#[test]
fn text_decoration_underline_is_recorded_on_the_box() {
    let (doc, root) = layout(
        "<p class='t'>x</p>",
        ".t{margin:0;text-decoration:underline}",
    );
    let p = find(&root, "p", &doc).expect("the paragraph");
    assert!(p.text_decoration, "underline must reach the paint stage");
}

#[test]
fn text_decoration_none_does_not_underline() {
    let (doc, root) = layout("<p class='t'>x</p>", ".t{margin:0;text-decoration:none}");
    let p = find(&root, "p", &doc).expect("the paragraph");
    assert!(!p.text_decoration);
}

#[test]
fn an_authored_transparent_background_beats_the_form_default() {
    // A button that asks to be see-through must show the page behind it, not the
    // browser's grey control fill.
    let (doc, root) = layout(
        "<button class='b'>Start</button>",
        ".b{background-color:transparent}",
    );
    let button = find(&root, "button", &doc).expect("the button");
    assert!(button.background.is_none(), "the button paints no fill");
}

#[test]
fn a_button_without_author_css_still_gets_visible_chrome() {
    let (doc, root) = layout("<button class='b'>Start</button>", "");
    let button = find(&root, "button", &doc).expect("the button");
    assert!(button.background.is_some(), "an unstyled button keeps its fill");
}

#[test]
fn a_centred_button_puts_its_label_in_the_middle() {
    // The Speedometer start page centres a 200px button inside a flex row. The
    // flex item is a shrink-to-fit box, so its `min-width` arrives after the
    // label was laid out: a label box that kept its text width (102px) would sit
    // at the left edge instead of the middle.
    let (doc, root) = layout(
        "<div class='buttons'><div class='button-row'><button class='b'>Start Test</button></div></div>",
        "button{margin:0;padding:0;border:none;background-color:transparent;text-align:center}\n\
         .buttons{display:flex;flex-direction:column}\n\
         .button-row{display:flex;flex-wrap:wrap;justify-content:space-around}\n\
         .buttons button{min-width:200px;padding:5px 0;font-size:25px;\n\
                         border:3px solid #ebebeb;background-color:transparent}",
    );
    let button = find(&root, "button", &doc).expect("the button");
    let label = button
        .children
        .iter()
        .find(|c| !c.lines.is_empty())
        .expect("the label box");
    assert_eq!(label.text_align, 1, "the label carries the centring");
    // `rect` is the content box, and `min-width: 200px` is content-box sized.
    assert!(
        (label.rect.width - button.rect.width).abs() < 0.5,
        "the label box fills the 200px content box, got {}",
        label.rect.width
    );
    assert!(
        label.lines[0].width < label.rect.width,
        "the line is narrower than its box, so it can centre"
    );
}

#[test]
fn visibility_hidden_hides_the_box_and_its_text() {
    let (doc, root) = layout(
        "<div class='h'><p>x</p></div>",
        ".h{visibility:hidden}",
    );
    let div = find(&root, "div", &doc).expect("the container");
    let p = find(&root, "p", &doc).expect("the paragraph");
    assert!(div.hidden, "the hidden box must not paint");
    assert!(p.hidden, "its content must not paint either");
}

#[test]
fn visibility_visible_is_the_default() {
    let (doc, root) = layout("<div class='h'><p>x</p></div>", ".h{margin:0}");
    let div = find(&root, "div", &doc).expect("the container");
    assert!(!div.hidden);
}

#[test]
fn clip_path_inset_fifty_percent_hides_the_box() {
    // Tailwind's `.sr-only`: a box clipped to zero area paints nothing.
    let (doc, root) = layout(
        "<p class='s'>x</p>",
        ".s{margin:0;clip-path:inset(50%)}",
    );
    let p = find(&root, "p", &doc).expect("the paragraph");
    assert!(p.hidden);
}
