//! Find in page reaches the text the page paints, in reading order.
//!
//! Why: a match must be a place the reader can see, so the walk is over the
//! frame's text runs and each match carries the rectangle the glyphs occupy.
//! `⌘G` goes to the next match and wraps to the first without losing the list.

use swiftforge_product::find::Find;
use swiftforge_page::{InteractivePage, Viewport};

fn page(html: &str) -> InteractivePage {
    let mut page = InteractivePage::new(
        html,
        Viewport {
            width: 400.0,
            height: 400.0,
        },
    );
    page.set_page_url("https://find.test/".to_string());
    page.render();
    page
}

#[test]
fn find_highlights_every_match_and_wraps() {
    let page = page(
        "<html><body style='margin:0'><p style='margin:0'>\
         the cat sat on the mat</p></body></html>",
    );
    let mut find = Find::of(&page, "the");
    assert_eq!(
        find.len(),
        2,
        "both occurrences are found: {:?}",
        find.matches()
    );

    let first = find.matches()[0].clone();
    let second = find.matches()[1].clone();
    assert!(
        first.rect.width > 0.0 && first.rect.height > 0.0,
        "a match has a box: {:?}",
        first.rect
    );
    assert!(
        (first.rect.y - second.rect.y).abs() < 0.01,
        "both sit on the one painted line: {:?} vs {:?}",
        first.rect,
        second.rect
    );
    assert!(
        second.rect.x > first.rect.x + first.rect.width,
        "the second match is to the right of the first: {:?} vs {:?}",
        first.rect,
        second.rect
    );

    assert_eq!(find.active(), Some(&first), "the search starts at the first");
    assert_eq!(find.next(), Some(&second));
    assert_eq!(
        find.next(),
        Some(&first),
        "after the last match, next wraps to the first"
    );
    assert_eq!(
        find.previous(),
        Some(&second),
        "before the first match, previous wraps to the last"
    );
}

#[test]
fn a_match_carries_the_text_the_page_spells() {
    let page = page("<html><body style='margin:0'><p style='margin:0'>The Cat</p></body></html>");
    let find = Find::of(&page, "the");
    assert_eq!(find.len(), 1, "the comparison ignores case");
    let found = &find.matches()[0];
    let run = &page.text_runs()[found.run];
    assert_eq!(
        &run.text[found.start..found.end],
        "The",
        "the match is the page's own spelling, not the query's"
    );
}

#[test]
fn a_hidden_element_is_not_found() {
    let page = page(
        "<html><body style='margin:0'>\
         <p style='margin:0'>visible words</p>\
         <p style='margin:0;display:none'>visible words</p>\
         </body></html>",
    );
    let find = Find::of(&page, "visible");
    assert_eq!(
        find.len(),
        1,
        "a box layout dropped paints no run, so it has nothing to find: {:?}",
        find.matches()
    );
}

#[test]
fn an_empty_query_finds_nothing() {
    let page = page("<html><body><p>text</p></body></html>");
    let find = Find::of(&page, "");
    assert!(find.is_empty());
    assert_eq!(find.active(), None);
    assert_eq!(Find::of(&page, "").next(), None);
}
