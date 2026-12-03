#![cfg(target_os = "macos")]
//! What the shell draws follows the line box: baselines are spaced by
//! `line-height`, and a paragraph's default spacing is unchanged.

use swiftforge_page::{InteractivePage, Viewport};

fn page(html: &str) -> InteractivePage {
    let mut page = InteractivePage::new(
        html,
        Viewport {
            width: 400.0,
            height: 400.0,
        },
    );
    page.render();
    page
}

/// The distinct baselines of the painted runs, in order.
fn baselines(page: &InteractivePage) -> Vec<f32> {
    let mut ys: Vec<f32> = page.text_runs().iter().map(|run| run.baseline_y).collect();
    ys.dedup();
    ys
}

const WRAPPING: &str = "ii ii ii ii";

#[test]
fn painted_baselines_follow_line_height() {
    let tall = page(&format!(
        "<p style='margin: 0; width: 40px; line-height: 40px'>{WRAPPING}</p>"
    ));
    let ys = baselines(&tall);
    assert!(ys.len() >= 2, "the paragraph must wrap: {ys:?}");
    for pair in ys.windows(2) {
        let gap = pair[1] - pair[0];
        assert!(
            (gap - 40.0).abs() < 0.01,
            "lines must be 40px apart, got {gap}"
        );
    }
}

#[test]
fn the_default_pitch_is_a_hair_over_one_em() {
    let plain = page(&format!("<p style='margin: 0; width: 40px'>{WRAPPING}</p>"));
    let ys = baselines(&plain);
    assert!(ys.len() >= 2, "the paragraph must wrap: {ys:?}");
    let gap = ys[1] - ys[0];
    assert!(
        (gap - 19.2).abs() < 0.01,
        "normal line spacing is 1.2 em of 16px, got {gap}"
    );
}
