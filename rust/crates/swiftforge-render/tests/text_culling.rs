//! Only the text runs a viewport can show reach the host.
//!
//! The display list is in screen coordinates, so a run below the fold would be
//! clipped by the host anyway — but it would still be shaped and drawn, which
//! makes a long page's scroll frame cost grow with the document. The page-level
//! test is `swiftforge-page/tests/text_culling.rs`.

use swiftforge_display::{Clip, DisplayItem, DisplayList, Paint, Rect};
use swiftforge_render::{collect_text_runs, collect_text_runs_in_viewport};
use swiftforge_text::FontSpec;

fn text_item(baseline_y: f32, x: f32, clip: Option<Clip>) -> DisplayItem {
    DisplayItem {
        node: 1,
        clip,
        paint: Paint::TextRun {
            x,
            baseline_y,
            font_size: 16.0,
            font: FontSpec::default(),
            color: (0, 0, 0),
            text: format!("line at {baseline_y}"),
            letter_spacing: 0.0,
            word_spacing: 0.0,
        },
    }
}

fn clip(x: f32, y: f32, width: f32, height: f32) -> Clip {
    Clip {
        rect: Rect {
            x,
            y,
            width,
            height,
        },
        corners: swiftforge_display::Corners::uniform(0.0),
    }
}

#[test]
fn a_tall_document_reports_only_the_lines_the_viewport_shows() {
    let list = DisplayList::from_items(
        (0..100)
            .map(|i| text_item(10.0 + i as f32 * 20.0, 10.0, None))
            .collect(),
    );

    assert_eq!(
        collect_text_runs(&list).len(),
        100,
        "the whole list is still available"
    );

    let visible = collect_text_runs_in_viewport(&list, 800.0, 200.0);
    assert!(
        !visible.is_empty() && visible.len() < 20,
        "a 200 px viewport shows a handful of a 2000 px document, not all of it: {}",
        visible.len()
    );
    for run in &visible {
        assert!(
            run.baseline_y < 200.0 + 16.0 * 1.2,
            "a run below the viewport was kept: {}",
            run.baseline_y
        );
    }
    assert!(
        visible.iter().any(|r| r.baseline_y < 20.0),
        "the top line is still reported"
    );
    assert!(
        !visible.iter().any(|r| r.baseline_y > 1000.0),
        "a line far down the document is not"
    );
}

#[test]
fn a_line_past_the_right_edge_is_dropped() {
    let list = DisplayList::from_items(vec![
        text_item(20.0, 10.0, None),
        text_item(40.0, 900.0, None),
    ]);
    let visible = collect_text_runs_in_viewport(&list, 800.0, 200.0);
    assert_eq!(
        visible.len(),
        1,
        "the run starting past the right edge is gone"
    );
    assert_eq!(visible[0].x, 10.0);
}

#[test]
fn a_clip_narrows_visibility() {
    // The same baseline twice: one clip is on screen, the other has scrolled
    // away, so only the first run is worth drawing.
    let list = DisplayList::from_items(vec![
        text_item(30.0, 10.0, Some(clip(0.0, 10.0, 100.0, 40.0))),
        text_item(30.0, 10.0, Some(clip(0.0, 600.0, 100.0, 40.0))),
    ]);
    let visible = collect_text_runs_in_viewport(&list, 800.0, 200.0);
    assert_eq!(
        visible.len(),
        1,
        "only the clip that is on screen keeps its run"
    );
}

#[test]
fn a_line_on_either_edge_keeps_its_slack() {
    // A line whose glyphs reach into the viewport is visible even when its
    // baseline is outside it; one whose glyph box misses it entirely is not.
    let list = DisplayList::from_items(vec![
        text_item(199.0, 10.0, None), // baseline just inside the bottom edge
        text_item(-8.0, 10.0, None),  // descenders still on screen
        text_item(-40.0, 10.0, None), // gone above
        text_item(260.0, 10.0, None), // gone below
    ]);
    let visible = collect_text_runs_in_viewport(&list, 800.0, 200.0);
    let kept: Vec<f32> = visible.iter().map(|r| r.baseline_y).collect();
    assert_eq!(
        kept,
        vec![199.0, -8.0],
        "edges keep their slack, far lines go"
    );
}
