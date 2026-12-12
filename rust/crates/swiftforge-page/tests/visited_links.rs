//! `:visited`: the session history the embedder hands the page reaches the
//! cascade, so a link to a page the session visited paints in the visited
//! colour.
//!
//! Why: `selector.rs` answered false for `:visited`, so a visited link kept its
//! unvisited colour. These read the runs the engine hands the host, so the
//! assertion lands on the colour the host draws.

use swiftforge_page::{InteractivePage, Viewport};

const RED: (u8, u8, u8) = (255, 0, 0);
const BLUE: (u8, u8, u8) = (0, 0, 255);

fn page(html: &str) -> InteractivePage {
    let mut page = InteractivePage::new(
        html,
        Viewport {
            width: 400.0,
            height: 300.0,
        },
    );
    page.set_page_url("https://example.com/page".to_string());
    page.add_author_css("body{margin:0}a{color:blue}a:visited{color:red}");
    page
}

fn colour_of(page: &InteractivePage, text: &str) -> (u8, u8, u8) {
    page.text_runs()
        .iter()
        .find(|run| run.text == text)
        .unwrap_or_else(|| panic!("the page paints {text:?}"))
        .color
}

#[test]
fn a_link_the_session_visited_paints_in_the_visited_colour() {
    let mut page = page(
        "<a class='seen' href='/seen'>seen</a> <a class='other' href='/other'>other</a>",
    );
    page.set_session_history(vec!["https://example.com/seen".to_string()]);
    page.render();
    assert_eq!(
        colour_of(&page, "seen"),
        RED,
        "a relative href resolves against the page URL and matches the history"
    );
    assert_eq!(
        colour_of(&page, "other"),
        BLUE,
        "a link the session did not visit keeps the unvisited colour"
    );
}

#[test]
fn without_history_no_link_is_visited() {
    let mut page = page("<a class='seen' href='/seen'>seen</a>");
    page.render();
    assert_eq!(colour_of(&page, "seen"), BLUE);
}
