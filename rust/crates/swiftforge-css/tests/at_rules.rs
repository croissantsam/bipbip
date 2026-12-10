//! At-rule coverage: `@supports` evaluation, cascade layers (including
//! `!important`'s reversed order), the extended `@media` features, nested
//! media blocks, statement at-rules and `@keyframes` interpolation.

use std::collections::HashMap;

use swiftforge_css::{
    cascade, cascade_with_container, cascade_with_media, parse_container_query, parse_stylesheet,
    set_anim_time, ComputedStyle, ContainerSize, MediaContext, Value,
};
use swiftforge_dom::{Document, NodeId};
use swiftforge_html::parse;

fn styled(html: &str, css: &str) -> (Document, HashMap<NodeId, ComputedStyle>) {
    let doc = parse(html);
    let sheet = parse_stylesheet(css);
    let styles = cascade(&doc, &sheet);
    (doc, styles)
}

fn styled_with(
    html: &str,
    css: &str,
    ctx: &MediaContext,
) -> (Document, HashMap<NodeId, ComputedStyle>) {
    let doc = parse(html);
    let sheet = parse_stylesheet(css);
    let styles = cascade_with_media(&doc, &sheet, ctx);
    (doc, styles)
}

fn element(doc: &Document, tag: &str, class: Option<&str>) -> NodeId {
    doc.descendants(doc.root())
        .into_iter()
        .find(|&id| {
            let node = doc.node(id);
            node.tag() == Some(tag)
                && match class {
                    Some(want) => node
                        .attributes()
                        .get("class")
                        .map(|c| c.split_ascii_whitespace().any(|c| c == want))
                        .unwrap_or(false),
                    None => true,
                }
        })
        .unwrap_or_else(|| panic!("no <{tag}> element with class {class:?}"))
}

const DEFAULT_BLACK: Option<(u8, u8, u8)> = Some((0, 0, 0));
const RED: Option<(u8, u8, u8)> = Some((255, 0, 0));
const BLUE: Option<(u8, u8, u8)> = Some((0, 0, 255));
const GREEN: Option<(u8, u8, u8)> = Some((0, 128, 0));

fn color(styles: &HashMap<NodeId, ComputedStyle>, id: NodeId) -> Option<(u8, u8, u8)> {
    styles
        .get(&id)
        .and_then(|s| s.get("color"))
        .and_then(|v| v.to_rgb())
}

// ------------------------------------------------------------------ @supports

#[test]
fn supports_applies_a_condition_the_engine_meets() {
    let (doc, styles) = styled(
        "<p class='x'>a</p>",
        "@supports (display: grid) { .x { color: red; } }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), RED);
}

#[test]
fn supports_skips_a_property_the_engine_does_not_implement() {
    // `float` is not in the engine's property set, so the block must not apply —
    // and the rule after it must still be parsed.
    let (doc, styles) = styled(
        "<p class='x'>a</p>",
        "@supports (float: left) { .x { color: red; } } .x { color: green; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), GREEN);
}

#[test]
fn supports_skips_a_function_the_engine_does_not_implement() {
    let (doc, styles) = styled(
        "<p class='x'>a</p>",
        "@supports (background: conic-gradient(red, blue)) { .x { color: red; } }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), DEFAULT_BLACK);
}

#[test]
fn supports_composes_with_not_and_and_and_or() {
    let (doc, styles) = styled(
        "<p class='x'>a</p>",
        "@supports (display: grid) and (gap: 1rem) { .x { color: red; } }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), RED);

    let (doc, styles) = styled(
        "<p class='x'>a</p>",
        "@supports (display: grid) and (float: left) { .x { color: red; } }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), DEFAULT_BLACK);

    let (doc, styles) = styled(
        "<p class='x'>a</p>",
        "@supports not (float: left) { .x { color: blue; } }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), BLUE);

    let (doc, styles) = styled(
        "<p class='x'>a</p>",
        "@supports (float: left) or (display: flex) { .x { color: green; } }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), GREEN);
}

#[test]
fn supports_selector_asks_the_selector_parser() {
    let (doc, styles) = styled(
        "<div><p class='x'>a</p></div>",
        "@supports selector(:has(> p)) { .x { color: red; } }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), RED);
}

// -------------------------------------------------------------------- @layer

#[test]
fn a_later_layer_wins_at_equal_specificity() {
    let (doc, styles) = styled(
        "<p class='x'>a</p>",
        "@layer base { .x { color: red; } } @layer theme { .x { color: blue; } }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), BLUE);
}

#[test]
fn an_unlayered_rule_beats_every_layer() {
    let (doc, styles) = styled(
        "<p class='x'>a</p>",
        "@layer theme { .x { color: blue; } } .x { color: red; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), RED);
}

#[test]
fn a_layer_statement_fixes_the_order_before_the_blocks_appear() {
    // `a, b` declares a < b, so the earlier-written `@layer b` still wins over
    // the `@layer a` that comes later in the source.
    let (doc, styles) = styled(
        "<p class='x'>a</p>",
        "@layer a, b; @layer b { .x { color: red; } } @layer a { .x { color: blue; } }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), RED);
}

#[test]
fn important_reverses_the_layer_order() {
    // A layered `!important` beats an unlayered one…
    let (doc, styles) = styled(
        "<p class='x'>a</p>",
        ".x { color: green !important; } @layer base { .x { color: red !important; } }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), RED);

    // …and an earlier layer beats a later one.
    let (doc, styles) = styled(
        "<p class='x'>a</p>",
        "@layer base { .x { color: red !important; } } @layer theme { .x { color: blue !important; } }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), RED);
}

#[test]
fn a_normal_layered_rule_does_not_beat_an_unlayered_important_one() {
    let (doc, styles) = styled(
        "<p class='x'>a</p>",
        "@layer base { .x { color: red !important; } } .x { color: green; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), RED);
}

// -------------------------------------------------------------------- @media

#[test]
fn orientation_follows_the_viewport_shape() {
    let css = "@media (orientation: landscape) { .x { color: red; } }";
    let (doc, styles) = styled_with("<p class='x'>a</p>", css, &MediaContext::screen(1000.0, 500.0));
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), RED);

    let (doc, styles) = styled_with("<p class='x'>a</p>", css, &MediaContext::screen(500.0, 1000.0));
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), DEFAULT_BLACK);
}

#[test]
fn a_medium_only_applies_to_its_own_output() {
    let css = "@media print { .x { color: red; } } @media screen { .x { color: blue; } }";
    let (doc, styles) = styled_with("<p class='x'>a</p>", css, &MediaContext::screen(800.0, 600.0));
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), BLUE);

    let mut print = MediaContext::screen(800.0, 600.0);
    print.print = true;
    let (doc, styles) = styled_with("<p class='x'>a</p>", css, &print);
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), RED);
}

#[test]
fn screen_and_a_width_feature_both_have_to_hold() {
    let css = "@media screen and (max-width: 600px) { .x { color: red; } }";
    let (doc, styles) = styled_with("<p class='x'>a</p>", css, &MediaContext::screen(500.0, 600.0));
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), RED);

    let (doc, styles) = styled_with("<p class='x'>a</p>", css, &MediaContext::screen(900.0, 600.0));
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), DEFAULT_BLACK);
}

#[test]
fn prefers_color_scheme_reads_the_context() {
    let css = "@media (prefers-color-scheme: dark) { .x { color: red; } }";
    let (doc, styles) = styled_with("<p class='x'>a</p>", css, &MediaContext::screen(800.0, 600.0));
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), DEFAULT_BLACK);

    let mut dark = MediaContext::screen(800.0, 600.0);
    dark.prefers_dark = true;
    let (doc, styles) = styled_with("<p class='x'>a</p>", css, &dark);
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), RED);
}

#[test]
fn prefers_reduced_motion_reads_the_context() {
    let css = "@media (prefers-reduced-motion: reduce) { .x { color: green; } }";
    let mut reduced = MediaContext::screen(800.0, 600.0);
    reduced.prefers_reduced_motion = true;
    let (doc, styles) = styled_with("<p class='x'>a</p>", css, &reduced);
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), GREEN);
}

#[test]
fn height_features_are_evaluated() {
    let css = "@media (min-height: 600px) { .x { color: red; } }";
    let (doc, styles) = styled_with("<p class='x'>a</p>", css, &MediaContext::screen(800.0, 700.0));
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), RED);

    let (doc, styles) = styled_with("<p class='x'>a</p>", css, &MediaContext::screen(800.0, 400.0));
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), DEFAULT_BLACK);
}

#[test]
fn nested_media_blocks_must_both_match() {
    let css = "@media (min-width: 400px) { @media (max-width: 900px) { .x { color: red; } } }";
    let (doc, styles) = styled_with("<p class='x'>a</p>", css, &MediaContext::screen(600.0, 800.0));
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), RED);

    let (doc, styles) = styled_with("<p class='x'>a</p>", css, &MediaContext::screen(1000.0, 800.0));
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), DEFAULT_BLACK);
}

// ------------------------------------------------------- statement at-rules

#[test]
fn an_import_statement_does_not_swallow_the_next_rule() {
    let (doc, styles) = styled(
        "<p class='x'>a</p>",
        "@import url(\"other.css\"); .x { color: red; }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), RED);
}

// ---------------------------------------------------------------- @keyframes

fn opacity_at(html: &str, css: &str, at_ms: f32) -> f32 {
    let doc = parse(html);
    let sheet = parse_stylesheet(css);
    set_anim_time(at_ms);
    let styles = cascade(&doc, &sheet);
    set_anim_time(0.0);
    match styles
        .get(&element(&doc, "p", Some("x")))
        .and_then(|s| s.get("opacity"))
    {
        Some(Value::Number(n)) => *n,
        other => panic!("opacity was {other:?}, not a number"),
    }
}

#[test]
fn animation_timing_function_eases_each_segment() {
    let fade = "@keyframes fade { from { opacity: 0; } to { opacity: 1; } } \
                .x { animation-name: fade; animation-duration: 1000; animation-timing-function: TIMING; }";
    let linear = opacity_at("<p class='x'>a</p>", &fade.replace("TIMING", "linear"), 500.0);
    assert!((linear - 0.5).abs() < 0.01, "linear was {linear}");

    // ease-out moves faster than linear at the midpoint (the curve is above t).
    let ease_out = opacity_at("<p class='x'>a</p>", &fade.replace("TIMING", "ease-out"), 500.0);
    assert!(ease_out > 0.6 && ease_out < 0.95, "ease-out was {ease_out}");

    // ease-in is behind linear at the midpoint.
    let ease_in = opacity_at("<p class='x'>a</p>", &fade.replace("TIMING", "ease-in"), 500.0);
    assert!(ease_in < 0.4, "ease-in was {ease_in}");
}

#[test]
fn steps_quantize_the_fraction() {
    let css = "@keyframes fade { from { opacity: 0; } to { opacity: 1; } } \
               .x { animation-name: fade; animation-duration: 1000; animation-timing-function: steps(2, end); }";
    // 25% is inside the first of two steps, so the value has not moved yet.
    let quarter = opacity_at("<p class='x'>a</p>", css, 250.0);
    assert_eq!(quarter, 0.0, "first step was {quarter}");
    // 75% is inside the second step: half way through the animation's steps.
    let three_quarters = opacity_at("<p class='x'>a</p>", css, 750.0);
    assert!((three_quarters - 0.5).abs() < 0.01, "second step was {three_quarters}");
}

#[test]
fn keyframes_interpolate_against_the_animation_clock() {
    let doc = parse("<p class='x'>a</p>");
    let sheet = parse_stylesheet(
        "@keyframes fade { from { opacity: 0; } to { opacity: 1; } } \
         .x { animation-name: fade; animation-duration: 1000; }",
    );
    eprintln!("keyframes={:?}", sheet.keyframes.keys().collect::<Vec<_>>());
    set_anim_time(500.0);
    let midpoint = cascade(&doc, &sheet);
    let opacity = midpoint
        .get(&element(&doc, "p", Some("x")))
        .and_then(|s| s.get("opacity"))
        .cloned();
    set_anim_time(0.0);
    match opacity {
        Some(Value::Number(n)) => assert!((n - 0.5).abs() < 0.01, "opacity was {n}"),
        other => panic!("opacity was {other:?}, not a number"),
    }
}

// ---------------------------------------------------------------- @container

#[test]
fn a_container_query_matches_by_the_containers_own_width() {
    // The width a `@container` query asks about is the container's own, never
    // the viewport: a 600px card is 600px wide on a 100px viewport too. The
    // layout stage measures the container; the cascade reads the size it is
    // given here and never guesses one.
    let doc = parse("<div class='card'><p class='x'>a</p></div>");
    let sheet = parse_stylesheet(
        "@container (min-width: 500px) { .x { color: red } } \
         @container wide (min-width: 500px) { .x { background-color: blue } }",
    );
    let card = element(&doc, "div", Some("card"));
    let x = element(&doc, "p", Some("x"));
    // A viewport far narrower than the query: it must not decide anything.
    let narrow = MediaContext::screen(100.0, 80.0);

    let mut sizes = HashMap::new();
    sizes.insert(card, ContainerSize::new(600.0));
    let styles = cascade_with_container(&doc, &sheet, &narrow, &sizes);
    assert_eq!(
        color(&styles, x),
        RED,
        "a 600px container satisfies min-width 500px"
    );
    assert!(
        styles[&x].get("background-color").is_none(),
        "an unnamed container does not answer the query named `wide`"
    );

    let mut sizes = HashMap::new();
    sizes.insert(card, ContainerSize::new(600.0).named("wide"));
    let styles = cascade_with_container(&doc, &sheet, &narrow, &sizes);
    assert!(
        styles[&x].get("background-color").is_some(),
        "a named container answers the query that names it"
    );

    // 400px is under the query, whatever the viewport says this time.
    let mut sizes = HashMap::new();
    sizes.insert(card, ContainerSize::new(400.0).named("wide"));
    let wide_viewport = MediaContext::screen(1000.0, 800.0);
    let styles = cascade_with_container(&doc, &sheet, &wide_viewport, &sizes);
    assert_eq!(
        color(&styles, x),
        DEFAULT_BLACK,
        "400px does not satisfy min-width 500px"
    );

    // With no measured container the block stays out: a query answered against
    // the viewport would be a fake.
    let styles = cascade(&doc, &sheet);
    assert_eq!(color(&styles, x), DEFAULT_BLACK);
}

#[test]
fn a_container_query_this_engine_cannot_read_skips_the_block() {
    // A feature the parser does not read is not guessed into a width, and the
    // rules around the block must still apply.
    assert!(parse_container_query("(aspect-ratio: 1)").is_none());
    let query = parse_container_query("sidebar (min-width: 30em)").expect("a width condition");
    assert_eq!(query.name.as_deref(), Some("sidebar"));
    assert_eq!(query.min_width, Some(480.0), "30em at the 16px root");

    let (doc, styles) = styled(
        "<p class='b'>a</p>",
        "@container (aspect-ratio: 1) { .b { color: red } } .b { color: blue }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("b"))), BLUE);
}

// ---------------------------------------------------------- @property / @scope

#[test]
fn a_registered_property_does_not_inherit_and_falls_back_to_its_initial_value() {
    // `inherits: false` means the property starts fresh on every element: the
    // outer box sets --brand: red, and the paragraph inside it still reads the
    // registered initial value instead of inheriting red.
    let (doc, styles) = styled(
        "<div class='outer'><p class='x'>a</p></div>",
        "@property --brand { syntax: '<color>'; inherits: false; initial-value: green } \
         .outer { --brand: red; color: var(--brand) } \
         .x { color: var(--brand) }",
    );
    assert_eq!(
        color(&styles, element(&doc, "div", Some("outer"))),
        RED,
        "the element that sets the property reads its own value"
    );
    assert_eq!(
        color(&styles, element(&doc, "p", Some("x"))),
        GREEN,
        "a property that does not inherit starts at its initial value"
    );
}

#[test]
fn a_registered_property_inherits_unless_it_says_otherwise() {
    let (doc, styles) = styled(
        "<div class='outer'><p class='x'>a</p></div>",
        "@property --brand { syntax: '<color>'; initial-value: blue } \
         .outer { --brand: red } \
         .x { color: var(--brand) }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), RED);
}

#[test]
fn a_scoped_rule_reaches_only_the_descendants_of_its_root() {
    let (doc, styles) = styled(
        "<div class='card'><p class='a'>in</p></div><p class='b'>out</p>",
        "@scope (.card) { p { color: red } }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("a"))), RED);
    assert_eq!(
        color(&styles, element(&doc, "p", Some("b"))),
        DEFAULT_BLACK,
        "a paragraph outside the scope root is untouched"
    );
}

#[test]
fn a_scope_limit_skips_the_block_instead_of_reaching_past_it() {
    // `to (.limit)` sets a boundary this engine does not implement. Applying the
    // block without the boundary would reach elements the author excluded.
    let (doc, styles) = styled(
        "<div class='card'><p class='a'>x</p></div>",
        "@scope (.card) to (.stop) { p { color: red } }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("a"))), DEFAULT_BLACK);
}

#[test]
fn a_starting_style_block_is_read_and_leaves_the_resting_style_alone() {
    // `@starting-style` gives an element the style its entry transition starts
    // from. The engine runs no transitions on insertion, so the block must not
    // become the resting style — and the rules around it must still apply.
    let sheet = parse_stylesheet("@starting-style { .c { opacity: 0 } }");
    assert!(sheet.rules.is_empty(), "no resting rule comes out of the block");

    let (doc, styles) = styled(
        "<p class='x'>a</p>",
        "@starting-style { .x { color: red } } .x { color: green }",
    );
    assert_eq!(color(&styles, element(&doc, "p", Some("x"))), GREEN);
}
