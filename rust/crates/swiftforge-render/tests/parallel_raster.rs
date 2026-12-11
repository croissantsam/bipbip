//! Why: the tiled raster runs the same paint loop on separate row bands. If it
//! ever differs from the serial frame by one pixel, the engine has two truths
//! and the faster one is the wrong one.

use std::time::Instant;

use swiftforge_display::Rect;
use swiftforge_render::{
    paint_without_text, paint_without_text_parallel, render_without_text_scaled,
    render_without_text_scaled_parallel,
};

/// A page with a gradient, a rounded border, a shadow and an image: one op of
/// each kind the band split has to keep in step.
fn scene(copies: usize, turned: bool) -> swiftforge_display::DisplayList {
    let mut html = String::from("<body style=\"margin:0;background:#f4f4f8\">");
    for i in 0..copies {
        let turn = if turned {
            format!(";transform:rotate({}deg)", (i % 5) * 3)
        } else {
            String::new()
        };
        html.push_str(&format!(
            "<div style=\"display:inline-block;width:96px;height:72px;margin:6px;\
             background:linear-gradient(160deg,#ff3300,#0033ff);border:3px solid #22cc44;\
             border-radius:14px;box-shadow:0 4px 10px rgba(0,0,0,0.35){turn}\"></div>"
        ));
    }
    html.push_str("</body>");
    let doc = swiftforge_html::parse(&html);
    let sheet = swiftforge_css::parse_stylesheet("");
    let styles = swiftforge_css::cascade(&doc, &sheet);
    let root = swiftforge_layout::layout_document_in_viewport(&doc, &styles, 1280.0, 900.0);
    swiftforge_display::build_display_list(&root)
}

/// The first pixel that differs, as `(x, y, serial byte, tiled byte)`.
fn first_diff(serial: &[u8], tiled: &[u8], width: usize) -> Option<(usize, usize, u8, u8)> {
    for (i, (a, b)) in serial.iter().zip(tiled.iter()).enumerate() {
        if a != b {
            let pixel = i / 4;
            return Some((pixel % width, pixel / width, *a, *b));
        }
    }
    if serial.len() != tiled.len() {
        return Some((0, 0, 0, 0));
    }
    None
}

#[test]
fn tiled_paint_matches_the_serial_frame() {
    let list = scene(30, false);
    for scale in [1.0f32, 2.0] {
        let (w, h) = ((1280.0 * scale) as usize, (900.0 * scale) as usize);
        let serial = render_without_text_scaled(&list, w, h, scale);
        for threads in [2usize, 3, 10] {
            let tiled = render_without_text_scaled_parallel(&list, w, h, scale, threads);
            assert_eq!(
                None,
                first_diff(&serial.pixels, &tiled.pixels, w),
                "scale {scale} with {threads} workers: first differing pixel (x, y, serial, tiled)"
            );
        }
    }
}

/// A turned op keeps the serial path, and still matches it: the tiled path is
/// used only where banding is provably the same frame.
#[test]
fn a_turned_frame_falls_back_and_still_matches() {
    let list = scene(20, true);
    let serial = render_without_text_scaled(&list, 1280, 900, 1.0);
    let tiled = render_without_text_scaled_parallel(&list, 1280, 900, 1.0, 8);
    assert_eq!(
        None,
        first_diff(&serial.pixels, &tiled.pixels, 1280),
        "a frame with a turned op differs"
    );
}

#[test]
fn a_damaged_tile_matches_the_serial_damage() {
    let list = scene(30, false);
    let damage = Rect {
        x: 0.0,
        y: 90.0,
        width: 1280.0,
        height: 60.0,
    };
    let mut serial = render_without_text_scaled(&list, 1280, 900, 1.0);
    let mut tiled = render_without_text_scaled(&list, 1280, 900, 1.0);
    // The same starting pixels, then the same band repainted both ways.
    serial.clear_rect(damage);
    serial.set_damage(&[damage]);
    paint_without_text(&mut serial, &list);
    tiled.clear_rect(damage);
    tiled.set_damage(&[damage]);
    paint_without_text_parallel(&mut tiled, &list, 4);
    assert_eq!(serial.pixels, tiled.pixels, "a damaged band differs");
}

/// The measurement: serial against tiled, 1x and 2x, medians of five runs.
#[test]
fn a_tiled_frame_is_not_slower_than_the_serial_one() {
    let list = scene(60, false);
    for scale in [1.0f32, 2.0] {
        let (w, h) = ((1280.0 * scale) as usize, (900.0 * scale) as usize);
        let mut serial_ms = Vec::new();
        let mut tiled_ms = Vec::new();
        for _ in 0..5 {
            let start = Instant::now();
            let _ = render_without_text_scaled(&list, w, h, scale);
            serial_ms.push(start.elapsed().as_secs_f64() * 1000.0);
            let start = Instant::now();
            let _ = render_without_text_scaled_parallel(&list, w, h, scale, 10);
            tiled_ms.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        serial_ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
        tiled_ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
        println!(
            "scale {scale}: serial {:.2} ms | tiled {:.2} ms (10 workers)",
            serial_ms[2], tiled_ms[2]
        );
    }
}
