//! What the last frame damaged, and the verifier that checks it (ADR 0055 D2 and
//! D7).
//!
//! D2: the damage is a list of device-pixel rects, so two changes far apart cost
//! two small regions instead of the band between them. D7: the render crate
//! proves the verifier names a wrong rect; this proves the page runs it on a real
//! frame and finds no gap.

use swiftforge_page::{InteractivePage, Viewport};

#[test]
fn the_verifier_finds_no_gap_in_a_real_mutation_frame() {
    std::env::set_var("SF_VERIFY_DAMAGE", "1");
    let html = "<html><body style=\"margin:0\"><div id=\"a\" style=\"width:40px;\
                height:40px;background:#ff0000\"></div><div style=\"height:600px\"></div>\
                </body></html>";
    let mut page = InteractivePage::new(
        html,
        Viewport {
            width: 200.0,
            height: 200.0,
        },
    );
    page.render();
    let _ = page.run_script("document.getElementById('a').style.background = '#0000ff'");
    page.render();

    assert!(
        !page.last_damage().is_empty(),
        "the second frame is a diff, which is the path the verifier guards"
    );
    assert_eq!(
        page.last_damage_error(),
        None,
        "a correct patch leaves no pixel the full repaint would have painted"
    );
}

/// Two boxes on one page, a small one at the top and a small one 500 px lower.
fn two_boxes(viewport_height: f32) -> String {
    format!(
        "<html><body style=\"margin:0;background:#ffffff\">\
         <div id=\"a\" style=\"position:absolute;left:10px;top:10px;width:40px;\
         height:40px;background:#ff0000\"></div>\
         <div id=\"b\" style=\"position:absolute;left:10px;top:{}px;width:40px;\
         height:40px;background:#00ff00\"></div></body></html>",
        viewport_height - 80.0
    )
}

#[test]
fn the_same_display_list_pair_damages_the_same_rects_on_both_paths() {
    // Two paths answer damage in this code: a mutation narrows to regions, a
    // scroll moves every row and is a full frame to a host that patches. Both
    // must be measured on the canvas grid, not the CSS grid, or a 2x shell
    // patches the wrong bytes.
    let mut page = InteractivePage::new(
        &two_boxes(600.0),
        Viewport {
            width: 200.0,
            height: 200.0,
        },
    );
    page.set_device_scale(2.0);
    page.render();
    let _ = page.run_script("document.getElementById('a').style.background = '#0000ff'");
    page.render();
    let first = page.last_damage().to_vec();
    assert!(!first.is_empty(), "a colour change damages its box");
    let canvas = page.canvas().expect("a rendered frame");
    let (w, h) = (canvas.width as f32, canvas.height as f32);
    assert_eq!((w, h), (400.0, 400.0), "200 CSS px at 2x is 400 device px");
    for r in &first {
        assert!(
            r.x >= 0.0 && r.y >= 0.0 && r.x + r.width <= w && r.y + r.height <= h,
            "a damage rect outside the device canvas: {r:?} in {w}x{h}"
        );
    }

    // The same pair of display lists damages the same rects: the diff is a pure
    // function of the two lists, which is what lets the host trust a patch.
    let mut again = InteractivePage::new(
        &two_boxes(600.0),
        Viewport {
            width: 200.0,
            height: 200.0,
        },
    );
    again.set_device_scale(2.0);
    again.render();
    let _ = again.run_script("document.getElementById('a').style.background = '#0000ff'");
    again.render();
    assert_eq!(again.last_damage(), first.as_slice());

    // The scroll path: every row moved, so the host gets the whole surface and no
    // band. A band here would be a CSS-pixel rect the shell patches in place.
    page.scroll_to(40.0);
    assert!(page.last_frame_is_full(), "a scroll repaints the whole frame");
    assert!(
        page.last_damage().is_empty(),
        "a scroll reports no patchable region: got {:?}",
        page.last_damage()
    );
}

#[test]
fn a_caret_and_a_clock_two_screens_apart_damage_two_rects() {
    // The point of D2. One union rect would repaint the whole band between the
    // two boxes: 200x560 device pixels for 3200 pixels of real change. Two rects
    // keep the cost on the boxes, and the pixels in between are never touched.
    let mut page = InteractivePage::new(
        &two_boxes(600.0),
        Viewport {
            width: 200.0,
            height: 600.0,
        },
    );
    page.render();
    let _ = page.run_script(
        "document.getElementById('a').style.background = '#0000ff';\
         document.getElementById('b').style.background = '#ffff00';",
    );
    page.render();

    let damage = page.last_damage();
    assert_eq!(
        damage.len(),
        2,
        "two changes far apart are two rects, not one band: {damage:?}"
    );
    let (top, bottom) = {
        let mut sorted = damage.to_vec();
        sorted.sort_by(|a, b| a.y.partial_cmp(&b.y).expect("finite rects"));
        (sorted[0], sorted[1])
    };
    assert!(top.y < 60.0, "one rect stays on the top box: {top:?}");
    assert!(bottom.y > 480.0, "one rect stays on the bottom box: {bottom:?}");
    let covered: f32 = damage.iter().map(|r| r.width * r.height).sum();
    let canvas = page.canvas().expect("a rendered frame");
    let surface = (canvas.width * canvas.height) as f32;
    assert!(
        covered < surface * 0.05,
        "the two boxes cover {covered} of {surface} device pixels"
    );
}
