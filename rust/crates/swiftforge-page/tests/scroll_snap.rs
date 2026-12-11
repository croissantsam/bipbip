//! `scroll-snap-type` / `scroll-snap-align`: a scroll container's offsets stop
//! on its children's snap points instead of wherever a wheel left them.
//!
//! Why: a deck of slides or a row of cards is written with scroll snapping, and
//! without it a wheel parks the content between two slides. These drive the
//! real wheel path and read the box's own offset, so a snap that only changed a
//! field the test could not see would fail.

use swiftforge_dom::NodeId;
use swiftforge_page::{InteractivePage, Viewport};

/// A 200x200 box that holds four 200 px slides, so its content is 800 px tall
/// and it can scroll 600 px. Every slide names `scroll-snap-align: start`.
fn deck(snap_type: &str) -> String {
    format!(
        "<div id='deck' style='width: 200px; height: 200px; overflow: auto; \
scroll-snap-type: {snap_type}'>\
<div style='height: 200px; background: #ff0000; scroll-snap-align: start'></div>\
<div style='height: 200px; background: #00ff00; scroll-snap-align: start'></div>\
<div style='height: 200px; background: #0000ff; scroll-snap-align: start'></div>\
<div style='height: 200px; background: #ffff00; scroll-snap-align: start'></div>\
</div>"
    )
}

fn page(snap_type: &str) -> (InteractivePage, NodeId) {
    let html = deck(snap_type);
    let mut page = InteractivePage::new(
        &html,
        Viewport {
            width: 200.0,
            height: 300.0,
        },
    );
    page.add_author_css("body{margin:0}");
    page.render();
    let node = {
        let dom = page.dom();
        let doc = dom.borrow();
        doc.descendants(doc.root())
            .into_iter()
            .find(|id| doc.node(*id).attributes().get("id") == Some("deck"))
            .expect("the slide deck")
    };
    (page, node)
}

#[test]
fn a_mandatory_container_stops_on_the_nearest_slide() {
    let (mut page, deck) = page("y mandatory");
    assert_eq!(
        page.scroll_offset(deck.0),
        (0.0, 0.0),
        "it starts at the first slide"
    );

    assert!(
        page.wheel(100.0, 100.0, 0.0, 250.0),
        "the deck under the wheel takes it"
    );
    assert_eq!(
        page.scroll_offset(deck.0),
        (0.0, 200.0),
        "250 px of wheel is nearer the second slide than the third, so it snaps back to 200"
    );

    assert!(page.wheel(100.0, 100.0, 0.0, 250.0));
    assert_eq!(
        page.scroll_offset(deck.0),
        (0.0, 400.0),
        "another 250 px from 200 lands nearer the third slide"
    );
}

#[test]
fn a_proximity_container_only_snaps_when_the_offset_is_close() {
    let (mut page, deck) = page("y proximity");

    assert!(page.wheel(100.0, 100.0, 0.0, 250.0));
    assert_eq!(
        page.scroll_offset(deck.0),
        (0.0, 200.0),
        "250 is within a third of the 200 px viewport of the second slide, so it snaps"
    );

    // From 200, a 300 px wheel lands at 500: 100 px from the nearest point, more
    // than the proximity range, so the offset stays where the wheel put it.
    assert!(page.wheel(100.0, 100.0, 0.0, 300.0));
    assert_eq!(
        page.scroll_offset(deck.0),
        (0.0, 500.0),
        "a proximity container leaves an offset it is not near a point at"
    );
}

#[test]
fn a_container_without_a_snap_type_scrolls_exactly_as_before() {
    let (mut page, deck) = page("none");
    assert!(page.wheel(100.0, 100.0, 0.0, 250.0));
    assert_eq!(
        page.scroll_offset(deck.0),
        (0.0, 250.0),
        "no snap type, no snapping"
    );
}
