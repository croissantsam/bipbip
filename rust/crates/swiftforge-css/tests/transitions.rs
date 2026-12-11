//! CSS transitions: a property that changes between two cascades walks to its
//! new value instead of jumping.
//!
//! The clock is pinned here, so the test states the instants it wants instead of
//! waiting for real time.

use std::collections::HashMap;

use swiftforge_css::{
    cascade, clear_transitions, parse_stylesheet, set_anim_time_override, ComputedStyle,
};
use swiftforge_dom::{Document, NodeId};
use swiftforge_html::parse;

fn target(doc: &Document) -> NodeId {
    doc.descendants(doc.root())
        .into_iter()
        .find(|&id| doc.node(id).attributes().get("class") == Some("box"))
        .expect("the .box element")
}

fn colour(styles: &HashMap<NodeId, ComputedStyle>, id: NodeId) -> Option<(u8, u8, u8)> {
    styles.get(&id).and_then(|s| s.get("color")).and_then(|v| v.to_rgb())
}

const RED: Option<(u8, u8, u8)> = Some((255, 0, 0));
const BLUE: Option<(u8, u8, u8)> = Some((0, 0, 255));

fn sheet(css: &str) -> swiftforge_css::Stylesheet {
    parse_stylesheet(css)
}

#[test]
fn a_colour_transition_reaches_its_endpoint() {
    let doc = parse("<div class='box'>x</div>");
    let id = target(&doc);
    let red = sheet(".box { transition: color 200ms linear; color: rgb(255, 0, 0) }");
    let blue = sheet(".box { transition: color 200ms linear; color: rgb(0, 0, 255) }");
    clear_transitions();

    set_anim_time_override(Some(0.0));
    let first = cascade(&doc, &red);
    assert_eq!(colour(&first, id), RED, "the first cascade paints the sheet's colour");

    // The change lands at t = 0 and starts the transition from red.
    let started = cascade(&doc, &blue);
    assert_eq!(colour(&started, id), RED, "the transition starts where it was");

    // Half way is half red and half blue.
    set_anim_time_override(Some(100.0));
    let middle = cascade(&doc, &blue);
    let (r, g, b) = colour(&middle, id).expect("a colour");
    assert_eq!(g, 0, "green stays at 0 all the way: ({r}, {g}, {b})");
    assert!(
        (120..=136).contains(&r) && (120..=136).contains(&b),
        "half way between red and blue: ({r}, {g}, {b})"
    );

    // Past the duration it is the target colour, exactly.
    set_anim_time_override(Some(500.0));
    let end = cascade(&doc, &blue);
    assert_eq!(colour(&end, id), BLUE, "the transition ends on its target");
    set_anim_time_override(None);
}

#[test]
fn a_transition_starts_from_the_previous_colour() {
    let doc = parse("<div class='box'>x</div>");
    let id = target(&doc);
    let red = sheet(".box { transition: color 300ms linear; color: rgb(255, 0, 0) }");
    let blue = sheet(".box { transition: color 300ms linear; color: rgb(0, 0, 255) }");
    clear_transitions();

    set_anim_time_override(Some(0.0));
    let first = cascade(&doc, &red);
    assert_eq!(colour(&first, id), RED);

    // The frame the change lands on still shows the old colour: a transition
    // starts where the element was, it does not jump to the new one.
    let same_instant = cascade(&doc, &blue);
    assert_eq!(
        colour(&same_instant, id),
        RED,
        "at t = 0 the element is still red"
    );

    set_anim_time_override(Some(150.0));
    let middle = cascade(&doc, &blue);
    let (r, _, b) = colour(&middle, id).expect("a colour");
    assert!(
        (120..=136).contains(&r) && (120..=136).contains(&b),
        "half the duration is half the change: ({r}, {b})"
    );
    set_anim_time_override(None);
}

#[test]
fn a_transition_with_no_duration_jumps_to_the_new_value() {
    let doc = parse("<div class='box'>x</div>");
    let id = target(&doc);
    let red = sheet(".box { transition: color 0s; color: rgb(255, 0, 0) }");
    let blue = sheet(".box { transition: color 0s; color: rgb(0, 0, 255) }");
    clear_transitions();

    set_anim_time_override(Some(0.0));
    assert_eq!(colour(&cascade(&doc, &red), id), RED);
    // No duration, nothing to walk: the new value is on screen at once.
    assert_eq!(colour(&cascade(&doc, &blue), id), BLUE);
    set_anim_time_override(None);
}
