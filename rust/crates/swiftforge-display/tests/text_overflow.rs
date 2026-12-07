#![cfg(target_os = "macos")]
//! `text-overflow: ellipsis`: a clipped single line keeps the prefix that fits
//! and paints `…` where the source text stopped; `clip` cuts without one.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_display::{build_display_list, DisplayList, Paint};
use swiftforge_html::parse;
use swiftforge_layout::layout_document;

fn runs(style: &str) -> Vec<String> {
    let html = format!(
        "<div style='width:80px;overflow:hidden;white-space:nowrap;{style}'>\
         A very long sentence that cannot fit</div>"
    );
    let doc = parse(&html);
    let sheet = parse_stylesheet("");
    let styles = cascade(&doc, &sheet);
    let root = layout_document(&doc, &styles, 400.0);
    let list: DisplayList = build_display_list(&root);
    list.items
        .iter()
        .filter_map(|item| match &item.paint {
            Paint::TextRun { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn an_ellipsis_replaces_the_text_that_does_not_fit() {
    let texts = runs("text-overflow:ellipsis");
    assert!(
        texts.iter().any(|text| text == "…"),
        "the line ends with an ellipsis: {texts:?}"
    );
    assert!(
        texts.iter().any(|text| !text.is_empty() && text != "…" && "A very long sentence that cannot fit".starts_with(text)),
        "the kept prefix is source text: {texts:?}"
    );
    assert!(
        !texts.iter().any(|text| text.contains("cannot fit")),
        "the text that does not fit is not painted: {texts:?}"
    );
}

#[test]
fn text_overflow_clip_cuts_without_an_ellipsis() {
    let texts = runs("text-overflow:clip");
    assert!(
        !texts.iter().any(|text| text.contains('…')),
        "clip never paints an ellipsis: {texts:?}"
    );
    assert!(
        texts.iter().any(|text| !text.is_empty()),
        "the line is still painted: {texts:?}"
    );
}
