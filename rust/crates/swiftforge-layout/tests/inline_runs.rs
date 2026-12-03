#![cfg(target_os = "macos")]
//! Layout keeps the styled stretches of a paragraph: the box's runs cover its
//! text exactly, and every line splits into pieces whose widths add up to the
//! line's width.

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

#[test]
fn the_runs_cover_the_text_exactly() {
    let root = layout(
        "<p style='margin: 0'>a <span style='font-weight: 700'>b</span> <em>c</em> d</p>",
    );
    let b = text_box(&root);
    assert!(b.runs.len() >= 4, "one run per text node: {:?}", b.runs.len());
    let mut at = 0;
    for run in &b.runs {
        assert_eq!(run.start, at, "runs must be contiguous and in order");
        assert!(run.end > run.start, "a run must not be empty");
        at = run.end;
    }
    assert_eq!(at, b.text.len(), "the runs must cover the whole text");
    // The bold span's run really carries the bold face.
    let bold_start = b.text.find('b').unwrap();
    let bold = b
        .runs
        .iter()
        .find(|run| run.start <= bold_start && bold_start < run.end)
        .expect("the bold run");
    assert_eq!(bold.font.weight, 700);
}

#[test]
fn a_line_splits_into_pieces_that_add_up() {
    let root = layout(
        "<p style='margin: 0'>plain <span style='font-family: monospace'>M</span> tail</p>",
    );
    let b = text_box(&root);
    let line = &b.lines[0];
    assert!(line.pieces.len() >= 3, "expected a piece per stretch: {:?}", line.pieces.len());

    let mut x = 0.0;
    let mut at = line.start;
    for piece in &line.pieces {
        assert_eq!(piece.start, at, "pieces must be contiguous");
        assert!(
            (piece.x - x).abs() < 0.01,
            "a piece must start where the previous one ended: {} vs {x}",
            piece.x
        );
        x += piece.width;
        at = piece.end;
    }
    assert_eq!(at, line.end, "the pieces must cover the line");
    assert!(
        (x - line.width).abs() < 0.5,
        "the pieces' widths are the line's: {x} vs {}",
        line.width
    );
    // The monospace piece is set in its own family.
    let mono = line
        .pieces
        .iter()
        .find(|piece| &b.text[piece.start..piece.end] == "M")
        .expect("the monospace piece");
    assert_eq!(mono.font.family, "Menlo");
}

#[test]
fn a_single_style_paragraph_is_one_piece_per_line() {
    let root = layout("<p style='margin: 0'>just one style here</p>");
    let b = text_box(&root);
    for line in &b.lines {
        assert_eq!(
            line.pieces.len(),
            1,
            "one face means one piece, measured whole: {:?}",
            line.pieces
        );
        let piece = &line.pieces[0];
        assert!((piece.width - line.width).abs() < 0.01);
        assert_eq!((piece.start, piece.end), (line.start, line.end));
    }
}
