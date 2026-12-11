//! The pseudo-elements a box paints: `::marker` on a list item, `::first-line`
//! and `::first-letter` on a block of text.
//!
//! Why: the cascade stored these styles under `__marker:`/`__first-line:`/… and
//! nothing painted them, so a styled list looked unstyled and a drop cap or a
//! coloured first line did nothing. These read the text runs the engine hands
//! the host: a run carries its own colour, so the assertion lands on the pixel
//! the host will draw.

use swiftforge_page::{InteractivePage, Viewport};

const RED: (u8, u8, u8) = (255, 0, 0);
const BLACK: (u8, u8, u8) = (0, 0, 0);

fn page(html: &str) -> InteractivePage {
    let mut page = InteractivePage::new(
        html,
        Viewport {
            width: 400.0,
            height: 300.0,
        },
    );
    page.add_author_css("body{margin:0}");
    page.render();
    page
}

#[test]
fn a_list_item_paints_its_marker_before_its_text() {
    let page = page("<ul style='margin:0;padding-left:40px'><li>one</li></ul>");
    let runs = page.text_runs();
    let bullet = runs
        .iter()
        .find(|r| r.text == "•")
        .expect("a list item paints a bullet");
    let text = runs
        .iter()
        .find(|r| r.text.trim_start().starts_with("one"))
        .expect("the item's own text");
    assert!(
        bullet.x < text.x,
        "the marker sits in the gutter left of the text: {} vs {}",
        bullet.x,
        text.x
    );
    assert_eq!(
        bullet.color, BLACK,
        "untouched, it takes the item's own colour"
    );
}

#[test]
fn a_marker_rule_colours_the_bullet_and_not_the_text() {
    let page = page(
        "<style>li::marker { color: red }</style>\
<ul style='margin:0;padding-left:40px'><li>one</li></ul>",
    );
    let runs = page.text_runs();
    let bullet = runs.iter().find(|r| r.text == "•").expect("a bullet");
    let text = runs
        .iter()
        .find(|r| r.text.trim_start().starts_with("one"))
        .expect("the item's own text");
    assert_eq!(bullet.color, RED, "the marker rule reaches the bullet");
    assert_eq!(text.color, BLACK, "and leaves the item's text alone");
}

#[test]
fn an_ordered_list_numbers_its_items() {
    let page = page("<ol style='margin:0;padding-left:40px'><li>one</li><li>two</li></ol>");
    let runs = page.text_runs();
    let numbers: Vec<&str> = runs
        .iter()
        .map(|r| r.text.as_str())
        .filter(|t| t.ends_with('.') && t.len() > 1)
        .collect();
    assert_eq!(numbers, vec!["1.", "2."], "each item gets its own number");
}

#[test]
fn a_first_line_rule_colours_only_the_first_line() {
    // 100 px of room at 20 px per line forces a wrap, so the block has two lines.
    let page = page(
        "<style>p::first-line { color: red }</style>\
<p style='margin:0;width:100px;font-size:20px'>one two three four five six</p>",
    );
    let runs = page.text_runs();
    let first_baseline = runs
        .iter()
        .map(|r| r.baseline_y)
        .fold(f32::INFINITY, f32::min);
    let (first, rest): (Vec<_>, Vec<_>) = runs
        .iter()
        .partition(|r| (r.baseline_y - first_baseline).abs() < 0.5);
    assert!(
        !first.is_empty() && !rest.is_empty(),
        "the paragraph must wrap into two lines: {} / {}",
        first.len(),
        rest.len()
    );
    assert!(
        first.iter().all(|r| r.color == RED),
        "the first line takes the pseudo-element's colour"
    );
    assert!(
        rest.iter().all(|r| r.color == BLACK),
        "the other lines keep the paragraph's colour"
    );
}

#[test]
fn a_first_letter_rule_colours_the_first_letter_only() {
    let page = page(
        "<style>p::first-letter { color: red }</style>\
<p style='margin:0;font-size:20px'>word</p>",
    );
    let runs = page.text_runs();
    let head = runs
        .iter()
        .find(|r| r.text == "w")
        .expect("the first letter is its own run");
    let tail = runs
        .iter()
        .find(|r| r.text == "ord")
        .expect("the rest of the word follows in one run");
    assert_eq!(head.color, RED, "the first letter takes the colour");
    assert_eq!(tail.color, BLACK, "and the rest keeps its own");
    assert!(
        tail.x > head.x,
        "the rest starts after the first letter: {} vs {}",
        tail.x,
        head.x
    );
}
