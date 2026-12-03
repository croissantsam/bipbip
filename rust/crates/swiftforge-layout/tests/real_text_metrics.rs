#![cfg(target_os = "macos")]
//! Layout uses the platform's text metrics: a line's width is what the shaper
//! says it is, which is what the shell draws, and the baseline sits at the
//! font's ascent.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, LayoutBox};
use swiftforge_text::{CoreTextShaper, Shaper, FontSpec};

fn layout(html: &str) -> LayoutBox {
    let doc = parse(html);
    let sheet = parse_stylesheet("");
    let styles = cascade(&doc, &sheet);
    layout_document(&doc, &styles, 800.0)
}

/// The box that carries laid-out lines (the text box of the paragraph).
fn find<'a>(b: &'a LayoutBox) -> Option<&'a LayoutBox> {
    if !b.lines.is_empty() {
        return Some(b);
    }
    b.children.iter().find_map(find)
}

fn text_box<'a>(b: &'a LayoutBox) -> &'a LayoutBox {
    find(b).expect("a box with laid out lines")
}

fn line_width(html: &str) -> f32 {
    let root = layout(html);
    let b = text_box(&root);
    b.lines.first().expect("a laid out line").width
}

#[test]
fn a_line_is_as_wide_as_the_shaper_measures_it() {
    let shaper = CoreTextShaper::default();
    for text in ["Hello, world", "AVATAR", "iiiiWWWW", "un café — naïve"] {
        let root = layout(&format!("<p>{text}</p>"));
        let b = text_box(&root);
        let line = b.lines.first().expect("a laid out line");
        let shaped = shaper.shape(text, b.font_size, &FontSpec::default());
        assert!(
            (line.width - shaped.width).abs() < 0.5,
            "{text:?}: layout says {} but the shaper says {}",
            line.width,
            shaped.width
        );
        let ascent = shaper.shape(text, b.font_size, &FontSpec::default()).ascent;
        assert!(
            (line.ascent - ascent).abs() < 0.01,
            "{text:?}: the line's ascent must be the font's ({}) but is {}",
            ascent,
            line.ascent
        );
    }
}

#[test]
fn wide_glyphs_wrap_where_the_drawn_width_wraps() {
    let shaper = CoreTextShaper::default();
    let text = "mmm mmm mmm mmm";
    let root = layout(&format!("<p style='width:120px'>{text}</p>"));
    let b = text_box(&root);
    assert!(b.lines.len() > 1, "the text must wrap: {:?}", b.lines);
    for line in &b.lines {
        assert!(
            line.width <= 120.0 + 0.5,
            "a line wider than its box would be drawn outside it: {}",
            line.width
        );
        let drawn = shaper.shape(&b.text[line.start..line.end], b.font_size, &FontSpec::default());
        assert!(
            (line.width - drawn.width).abs() < 0.5,
            "a wrapped line must be measured as drawn: {} vs {}",
            line.width,
            drawn.width
        );
    }
}

#[test]
fn eight_ws_are_wider_than_eight_is() {
    let narrow = line_width("<p>iiiiiiii</p>");
    let wide = line_width("<p>WWWWWWWW</p>");
    assert!(
        wide > narrow * 2.0,
        "layout still measures characters instead of glyphs: W={wide} i={narrow}"
    );
}
