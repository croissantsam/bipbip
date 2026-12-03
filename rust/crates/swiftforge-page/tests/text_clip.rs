#![cfg(target_os = "macos")]
//! The host rasterizes text itself, so the clip has to travel with every run:
//! `overflow: hidden` must reach CoreText, not just the software canvas.

use swiftforge_page::{InteractivePage, Viewport};

fn page(html: &str) -> InteractivePage {
    let mut page = InteractivePage::new(
        html,
        Viewport {
            width: 400.0,
            height: 300.0,
        },
    );
    page.render();
    page
}

#[test]
fn a_run_inside_a_hidden_box_carries_its_clip() {
    let page = page(
        "<div style='overflow: hidden; width: 80px; height: 20px'>\
         Hello there, this line is much longer than the box</div>",
    );
    let runs = page.text_runs();
    assert!(!runs.is_empty(), "the text is emitted as runs");
    for run in runs {
        let clip = run.clip.expect("every run of the clipped box is clipped");
        assert_eq!(clip.rect.width, 80.0, "clipped to the box's width");
        assert_eq!(clip.rect.height, 20.0, "and its height");
    }
}

#[test]
fn an_unclipped_run_carries_no_clip() {
    let page = page("<p>Hello</p>");
    let runs = page.text_runs();
    assert!(!runs.is_empty());
    assert!(
        runs.iter().all(|run| run.clip.is_none()),
        "nothing to clip on a plain page"
    );
}

#[test]
fn the_json_gives_the_host_the_clip() {
    let clipped = page(
        "<div style='overflow: hidden; width: 80px; height: 20px'>\
         Hello there, this line is much longer than the box</div>",
    );
    let json = clipped.text_runs_json();
    assert!(json.contains("\"clip\":["), "the clip is serialized: {json}");
    assert!(json.contains(",80,"), "with the box's width: {json}");

    let plain = page("<p>Hello</p>").text_runs_json();
    assert!(plain.contains("\"clip\":null"), "{plain}");
}

#[test]
fn a_clip_rect_is_the_padding_box_in_page_coordinates() {
    let page = self::page(
        "<div style='overflow: hidden; width: 100px; height: 40px; padding: 10px; \
         margin: 0'>\
         Hello there, this line is much longer than the box</div>",
    );
    let run = page.text_runs().first().expect("a run");
    let clip = run.clip.expect("clipped");
    assert_eq!(clip.rect.width, 120.0, "content plus padding");
    assert_eq!(clip.rect.height, 60.0);
    assert!(
        run.x >= clip.rect.x && run.x <= clip.rect.x + clip.rect.width,
        "the run starts inside its clip: {} vs {}",
        run.x,
        clip.rect.x
    );
}
