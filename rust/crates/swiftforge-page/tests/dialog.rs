#![cfg(target_os = "macos")]
//! `<dialog>`: `showModal()` puts the dialog above the whole page, behind its
//! `::backdrop`, and the page under it stops taking clicks. `show()` on a
//! second dialog opens it in flow and leaves the top layer alone.
//!
//! Why: a modal dialog must cover content that has a higher `z-index` than it
//! (a page box with `z-index: 10` here), and a click on a control behind it must
//! not focus that control. Both are read from the real paint and the real click
//! path, not from the DOM alone.

use swiftforge_page::{InteractivePage, Viewport};

/// A page box at `z-index: 10` and a red focusable button under it, then a
/// dialog the author pins over their right edge. The dialog is closed at first:
/// the UA stylesheet paints no `dialog` until it is open.
const PAGE: &str = "<html><body style='margin:0'>\
<div style='position:absolute;left:0;top:0;width:200px;height:150px;background:#ff0000;z-index:10'></div>\
<button id='under' style='position:absolute;left:10px;top:10px;width:80px;height:40px;border:0;z-index:20'>x</button>\
<dialog id='d' style='position:fixed;left:150px;top:20px;width:100px;height:80px;background:#ffffff;border:0;padding:0;margin:0'>\
<button id='in' style='width:40px;height:20px;border:0'>ok</button></dialog>\
<dialog id='d2' style='position:absolute;left:250px;top:200px;width:60px;height:40px;background:#ffff00;border:0;padding:0;margin:0'>two</dialog>\
<style>dialog::backdrop { background-color: rgb(0, 0, 255) }\
button:focus { background: #00ff00 }</style>\
</body></html>";

struct Page {
    page: InteractivePage,
}

impl Page {
    fn new() -> Page {
        let mut page = InteractivePage::new(
            PAGE,
            Viewport {
                width: 400.0,
                height: 300.0,
            },
        );
        page.render();
        Page { page }
    }

    fn render(&mut self) {
        self.page.render();
    }

    fn rgb(&self, x: usize, y: usize) -> (u8, u8, u8) {
        let canvas = self.page.canvas().expect("canvas");
        let i = (y * canvas.width as usize + x) * 4;
        (canvas.pixels[i], canvas.pixels[i + 1], canvas.pixels[i + 2])
    }

    fn is(&self, x: usize, y: usize, rgb: (u8, u8, u8)) -> bool {
        self.rgb(x, y) == rgb
    }

    fn eval(&mut self, src: &str) -> String {
        self.page.eval_for_test(src)
    }
}

const WHITE: (u8, u8, u8) = (255, 255, 255);
const RED: (u8, u8, u8) = (255, 0, 0);
const GREEN: (u8, u8, u8) = (0, 255, 0);
const BLUE: (u8, u8, u8) = (0, 0, 255);

#[test]
fn show_modal_puts_the_dialog_in_the_top_layer_and_inerts_the_rest() {
    let mut page = Page::new();

    // Closed: the dialog's white box paints nothing, so the red page shows
    // through where the dialog will land, and the backdrop covers nothing.
    assert_eq!(page.eval("document.getElementById('d').open"), "false");
    assert!(page.is(180, 60, RED), "a closed dialog paints nothing: {:?}", page.rgb(180, 60));
    assert!(page.is(350, 250, WHITE), "no backdrop before showModal");

    page.eval("document.getElementById('d').showModal()");
    page.render();
    assert_eq!(page.eval("document.getElementById('d').open"), "true");

    // The dialog covers the box with a higher z-index: the top layer wins over
    // every stacking context on the page.
    assert!(
        page.is(180, 60, WHITE),
        "the dialog must paint over the z-index: 10 box: {:?}",
        page.rgb(180, 60)
    );
    // Its ::backdrop fills the viewport, under the dialog and over the page.
    assert!(
        page.is(350, 250, BLUE),
        "the backdrop covers the empty page: {:?}",
        page.rgb(350, 250)
    );
    assert!(
        page.is(10, 10, BLUE),
        "the backdrop covers page content too: {:?}",
        page.rgb(10, 10)
    );

    // The rest of the page is inert: a click on the button behind the backdrop
    // focuses nothing, so the dialog keeps focus.
    assert_eq!(page.eval("document.activeElement.id"), "d", "showModal() focuses the dialog");
    page.page.click_at(50.0, 25.0);
    page.render();
    assert_eq!(
        page.eval("document.activeElement.id"),
        "d",
        "a covered button must not take focus"
    );
    // It never matched `:focus`, so its colour did not change under the
    // translucent page. Read the focus chain, not the covered pixels.

    // A click inside the dialog reaches its own control.
    page.page.click_at(165.0, 30.0);
    page.render();
    assert_eq!(
        page.eval("document.activeElement.id"),
        "in",
        "a click inside the dialog focuses its button"
    );

    // `close()` takes the dialog and its backdrop away and the page responds
    // to clicks again.
    page.eval("document.getElementById('d').close()");
    page.render();
    assert_eq!(page.eval("document.getElementById('d').open"), "false");
    assert!(
        page.is(180, 60, RED),
        "the closed dialog leaves the page visible: {:?}",
        page.rgb(180, 60)
    );
    assert!(page.is(350, 250, WHITE), "close() removes the backdrop");
    page.page.click_at(50.0, 25.0);
    page.render();
    assert_eq!(
        page.eval("document.activeElement.id"),
        "under",
        "the page takes clicks again once it closes"
    );
    assert!(
        page.is(50, 25, GREEN),
        "the focused button paints its :focus colour: {:?}",
        page.rgb(50, 25)
    );
}

#[test]
fn show_on_another_dialog_keeps_the_modal_one_in_the_top_layer() {
    let mut page = Page::new();
    page.eval("document.getElementById('d').showModal()");
    page.render();
    assert!(page.is(180, 60, WHITE), "the modal dialog covers the page");
    assert!(page.is(350, 250, BLUE), "its backdrop covers the page");

    // `show()` opens the second dialog in flow. The first one stays the modal
    // dialog: only a `close()` on it may take it out of the top layer.
    page.eval("document.getElementById('d2').show()");
    page.render();
    assert_eq!(page.eval("document.getElementById('d2').open"), "true");
    assert_eq!(
        page.eval("document.getElementById('d').open"),
        "true",
        "show() on another dialog must not close this one"
    );
    assert!(
        page.is(180, 60, WHITE),
        "the modal dialog stays in the top layer: {:?}",
        page.rgb(180, 60)
    );
    assert!(
        page.is(350, 250, BLUE),
        "its backdrop stays painted: {:?}",
        page.rgb(350, 250)
    );
    assert!(page.is(10, 10, BLUE), "the page stays covered");

    // Closing the second dialog leaves the first one alone as well.
    page.eval("document.getElementById('d2').close()");
    page.render();
    assert_eq!(page.eval("document.getElementById('d2').open"), "false");
    assert!(
        page.is(180, 60, WHITE),
        "the modal dialog survives the other one's close(): {:?}",
        page.rgb(180, 60)
    );
    assert!(page.is(350, 250, BLUE), "its backdrop survives too");

    // Its own `close()` is what brings the page back.
    page.eval("document.getElementById('d').close()");
    page.render();
    assert!(
        page.is(180, 60, RED),
        "closing the modal dialog reveals the page: {:?}",
        page.rgb(180, 60)
    );
    assert!(page.is(350, 250, WHITE), "and removes its backdrop");
}
