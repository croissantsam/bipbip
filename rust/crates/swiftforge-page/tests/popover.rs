#![cfg(target_os = "macos")]
//! Popovers: a `popovertarget` control opens a popover above its anchor, the
//! popover paints over the page, and `Escape` or a click outside closes it.
//!
//! Why: a popover must win over the page's own stacking (`z-index: 10` on the
//! box under it), must not dim the page (it has no `::backdrop`), and must
//! dismiss the way a browser's does. All three are read from the real paint,
//! the real click path and the real key path, not from the DOM alone.

use swiftforge_page::{InteractivePage, Viewport};

/// A red page box at `z-index: 10`, an anchor button that names the popover
/// with `popovertarget`, and the popover itself, pinned over that anchor. The
/// popover is hidden until it opens: the UA default paints nothing.
const PAGE: &str = "<html><body style='margin:0'>\
<div style='position:absolute;left:0;top:0;width:200px;height:100px;background:#ff0000;z-index:10'></div>\
<button id='open' popovertarget='p' style='position:absolute;left:10px;top:10px;width:80px;height:40px;border:0;background:transparent;z-index:20'>menu</button>\
<div id='p' popover style='position:absolute;left:10px;top:5px;width:80px;height:40px;background:#00ff00'></div>\
<dialog id='d' style='position:fixed;left:150px;top:20px;width:100px;height:80px;background:#ffffff;border:0;padding:0;margin:0'></dialog>\
<style>dialog::backdrop { background-color: rgb(0, 0, 255) }</style>\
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

    fn is_open(&mut self) -> bool {
        self.eval("document.getElementById('p').matches(':popover-open')") == "true"
    }
}

const RED: (u8, u8, u8) = (255, 0, 0);
const GREEN: (u8, u8, u8) = (0, 255, 0);
const WHITE: (u8, u8, u8) = (255, 255, 255);
const BLUE: (u8, u8, u8) = (0, 0, 255);

#[test]
fn a_popover_opens_above_its_anchor_and_closes_on_escape() {
    let mut page = Page::new();

    // Closed: the popover paints nothing, so the red page shows where it will
    // land, and nothing is `:popover-open`.
    assert!(!page.is_open(), "a popover starts closed");
    assert!(page.is(50, 25, RED), "a closed popover paints nothing: {:?}", page.rgb(50, 25));

    // A click on the control opens the popover it names.
    page.page.click_at(50.0, 25.0);
    page.render();
    assert!(page.is_open(), "a popovertarget click opens the popover");
    // It paints above its anchor and above the box with a higher z-index: the
    // top layer wins over every stacking context on the page.
    assert!(
        page.is(50, 25, GREEN),
        "the popover paints over its anchor and the z-index: 10 box: {:?}",
        page.rgb(50, 25)
    );
    // It has no backdrop, so the rest of the page keeps its own colours.
    assert!(
        page.is(150, 60, RED),
        "a popover does not dim the page: {:?}",
        page.rgb(150, 60)
    );

    // `Escape` closes it and the page keeps the key.
    assert!(page.page.key("Escape"), "Escape is consumed by the popover");
    page.render();
    assert!(!page.is_open(), "Escape closes the open popover");
    assert!(page.is(50, 25, RED), "the page is visible again: {:?}", page.rgb(50, 25));

    // A click outside closes it too ("light dismiss").
    page.page.click_at(50.0, 25.0);
    page.render();
    assert!(page.is(50, 25, GREEN), "the control opens it again");
    page.page.click_at(300.0, 250.0);
    page.render();
    assert!(!page.is_open(), "a click outside closes the popover");
    assert!(page.is(50, 25, RED), "and the popover stops painting");

    // The script API opens and closes it the same way, and a click inside the
    // open popover leaves it alone.
    page.eval("document.getElementById('p').showPopover()");
    page.render();
    assert!(page.is(50, 25, GREEN), "showPopover() lifts it into the top layer");
    page.page.click_at(60.0, 20.0);
    page.render();
    assert!(page.is_open(), "a click inside the popover keeps it open");
    page.eval("document.getElementById('p').hidePopover()");
    page.render();
    assert!(!page.is_open(), "hidePopover() closes it");
    assert!(page.is(50, 25, RED), "the page takes over again: {:?}", page.rgb(50, 25));
}

#[test]
fn popover_target_action_popover_property_and_toggle_events() {
    let mut page = Page::new();

    // `popover` reflects the attribute: absent answers null, an empty value the
    // `auto` keyword, and a write updates the attribute.
    assert_eq!(
        page.eval("String(document.getElementById('d').popover)"),
        "null"
    );
    assert_eq!(page.eval("document.getElementById('p').popover"), "auto");
    assert_eq!(
        page.eval(
            "(document.getElementById('p').popover = 'manual',\
             document.getElementById('p').getAttribute('popover'))"
        ),
        "manual"
    );
    assert_eq!(page.eval("document.getElementById('p').popover"), "manual");

    // `beforetoggle` runs before the change and `toggle` after it; both carry
    // the two states.
    page.eval(
        "window.log = [];\
         var p = document.getElementById('p');\
         p.addEventListener('beforetoggle', function (e) { window.log.push('before:' + e.oldState + '>' + e.newState); });\
         p.addEventListener('toggle', function (e) { window.log.push('toggle:' + e.oldState + '>' + e.newState); });\
         p.showPopover()",
    );
    page.render();
    assert!(page.is_open(), "showPopover() opens it");
    assert_eq!(
        page.eval("window.log.join(',')"),
        "before:closed>open,toggle:closed>open"
    );

    page.eval("document.getElementById('p').hidePopover()");
    page.render();
    assert!(!page.is_open(), "hidePopover() closes it");
    assert_eq!(
        page.eval("window.log.join(',')"),
        "before:closed>open,toggle:closed>open,before:open>closed,toggle:open>closed"
    );

    // A canceled `beforetoggle` leaves the popover where it was and fires no
    // `toggle`.
    page.eval(
        "window.cancel = function (e) { e.preventDefault(); };\
         document.getElementById('p').addEventListener('beforetoggle', window.cancel);\
         window.log = [];\
         document.getElementById('p').showPopover()",
    );
    page.render();
    assert!(!page.is_open(), "a canceled beforetoggle keeps it closed");
    assert_eq!(page.eval("window.log.join(',')"), "before:closed>open");
    page.eval(
        "document.getElementById('p').removeEventListener('beforetoggle', window.cancel);\
         window.log = []",
    );

    // `popovertargetaction` picks what the click does. A point below the
    // popover but inside the control reaches the control while it is open.
    page.eval("document.getElementById('open').setAttribute('popovertargetaction', 'show')");
    page.page.click_at(50.0, 48.0);
    page.render();
    assert!(page.is_open(), "action=show opens it");
    page.page.click_at(50.0, 48.0);
    page.render();
    assert!(page.is_open(), "action=show leaves an open popover open");
    assert_eq!(
        page.eval("window.log.join(',')"),
        "before:closed>open,toggle:closed>open"
    );

    page.eval("document.getElementById('open').setAttribute('popovertargetaction', 'hide')");
    page.page.click_at(50.0, 48.0);
    page.render();
    assert!(!page.is_open(), "action=hide closes it");
    page.page.click_at(50.0, 48.0);
    page.render();
    assert!(!page.is_open(), "action=hide leaves a closed popover closed");
    assert_eq!(
        page.eval("window.log.join(',')"),
        "before:closed>open,toggle:closed>open,before:open>closed,toggle:open>closed"
    );
}

#[test]
fn a_modal_dialog_stays_above_an_open_popover() {
    let mut page = Page::new();

    // The popover opens first, then the dialog becomes modal.
    page.eval("document.getElementById('p').showPopover()");
    page.render();
    assert!(page.is(50, 25, GREEN), "the popover is above the page");
    page.eval("document.getElementById('d').showModal()");
    page.render();
    assert!(
        page.is(150, 60, WHITE),
        "the dialog covers the page: {:?}",
        page.rgb(150, 60)
    );
    assert!(
        page.is(350, 250, BLUE),
        "its backdrop covers the page: {:?}",
        page.rgb(350, 250)
    );
    assert!(
        page.is(50, 25, BLUE),
        "the open popover stays under the dialog's backdrop: {:?}",
        page.rgb(50, 25)
    );
    assert!(page.is_open(), "the popover is still open");

    // The dialog keeps the top layer even when the popover opens after it.
    page.eval("document.getElementById('p').hidePopover()");
    page.eval("document.getElementById('p').showPopover()");
    page.render();
    assert!(
        page.is(150, 60, WHITE),
        "the dialog stays above the newer popover: {:?}",
        page.rgb(150, 60)
    );
    assert!(
        page.is(50, 25, BLUE),
        "the newer popover is under the backdrop too: {:?}",
        page.rgb(50, 25)
    );

    // Closing the dialog brings the still-open popover forward.
    page.eval("document.getElementById('d').close()");
    page.render();
    assert!(
        page.is(50, 25, GREEN),
        "the popover comes forward once the dialog closes: {:?}",
        page.rgb(50, 25)
    );
    assert!(
        page.is(150, 60, RED),
        "the page is back: {:?}",
        page.rgb(150, 60)
    );
}
