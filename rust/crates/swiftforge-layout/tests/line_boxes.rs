#![cfg(target_os = "macos")]
//! Line boxes: `line-height` sets the pitch, a line taller than that grows to
//! hold its content instead of colliding with the next one, and the baseline
//! sits half-leading plus ascent below the line's top.

use swiftforge_css::{cascade, parse_stylesheet};
use swiftforge_html::parse;
use swiftforge_layout::{layout_document, LayoutBox};

fn layout(html: &str) -> LayoutBox {
    let doc = parse(html);
    let sheet = parse_stylesheet("");
    let styles = cascade(&doc, &sheet);
    layout_document(&doc, &styles, 400.0)
}

fn text_box(b: &LayoutBox) -> &LayoutBox {
    if !b.lines.is_empty() {
        return b;
    }
    b.children
        .iter()
        .find_map(|child| {
            if child.lines.is_empty() && child.children.is_empty() {
                None
            } else {
                Some(text_box(child))
            }
        })
        .expect("a box with laid out lines")
}

const WRAPPING: &str = "ii ii ii ii";

#[test]
fn a_multiplier_sets_the_pitch() {
    let normal_root = layout(&format!(
        "<p style='margin: 0; width: 40px'>{WRAPPING}</p>"
    ));
    let normal = text_box(&normal_root);
    let doubled_root = layout(&format!(
        "<p style='margin: 0; width: 40px; line-height: 2'>{WRAPPING}</p>"
    ));
    let doubled = text_box(&doubled_root);

    assert!(normal.lines.len() >= 2, "the text must wrap");
    assert_eq!(normal.lines.len(), doubled.lines.len());

    let normal_pitch = normal.lines[1].y - normal.lines[0].y;
    let doubled_pitch = doubled.lines[1].y - doubled.lines[0].y;
    assert!(
        (normal_pitch - 19.2).abs() < 0.01,
        "normal is 1.2 em: {normal_pitch}"
    );
    assert!(
        (doubled_pitch - 32.0).abs() < 0.01,
        "line-height: 2 must double the pitch: {doubled_pitch}"
    );
    assert!(
        (doubled.rect.height - doubled.lines.len() as f32 * 32.0).abs() < 0.01,
        "the box is as tall as its lines: {} for {} lines",
        doubled.rect.height,
        doubled.lines.len()
    );
}

#[test]
fn a_multiplier_and_a_length_agree() {
    let multiplier_root = layout(&format!(
        "<p style='margin: 0; width: 40px; line-height: 1.5'>{WRAPPING}</p>"
    ));
    let multiplier = text_box(&multiplier_root);
    let length_root = layout(&format!(
        "<p style='margin: 0; width: 40px; line-height: 24px'>{WRAPPING}</p>"
    ));
    let length = text_box(&length_root);

    assert!(
        (multiplier.lines[1].y - 24.0).abs() < 0.01,
        "1.5 × 16px is 24px, got {}",
        multiplier.lines[1].y
    );
    assert!(
        (multiplier.rect.height - length.rect.height).abs() < 0.01,
        "1.5 and 24px must give the same box: {} vs {}",
        multiplier.rect.height,
        length.rect.height
    );
}

#[test]
fn line_height_inherits() {
    let root = layout(&format!(
        "<div style='line-height: 2'><p style='margin: 0; width: 40px'>{WRAPPING}</p></div>"
    ));
    let b = text_box(&root);
    assert!(
        (b.lines[1].y - 32.0).abs() < 0.01,
        "the paragraph must inherit line-height: 2, got {}",
        b.lines[1].y
    );
}

#[test]
fn a_taller_run_grows_its_line() {
    let root = layout(
        "<p style='margin: 0; width: 110px'>small <span style='font-size: 32px'>BIG</span> small \
         small small</p>",
    );
    let b = text_box(&root);
    let big_line = b
        .lines
        .iter()
        .position(|line| line.pieces.iter().any(|piece| piece.font_size > 20.0))
        .expect("a line holding the big run");
    let line = &b.lines[big_line];
    assert!(
        line.height > 30.0,
        "the line must grow to hold a 32px run: {}",
        line.height
    );
    if let Some(next) = b.lines.get(big_line + 1) {
        let gap = next.y - line.y;
        assert!(
            gap >= line.height - 0.01,
            "the next line must start below this one: gap {gap}, height {}",
            line.height
        );
    }
}

#[test]
fn a_plain_paragraph_keeps_its_height() {
    let root = layout(&format!(
        "<p style='margin: 0; width: 40px'>{WRAPPING}</p>"
    ));
    let b = text_box(&root);
    let lines = b.lines.len();
    assert!(
        (b.rect.height - lines as f32 * 19.2).abs() < 0.01,
        "default spacing is unchanged: {} for {lines} lines",
        b.rect.height
    );
    for line in &b.lines {
        assert!(
            line.baseline >= line.ascent && line.baseline <= line.height,
            "the baseline lies inside its line: {} in {} (ascent {})",
            line.baseline,
            line.height,
            line.ascent
        );
    }
}
