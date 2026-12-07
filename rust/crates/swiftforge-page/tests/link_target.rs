//! Link targets: a hover or middle click reads a link without following it, and
//! the click that does follow it carries the `target` the link named.

use swiftforge_page::{InteractivePage, Viewport};

fn page(html: &str) -> InteractivePage {
    let mut page = InteractivePage::new(
        html,
        Viewport {
            width: 400.0,
            height: 300.0,
        },
    );
    page.set_page_url("https://site.test/page.html".to_string());
    page.render();
    page
}

const BLANK_LINK: &str = "<html><body style='margin:0'>\
     <a href='/next.html' target='_blank' \
     style='display:block;height:100px'>go</a></body></html>";

const PLAIN_LINK: &str = "<html><body style='margin:0'>\
     <a href='/next.html' style='display:block;height:100px'>go</a></body></html>";

#[test]
fn a_link_reports_its_target_without_being_followed() {
    let mut page = page(BLANK_LINK);

    let hit = page.link_at(10.0, 10.0).expect("a link under the point");
    assert_eq!(hit.url, "https://site.test/next.html");
    assert_eq!(hit.target.as_deref(), Some("_blank"));
    assert!(!hit.no_referrer);

    // Reading the link did not click it; the click that follows names the same
    // target once.
    assert_eq!(
        page.click_at(10.0, 10.0).as_deref(),
        Some("https://site.test/next.html")
    );
    assert_eq!(page.take_link_target().as_deref(), Some("_blank"));
    assert_eq!(page.take_link_target(), None, "the target is read once");
}

#[test]
fn a_link_without_target_names_none() {
    let page = page(PLAIN_LINK);
    let hit = page.link_at(10.0, 10.0).expect("a link under the point");
    assert_eq!(hit.target, None);
}

#[test]
fn empty_page_area_has_no_link() {
    let page = page(PLAIN_LINK);
    assert!(page.link_at(10.0, 250.0).is_none());
}
