//! Fullscreen: an element enters it, the document reports it, `Escape` leaves
//! it, and `fullscreenchange` fires once per transition.
//!
//! Why this exists: video players, slide decks and games call
//! `requestFullscreen()` and then style the element on `:fullscreen` and on the
//! `fullscreenchange` event. Without the state and the event, those pages render
//! a control that does nothing. The engine records the element and the host
//! sizes the page; this test pins the part the engine owns.

use swiftforge_page::{InteractivePage, Viewport};

fn page_with(html: &str) -> InteractivePage {
    let mut page = InteractivePage::new(
        html,
        Viewport {
            width: 640.0,
            height: 480.0,
        },
    );
    page.run_inline_scripts();
    page
}

const DOC: &str = "<html><body>\
    <div id='box' style='width:200px;height:100px'>box</div>\
    <p id='other'>other</p>\
    <script>\
      globalThis.__changes = 0;\
      document.addEventListener('fullscreenchange', function () { globalThis.__changes += 1; });\
    </script>\
  </body></html>";

#[test]
fn an_element_enters_fullscreen_and_leaves_it_on_escape() {
    let mut page = page_with(DOC);
    assert_eq!(
        page.eval_for_test("String(document.fullscreenElement)"),
        "null",
        "a fresh document has nothing in fullscreen"
    );

    page.run_script("document.getElementById('box').requestFullscreen();")
        .expect("the request runs");

    assert_eq!(
        page.eval_for_test("document.fullscreenElement.id"),
        "box",
        "the requested element is the one in fullscreen"
    );
    assert_eq!(
        page.eval_for_test("String(globalThis.__changes)"),
        "1",
        "entering fires one fullscreenchange"
    );
    assert!(page.is_fullscreen(), "the host reads the same state the page does");

    // Escape leaves it, and the page hears about the change.
    assert!(page.key("Escape"), "Escape is consumed by fullscreen");
    assert_eq!(
        page.eval_for_test("String(document.fullscreenElement)"),
        "null"
    );
    assert_eq!(
        page.eval_for_test("String(globalThis.__changes)"),
        "2",
        "leaving fires one fullscreenchange"
    );
    assert!(!page.is_fullscreen());
    assert!(
        !page.key("Escape"),
        "a second Escape is not consumed by fullscreen"
    );
}

#[test]
fn a_script_can_leave_fullscreen_and_a_second_request_fires_one_change() {
    let mut page = page_with(DOC);
    page.run_script("document.getElementById('box').requestFullscreen();")
        .expect("the request runs");
    // A second request for the element that already holds it changes nothing.
    page.run_script("document.getElementById('box').requestFullscreen();")
        .expect("the second request runs");
    assert_eq!(
        page.eval_for_test("String(globalThis.__changes)"),
        "1",
        "the same element asked twice fires one change"
    );

    // Another element takes fullscreen: one transition, and the new element.
    page.run_script("document.getElementById('other').requestFullscreen();")
        .expect("the third request runs");
    assert_eq!(page.eval_for_test("document.fullscreenElement.id"), "other");
    assert_eq!(page.eval_for_test("String(globalThis.__changes)"), "2");

    page.run_script("document.exitFullscreen();")
        .expect("exit runs");
    assert_eq!(
        page.eval_for_test("String(document.fullscreenElement)"),
        "null"
    );
    assert_eq!(page.eval_for_test("String(globalThis.__changes)"), "3");
}
