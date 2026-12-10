//! Coverage for CSS matrix rows that the engine implemented without a named
//! test. Each test closes one `⚠️` row in `docs/standards/css.md`.

use std::collections::HashMap;

use swiftforge_css::gradient::parse_background_image;
use swiftforge_css::{
    cascade, parse_stylesheet, set_anim_time, ComputedStyle, LengthUnit, Value,
};
use swiftforge_dom::{Document, NodeId, NodeKind};
use swiftforge_html::parse;

fn styled(html: &str, css: &str) -> (Document, HashMap<NodeId, ComputedStyle>) {
    let doc = parse(html);
    let sheet = parse_stylesheet(css);
    let styles = cascade(&doc, &sheet);
    (doc, styles)
}

fn by_tag(doc: &Document, tag: &str) -> NodeId {
    doc.descendants(doc.root())
        .into_iter()
        .find(|&id| doc.node(id).tag() == Some(tag))
        .unwrap_or_else(|| panic!("no <{tag}> in the document"))
}

#[test]
fn the_universal_selector_matches_every_element() {
    let (doc, styles) = styled("<div><p>x</p></div>", "* { color: red; }");
    let elements: Vec<NodeId> = doc
        .descendants(doc.root())
        .into_iter()
        .filter(|&id| doc.node(id).kind() == NodeKind::Element)
        .collect();
    assert!(elements.len() >= 3, "the document has elements: {elements:?}");
    for id in elements {
        assert_eq!(
            styles[&id].get("color").and_then(|v| v.to_rgb()),
            Some((255, 0, 0)),
            "`*` must reach every element, including {:?}",
            doc.node(id).tag()
        );
    }
}

#[test]
fn a_type_selector_beats_the_universal_one() {
    // `*` has zero specificity, so a type rule wins at equal order.
    let (doc, styles) = styled("<p>x</p>", "* { color: red; } p { color: blue; }");
    let p = by_tag(&doc, "p");
    assert_eq!(
        styles[&p].get("color").and_then(|v| v.to_rgb()),
        Some((0, 0, 255))
    );
}

#[test]
fn a_nested_variable_resolves_through_its_reference() {
    // `--a` names `--b`; resolving `color: var(--a)` has to follow the chain.
    let (doc, styles) = styled(
        "<p>x</p>",
        ":root { --b: #ff0000; --a: var(--b); } p { color: var(--a); }",
    );
    let p = by_tag(&doc, "p");
    assert_eq!(
        styles[&p].get("color").and_then(|v| v.to_rgb()),
        Some((255, 0, 0))
    );
}

#[test]
fn a_nested_variable_inside_calc_resolves_too() {
    let (doc, styles) = styled(
        "<p>x</p>",
        ":root { --gap: 10px; } p { width: calc(var(--gap) * 4); }",
    );
    let p = by_tag(&doc, "p");
    let width = styles[&p]
        .get("width")
        .expect("a resolved width")
        .to_px(16.0, 0.0);
    assert!((width - 40.0).abs() < 0.01, "width was {width}");
}

#[test]
fn a_rem_length_uses_the_sixteen_pixel_root() {
    // A `rem` is the root font size, not the element's own: a 2rem margin on an
    // `h1` (32px text) is 32px, not 64px.
    let (doc, styles) = styled("<h1>x</h1>", "h1 { margin-left: 2rem; }");
    let h1 = by_tag(&doc, "h1");
    let value = styles[&h1].get("margin-left").expect("margin-left");
    assert_eq!(value.to_px(32.0, 0.0), 32.0);
    assert_eq!(Value::Length(1.0, LengthUnit::Rem).to_px(10.0, 0.0), 16.0);
}

#[test]
fn a_percent_length_is_a_fraction_of_its_container() {
    let (doc, styles) = styled("<p>x</p>", "p { width: 50%; }");
    let p = by_tag(&doc, "p");
    let value = styles[&p].get("width").expect("width");
    assert_eq!(value, &Value::Length(50.0, LengthUnit::Percent));
    assert_eq!(value.to_px(16.0, 400.0), 200.0);
}

#[test]
fn a_repeating_gradient_repeats_after_its_last_stop() {
    let layers = parse_background_image(
        "repeating-linear-gradient(90deg, red 0 10%, blue 10% 20%)",
    );
    assert_eq!(layers.len(), 1);
    let g = &layers[0];
    assert!(g.repeating, "the repeating form must be flagged");
    // 5% and 25% are the same point of two consecutive tiles.
    let early = g.sample(0.05, 0.5);
    let next_tile = g.sample(0.25, 0.5);
    for channel in 0..4 {
        assert!(
            (early[channel] - next_tile[channel]).abs() < 1.0,
            "sample 0.05 {early:?} and 0.25 {next_tile:?} must agree"
        );
    }
    // 15% is the second colour of the tile.
    let mid = g.sample(0.15, 0.5);
    assert!(
        (mid[2] - 255.0).abs() < 1.0 && mid[0] < 1.0,
        "15% must be blue, was {mid:?}"
    );
}

#[test]
fn a_plain_gradient_ends_on_its_last_stop() {
    let layers = parse_background_image("linear-gradient(90deg, red 0 10%, blue 10% 20%)");
    let g = &layers[0];
    assert!(!g.repeating);
    let past = g.sample(0.25, 0.5);
    assert!(
        (past[2] - 255.0).abs() < 1.0 && past[0] < 1.0,
        "a non-repeating gradient keeps its last colour, was {past:?}"
    );
}

#[test]
fn calc_reads_a_negative_divisor_as_a_sign() {
    // `calc(650px / -2 - 21px)` is how a centred card pulls itself back; the
    // minus belongs to the divisor, it is not a subtraction.
    assert_eq!(
        Value::Raw("calc(650px / -2 - 15px - 6px)".into()).to_px(16.0, 0.0),
        -346.0
    );
    assert_eq!(Value::Raw("calc(-10px + 4px)".into()).to_px(16.0, 0.0), -6.0);
    assert_eq!(
        Value::Raw("calc((100% - 20px) / 2)".into()).to_px(16.0, 200.0),
        90.0
    );
}

#[test]
fn a_second_unit_animation_samples_at_its_midpoint() {
    // `animation-duration: 1s` is the form pages write; the engine's own unit is
    // milliseconds, so the time must convert rather than fall back to zero.
    let css = "@keyframes fade { from { opacity: 0; } to { opacity: 1; } } \
               .x { animation-name: fade; animation-duration: 1s; }";
    let doc = parse("<p class='x'>a</p>");
    let sheet = parse_stylesheet(css);
    set_anim_time(500.0);
    let styles = cascade(&doc, &sheet);
    set_anim_time(0.0);
    let p = by_tag(&doc, "p");
    match styles[&p].get("opacity") {
        Some(Value::Number(n)) => assert!((n - 0.5).abs() < 0.01, "opacity was {n}"),
        other => panic!("opacity was {other:?}, not a number"),
    }
}
