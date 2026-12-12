//! `text-transform`: layout changes the case of the text it shapes and paints.
//!
//! Why: `text-transform` was listed as an inherited property in the cascade but
//! no layout code read it, so `text-transform: uppercase` painted the authored
//! lowercase glyphs. These read the runs the engine hands the host, so the
//! assertion lands on the glyphs the host draws.

use swiftforge_page::{InteractivePage, Viewport};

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

/// The text of every run the page paints, in painting order.
fn painted_text(page: &InteractivePage) -> String {
    page.text_runs().iter().map(|run| run.text.as_str()).collect()
}

#[test]
fn uppercase_paints_upper_glyphs() {
    let page = page("<p style='margin:0;text-transform:uppercase'>hello world</p>");
    assert_eq!(
        painted_text(&page),
        "HELLO WORLD",
        "`uppercase` must paint upper glyphs"
    );
}

#[test]
fn lowercase_paints_lower_glyphs() {
    let page = page("<p style='margin:0;text-transform:lowercase'>HELLO World</p>");
    assert_eq!(
        painted_text(&page),
        "hello world",
        "`lowercase` must paint lower glyphs"
    );
}

#[test]
fn capitalize_uppercases_the_first_letter_of_every_word() {
    let page = page("<p style='margin:0;text-transform:capitalize'>hello wORLD</p>");
    assert_eq!(
        painted_text(&page),
        "Hello WORLD",
        "`capitalize` uppercases each word's first letter only"
    );
}

#[test]
fn a_child_inherits_the_transform() {
    let page = page("<div style='text-transform:uppercase'>a <span>bold</span> c</div>");
    assert_eq!(
        painted_text(&page),
        "A BOLD C",
        "the inherited value reaches a span's text"
    );
}
