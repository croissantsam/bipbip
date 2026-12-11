//! The damage verifier (ADR 0055, D7) and the rasterizer's rect set (D4).
//!
//! A short damage rect paints a stale rectangle that nothing else notices: the
//! frame looks right until the stale pixels are looked at. The verifier has to
//! name the region that disagrees, or it protects nothing.
//!
//! A damage *list* has its own trap. If the rasterizer paints the union of the
//! rects, two changes far apart repaint the band between them: the frame still
//! looks right, and the work is the cost the list exists to remove.

use swiftforge_display::{DisplayList, Rect};
use swiftforge_render::{first_mismatch, Canvas, render_without_text};

#[test]
fn the_verifier_names_the_rect_that_disagrees() {
    let mut patched = Canvas::new_scaled(40, 30, 1.0);
    let full = Canvas::new_scaled(40, 30, 1.0);
    assert!(
        first_mismatch(&patched, &full).is_none(),
        "two frames of the same blank page agree"
    );

    // A patch that repainted a 3x2 block and stopped, while the frame whole
    // would have painted it larger.
    for y in 7..9 {
        for x in 10..13 {
            let at = (y * 40 + x) * 4;
            patched.pixels[at..at + 4].copy_from_slice(&[255, 0, 0, 255]);
        }
    }
    let rect = first_mismatch(&patched, &full).expect("the stale block is named");
    assert_eq!(
        (rect.x, rect.y, rect.width, rect.height),
        (10.0, 7.0, 3.0, 2.0),
        "the rect is the pixels that disagree, not the frame"
    );

    // A frame of another size has no correct pixel at all.
    let other = Canvas::new_scaled(20, 30, 1.0);
    let whole = first_mismatch(&other, &full).expect("a size change disagrees");
    assert_eq!((whole.x, whole.y, whole.width, whole.height), (0.0, 0.0, 40.0, 30.0));
}

/// A verifier that could run in a release build would make every frame cost a
/// full comparison in production. The knob is debug-only (ADR 0055, D7).
#[test]
fn the_verifier_never_asks_for_itself_in_a_release_build() {
    if cfg!(debug_assertions) {
        return;
    }
    assert!(!swiftforge_render::verify_requested());
}

/// A page body laid out at 400x300, ready to render.
fn page(body: &str) -> DisplayList {
    let html = format!("<body style=\"margin:0;background:#ffffff\">{body}</body>");
    let doc = swiftforge_html::parse(&html);
    let sheet = swiftforge_css::parse_stylesheet("");
    let styles = swiftforge_css::cascade(&doc, &sheet);
    let root = swiftforge_layout::layout_document_in_viewport(&doc, &styles, 400.0, 300.0);
    swiftforge_display::build_display_list(&root)
}

fn pixel(canvas: &Canvas, x: usize, y: usize) -> [u8; 4] {
    let at = (y * canvas.width + x) * 4;
    [canvas.pixels[at], canvas.pixels[at + 1], canvas.pixels[at + 2], canvas.pixels[at + 3]]
}

/// A mutation frame is built over the previous one: the two rects are reset to
/// the background, then the list is painted through the damage set. Byte for
/// byte it must equal the frame painted whole, or the list is wrong.
///
/// The second change sits inside an `overflow: hidden` box, so the reset, the
/// clip and the damage all have to agree on the same pixels.
#[test]
fn damaged_rects_paint_the_same_pixels_as_a_full_repaint() {
    let before = page(
        "<div style=\"position:absolute;left:20px;top:20px;width:40px;height:40px;\
         background:#ff0000\"></div>\
         <div style=\"position:absolute;left:20px;top:160px;width:60px;height:40px;\
         overflow:hidden\"><div style=\"width:200px;height:200px;background:#00ff00\"></div></div>",
    );
    let after = page(
        "<div style=\"position:absolute;left:20px;top:20px;width:40px;height:40px;\
         background:#0000ff\"></div>\
         <div style=\"position:absolute;left:20px;top:160px;width:60px;height:40px;\
         overflow:hidden\"><div style=\"width:200px;height:200px;background:#ffcc00\"></div></div>",
    );
    let (w, h) = (400, 300);
    let far = Rect {
        x: 20.0,
        y: 20.0,
        width: 40.0,
        height: 40.0,
    };
    let clipped = Rect {
        x: 20.0,
        y: 160.0,
        width: 60.0,
        height: 40.0,
    };

    let mut patched = render_without_text(&before, w, h);
    patched.set_damage(&[far, clipped]);
    for rect in [far, clipped] {
        patched.clear_rect(rect);
    }
    swiftforge_render::paint_without_text(&mut patched, &after);

    let full = render_without_text(&after, w, h);
    let mismatch = first_mismatch(&patched, &full);
    assert!(
        mismatch.is_none(),
        "a patched frame must equal a full repaint, disagrees at {mismatch:?}"
    );
}

/// The union trap: one op covers both damage rects and the band between them.
/// The gap did not change, so the rasterizer must not touch it — a union would
/// repaint the gradient there and hide the marker.
///
/// The marker pixel stands in for any pixel the damage says did not change and
/// a wrong window would overwrite.
#[test]
fn an_op_spanning_two_damage_rects_leaves_the_gap_alone() {
    let shelf = |box_color: &str| {
        format!(
            "<div style=\"position:absolute;left:0;top:0;width:400px;height:300px;\
             background:linear-gradient(90deg,#102030,#f0e0d0)\"></div>\
             <div style=\"position:absolute;left:40px;top:40px;width:40px;height:40px;\
             background:{box_color}\"></div>\
             <div style=\"position:absolute;left:240px;top:200px;width:40px;height:40px;\
             background:{box_color}\"></div>"
        )
    };
    let before = page(&shelf("#ff0000"));
    let after = page(&shelf("#0000ff"));
    let (w, h) = (400, 300);
    let left = Rect {
        x: 40.0,
        y: 40.0,
        width: 40.0,
        height: 40.0,
    };
    let right = Rect {
        x: 240.0,
        y: 200.0,
        width: 40.0,
        height: 40.0,
    };

    let mut patched = render_without_text(&before, w, h);
    patched.set_damage(&[left, right]);
    for rect in [left, right] {
        patched.clear_rect(rect);
    }
    // A pixel in the gap, outside both rects, painted by the gradient op that
    // spans them.
    let (gap_x, gap_y) = (160usize, 120usize);
    let marker = [1u8, 2, 3, 255];
    let at = (gap_y * w + gap_x) * 4;
    patched.pixels[at..at + 4].copy_from_slice(&marker);

    swiftforge_render::paint_without_text(&mut patched, &after);

    assert_eq!(
        pixel(&patched, gap_x, gap_y),
        marker,
        "the gap between two damage rects is not painted, even by an op that spans them"
    );

    // The two rects themselves must carry the pixels of a full repaint. The
    // marker is put back to what the full frame holds first, so the comparison
    // is about the rects and not about the probe.
    let full = render_without_text(&after, w, h);
    patched.pixels[at..at + 4].copy_from_slice(&full.pixels[at..at + 4]);
    let mismatch = first_mismatch(&patched, &full);
    assert!(
        mismatch.is_none(),
        "the two damaged rects match a full repaint, disagrees at {mismatch:?}"
    );
}
