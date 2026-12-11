//! Tab and Shift-Tab walk the document's focusable elements in order, skip a
//! disabled control, and update `document.activeElement` with the move.

use swiftforge_page::{InteractivePage, Viewport};

/// The colour the engine paints its focus ring with (`CARET` in
/// `interactive/editing.rs`).
const RING: (u8, u8, u8) = (0x0a, 0x5f, 0xd6);
const GREEN: (u8, u8, u8) = (0, 255, 0);

fn count(page: &InteractivePage, rgb: (u8, u8, u8)) -> usize {
    let canvas = page.canvas().expect("canvas");
    canvas
        .pixels
        .chunks_exact(4)
        .filter(|px| (px[0], px[1], px[2]) == rgb)
        .count()
}

fn page(html: &str) -> InteractivePage {
    let mut page = InteractivePage::new(
        html,
        Viewport {
            width: 400.0,
            height: 300.0,
        },
    );
    page.set_page_url("https://site.test/".to_string());
    page
}

fn active(page: &mut InteractivePage) -> String {
    page.run_script("document.activeElement.id")
        .expect("activeElement")
        .to_string()
}

const PAGE: &str = "<html><body style='margin:0'>\
     <input id='a'>\
     <input id='b' disabled>\
     <button id='c'>go</button>\
     <div id='d' tabindex='0'></div>\
     <a id='e' href='/next'>next</a>\
     </body></html>";

#[test]
fn tab_moves_focus_to_the_next_focusable_element() {
    let mut page = page(PAGE);
    assert_eq!(active(&mut page), "", "nothing is focused until a Tab");

    assert!(page.key("Tab"), "Tab must be the page's key");
    assert_eq!(active(&mut page), "a");
    assert!(page.key("Tab"));
    assert_eq!(
        active(&mut page),
        "c",
        "a disabled field is skipped, not focused"
    );
    assert!(page.key("Tab"));
    assert_eq!(active(&mut page), "d", "a tabindex element takes focus");
    assert!(page.key("Tab"));
    assert_eq!(active(&mut page), "e");
    assert!(page.key("Tab"), "Tab wraps at the end, as a browser does");
    assert_eq!(active(&mut page), "a");

    // Shift-Tab walks back from the first element to the last.
    assert!(page.key("Shift+Tab"));
    assert_eq!(active(&mut page), "e");
    assert!(page.key("Shift+Tab"));
    assert_eq!(active(&mut page), "d");
}

#[test]
fn the_engine_ring_does_not_double_an_authored_outline() {
    let mut page = page(
        "<html><body style='margin:0'><style>\
         #a { width: 100px; height: 50px; margin: 10px; background: #ffffff }\
         #a:focus { outline: 4px solid #00ff00 }\
         #b { width: 100px; height: 50px; margin: 10px; background: #ffffff }\
         </style><div id='a' tabindex='0'></div><div id='b' tabindex='0'></div>\
         </body></html>",
    );
    page.render();
    assert!(page.key("Tab"));
    page.render();
    assert_eq!(active(&mut page), "a");
    assert!(
        count(&page, GREEN) > 0,
        "the page's own :focus outline paints"
    );
    assert_eq!(
        count(&page, RING),
        0,
        "the engine must not paint a second ring over an authored outline"
    );

    // A box with no outline of its own still gets the engine's ring.
    assert!(page.key("Tab"));
    page.render();
    assert_eq!(active(&mut page), "b");
    assert!(
        count(&page, RING) > 0,
        "an element without an outline must still show keyboard focus"
    );
}
