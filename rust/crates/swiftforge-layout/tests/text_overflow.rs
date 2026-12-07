#![cfg(target_os = "macos")]
//! `text-overflow: ellipsis` geometry: the truncated line plus its `…` never
//! reach past the clip, and the kept range still indexes the source text.

use std::collections::HashMap;

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_dom::NodeId;
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, BoxKind, LayoutBox};

fn find_text<'a>(b: &'a LayoutBox) -> Option<&'a LayoutBox> {
    if b.kind == BoxKind::Text && !b.text.trim().is_empty() {
        return Some(b);
    }
    b.children.iter().find_map(find_text)
}

#[test]
fn an_ellipsized_run_stays_inside_its_clip() {
    let doc = parse(
        "<div style='width:80px;overflow:hidden;white-space:nowrap;text-overflow:ellipsis'>\
         A very long sentence that cannot fit</div>",
    );
    let sheet = parse_stylesheet("");
    let styles: HashMap<NodeId, swiftforge_css::ComputedStyle> = cascade(&doc, &sheet);
    let root = layout_document(&doc, &styles, 400.0);
    let text = find_text(&root).expect("the text box");
    let line = text.lines.first().expect("a line");
    assert!(line.ellipsis, "the line was truncated with an ellipsis");
    assert!(
        line.width <= text.rect.width + 0.01,
        "the line and its ellipsis fit the box: {} > {}",
        line.width,
        text.rect.width
    );
    assert!(
        line.ellipsis_x + line.ellipsis_width <= text.rect.width + 0.01,
        "the ellipsis ends inside the clip: {} + {} > {}",
        line.ellipsis_x,
        line.ellipsis_width,
        text.rect.width
    );
    assert!(
        line.end <= text.text.len() && text.text.is_char_boundary(line.end),
        "the kept range stays on a source-text boundary"
    );
    assert!(
        text.text.starts_with(&text.text[line.start..line.end]),
        "the kept range addresses the source text"
    );
}
