//! The cascade's match/apply split is a switch a measurement host turns on, not
//! a cost every page pays: a page that never asks must report zero, and one that
//! asks must report the two halves of the walk it just ran.

use swiftforge_page::{InteractivePage, Viewport};

fn page() -> InteractivePage {
    InteractivePage::new(
        "<body><div class=\"a\">one</div><div class=\"a\">two</div></body>",
        Viewport {
            width: 200.0,
            height: 100.0,
        },
    )
}

#[test]
fn a_page_that_never_asked_reports_no_split() {
    let mut page = page();
    page.render();
    let stages = page.last_frame_stages();
    assert_eq!(stages.cascade_match, 0.0, "matching was timed unasked");
    assert_eq!(stages.cascade_apply, 0.0, "writing was timed unasked");
    assert_eq!(stages.cascade_tag, 0.0, "tag defaults were timed unasked");
    assert_eq!(stages.cascade_inherit, 0.0, "inheritance was timed unasked");
    assert_eq!(stages.cascade_custom, 0.0, "custom properties were timed unasked");
    // The stage is still timed: the switch covers only the split inside it.
    assert!(stages.cascade > 0.0, "the cascade stage is not measured");
}

#[test]
fn a_page_that_asked_reports_both_halves() {
    let mut page = page();
    page.set_cascade_timing(true);
    page.render();
    let stages = page.last_frame_stages();
    assert!(
        stages.cascade_apply > 0.0,
        "the split is on but no declaration writing was measured"
    );
    // Tag defaults and inheritance run before any rule matches, even here.
    assert!(
        stages.cascade_tag > 0.0,
        "the split is on but no tag default was measured"
    );
    assert!(
        stages.cascade_inherit > 0.0,
        "the split is on but no inheritance was measured"
    );
    // Every part belongs to the stage, so their sum cannot run far past it.
    let parts = stages.cascade_tag
        + stages.cascade_inherit
        + stages.cascade_custom
        + stages.cascade_match
        + stages.cascade_apply;
    assert!(
        parts <= stages.cascade + 0.05,
        "the five parts {parts} exceed the cascade {}",
        stages.cascade
    );
}
