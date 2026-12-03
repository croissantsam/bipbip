#![cfg(target_os = "macos")]
//! The shell receives the face: every text run the engine hands over names the
//! family, weight and slope it must be drawn with, and the page's own layout was
//! measured in that face.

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
fn a_run_carries_the_face_the_cascade_resolved() {
    let page = page(
        "<p style='font-family: Menlo; font-weight: 700; font-style: italic'>Hello</p>",
    );
    let json = page.text_runs_json();
    assert!(json.contains("\"family\":\"Menlo\""), "{json}");
    assert!(json.contains("\"weight\":700"), "{json}");
    assert!(json.contains("\"italic\":true"), "{json}");
    assert!(json.contains("\"text\":\"Hello"), "{json}");
}

#[test]
fn an_unstyled_page_asks_for_the_system_face() {
    let page = page("<p>Hello</p>");
    let json = page.text_runs_json();
    assert!(json.contains("\"family\":\"\""), "{json}");
    assert!(json.contains("\"weight\":400"), "{json}");
    assert!(json.contains("\"italic\":false"), "{json}");
}

#[test]
fn the_page_is_laid_out_in_the_family_it_asked_for() {
    // "ii ii ii ii" at 60px: one line in the system face, more in Menlo, which
    // sets every glyph (spaces included) at 0.6em.
    let system = page("<p style='width: 60px; margin: 0'>ii ii ii ii</p>");
    let mono = page("<p style='width: 60px; margin: 0; font-family: monospace'>ii ii ii ii</p>");
    let system_runs = system.text_runs().len();
    let mono_runs = mono.text_runs().len();
    assert_eq!(system_runs, 1, "the system face fits the line in 60px");
    assert!(
        mono_runs > 1,
        "Menlo is wider, so the paragraph must wrap: {mono_runs} run(s)"
    );
}
