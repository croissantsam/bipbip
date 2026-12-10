//! A long paragraph splits into balanced columns.
//!
//! Why: `column-count` reached no stage, so a page asking for newspaper columns
//! got one column the full width of the box.
//!
//! How this page proves it: the page's own rasterizer paints boxes, not glyphs
//! (`paint_without_text`; the shell shapes text with CoreText), so text cannot be
//! read from `page.canvas()`. The columns are therefore read from the runs the
//! shell paints — the page's own paint list — and the *flow* is read from pixels:
//! the coloured block after the paragraph is a box, and it must start where the
//! columns end. Together that is the painted frame: where the words go, and
//! where the page below them starts.

use swiftforge_page::{InteractivePage, Viewport};
use swiftforge_render::Canvas;

/// Enough words to wrap a 200 px box into about ten lines at 10 px type.
const WORDS: &str = "the quick brown fox jumps over the lazy dog and then it runs away into the \
                     wide green field while the sun sets slowly behind the hills and the wind \
                     turns cold ";

const GREEN: [u8; 4] = [0, 255, 0, 255];

fn page_with(column_style: &str) -> InteractivePage {
    let html = format!(
        "<div style='{column_style} width:200px; font-size:10px; line-height:12px'>{WORDS}{WORDS}{WORDS}</div>\
         <div style='height:20px; background:#00ff00'></div>"
    );
    let mut page = InteractivePage::new(
        &html,
        Viewport {
            width: 220.0,
            height: 400.0,
        },
    );
    page.add_author_css("body{margin:0}");
    page.render();
    page
}

fn pixel(canvas: &Canvas, x: usize, y: usize) -> [u8; 4] {
    let i = (y * canvas.width + x) * 4;
    [
        canvas.pixels[i],
        canvas.pixels[i + 1],
        canvas.pixels[i + 2],
        canvas.pixels[i + 3],
    ]
}

/// The first column's runs and the second's, as `(x, baseline_y)`, split where
/// the two columns meet at half the box's width.
fn columns_of(page: &InteractivePage) -> (Vec<(f32, f32)>, Vec<(f32, f32)>) {
    let mut left = Vec::new();
    let mut right = Vec::new();
    for run in page.text_runs() {
        if run.text.trim().is_empty() {
            continue;
        }
        if run.x < 100.0 {
            left.push((run.x, run.baseline_y));
        } else {
            right.push((run.x, run.baseline_y));
        }
    }
    (left, right)
}

fn span(lines: &[(f32, f32)]) -> f32 {
    let top = lines.iter().map(|(_, y)| *y).fold(f32::INFINITY, f32::min);
    let bottom = lines.iter().map(|(_, y)| *y).fold(f32::NEG_INFINITY, f32::max);
    bottom - top
}

fn green_top(page: &InteractivePage) -> usize {
    let canvas = page.canvas().expect("canvas");
    for y in 0..canvas.height {
        if pixel(canvas, 210.min(canvas.width - 1), y) == GREEN {
            return y;
        }
    }
    panic!("the green block after the paragraph never paints");
}

#[test]
fn a_long_paragraph_splits_into_two_balanced_columns() {
    let single = page_with("");
    let single_span = span(&columns_of(&single).0);
    assert!(
        single_span > 60.0,
        "the fixture must wrap into several lines before columns mean anything: {single_span} px"
    );

    let page = page_with("column-count:2;");
    let (left, right) = columns_of(&page);
    assert!(!left.is_empty(), "the paragraph paints");
    assert!(
        !right.is_empty(),
        "the right-hand column is empty: the paragraph stayed in one column"
    );
    let left_top = left.iter().map(|(_, y)| *y).fold(f32::INFINITY, f32::min);
    let right_top = right.iter().map(|(_, y)| *y).fold(f32::INFINITY, f32::min);
    assert!(
        (left_top - right_top).abs() < 1.0,
        "both columns start on the box's first line: {left_top} against {right_top}"
    );

    // Balanced: the two columns end within one line of each other.
    let left_bottom = left.iter().map(|(_, y)| *y).fold(f32::NEG_INFINITY, f32::max);
    let right_bottom = right.iter().map(|(_, y)| *y).fold(f32::NEG_INFINITY, f32::max);
    assert!(
        (left_bottom - right_bottom).abs() <= 12.0,
        "the columns are not balanced: left ends at {left_bottom}, right at {right_bottom}"
    );

    // Half the height of the same paragraph in one column.
    let two_span = left_bottom.max(right_bottom) - left_top.min(right_top);
    let ratio = two_span / single_span;
    assert!(
        (0.4..=0.65).contains(&ratio),
        "two columns should be about half the height: {two_span} px against {single_span} px"
    );

    // And the block after the paragraph paints where the columns end, not where
    // a single tall column would have ended.
    let green = green_top(&page) as f32;
    assert!(
        (green - left_bottom).abs() <= 24.0,
        "the block after the columns starts at {green}, the columns end at {left_bottom}"
    );
    assert!(
        green < green_top(&single) as f32 - 40.0,
        "the columns moved the rest of the page up, unlike the one-column page"
    );
}

#[test]
fn one_column_keeps_the_paragraph_its_full_height() {
    let page = page_with("column-count:1;");
    let (left, right) = columns_of(&page);
    assert!(!left.is_empty());
    assert!(
        right.is_empty(),
        "`column-count: 1` must keep every line in the first column"
    );
    let single = page_with("");
    assert!(
        (span(&left) - span(&columns_of(&single).0)).abs() < 1.0,
        "one column is exactly the single-column layout"
    );
}

#[test]
fn column_width_chooses_the_count_the_box_has_room_for() {
    // 200 px of box, 90 px columns, one 16 px gap: two fit, three do not.
    let page = page_with("column-width:90px; column-gap:16px;");
    let (left, right) = columns_of(&page);
    assert!(!left.is_empty() && !right.is_empty(), "two columns fit");
    let gap_between = right
        .iter()
        .map(|(x, _)| *x)
        .fold(f32::INFINITY, f32::min)
        - left
            .iter()
            .map(|(x, _)| *x)
            .fold(f32::NEG_INFINITY, f32::max);
    assert!(
        gap_between >= 16.0,
        "the 16 px column-gap separates the columns: {gap_between} px between their text"
    );
}
