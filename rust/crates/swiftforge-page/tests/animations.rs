#![cfg(target_os = "macos")]
//! Web Animations: `element.animate()` moves a box, and the value it reaches at
//! the end of its duration is what paints.
//!
//! Why: the value has to come from the page's own animation, through the same
//! cascade and layout every other style takes, and it has to be there at the
//! instant the duration ends, not before. The clock is pinned, so the test
//! states the instants it renders instead of waiting for real time.

use swiftforge_css::set_anim_time_override;
use swiftforge_page::{InteractivePage, Viewport};

/// A red box 10 px wide, the width the animation moves to 100 px.
const PAGE: &str = "<html><body style='margin:0'>\
<div id='box' style='position:absolute;left:0;top:0;width:10px;height:40px;background:#ff0000'></div>\
</body></html>";

const RED: (u8, u8, u8) = (255, 0, 0);
const WHITE: (u8, u8, u8) = (255, 255, 255);

struct Page {
    page: InteractivePage,
}

impl Page {
    fn new() -> Page {
        set_anim_time_override(Some(0.0));
        let mut page = InteractivePage::new(
            PAGE,
            Viewport {
                width: 200.0,
                height: 200.0,
            },
        );
        page.render();
        Page { page }
    }

    fn at(&mut self, ms: f32) {
        set_anim_time_override(Some(ms));
        self.page.render();
    }

    fn rgb(&self, x: usize, y: usize) -> (u8, u8, u8) {
        let canvas = self.page.canvas().expect("canvas");
        let i = (y * canvas.width as usize + x) * 4;
        (canvas.pixels[i], canvas.pixels[i + 1], canvas.pixels[i + 2])
    }

    fn eval(&mut self, src: &str) -> String {
        self.page.eval_for_test(src)
    }
}

/// The box paints red at `x` when its animated width covers that column.
fn covers(page: &Page, x: usize) -> bool {
    page.rgb(x, 20) == RED
}

#[test]
fn an_animation_reaches_its_end_value_after_its_duration() {
    let mut page = Page::new();
    assert!(!covers(&page, 50), "the box starts at its own 10 px width");
    assert_eq!(page.eval("document.getElementById('box').getAnimations().length"), "0");

    // 10 px to 100 px over 100 ms, holding the end value afterwards.
    page.eval(
        "window.a = document.getElementById('box').animate(\
         [{ width: '10px' }, { width: '100px' }],\
         { duration: 100, fill: 'forwards' })",
    );
    page.at(0.0);
    assert!(!covers(&page, 50), "an animation just started is still at its first keyframe: {:?}", page.rgb(50, 20));

    // Halfway: 55 px, so column 50 is covered and column 80 is not.
    page.at(50.0);
    assert!(covers(&page, 50), "the animation moved the width: {:?}", page.rgb(50, 20));
    assert!(!covers(&page, 80), "and not further than halfway: {:?}", page.rgb(80, 20));

    // After the duration: the end value, 100 px, and it stays.
    page.at(150.0);
    assert!(
        covers(&page, 95),
        "the end value paints after the duration: {:?}",
        page.rgb(95, 20)
    );
    assert!(!covers(&page, 150), "the end value is 100 px, no more");

    // The page sees the animation it started, and it reports its end state.
    assert_eq!(page.eval("document.getElementById('box').getAnimations().length"), "1");
    assert_eq!(page.eval("window.a.playState"), "finished");
    assert_eq!(page.eval("document.getAnimations().length"), "1");

    // `cancel()` gives the box its own width back.
    page.eval("window.a.cancel()");
    page.at(150.0);
    assert!(!covers(&page, 50), "a canceled animation paints nothing: {:?}", page.rgb(50, 20));
    assert_eq!(page.eval("document.getAnimations().length"), "0");

    set_anim_time_override(None);
}
