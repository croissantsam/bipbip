//! Why: the tiled path pays a copy in and a copy out per band, so a small frame
//! loses by using it. The switch has to be an area, and the area has to come
//! from a measurement on a real frame shape, not from an opinion.

use std::time::Instant;

use swiftforge_display::Rect;
use swiftforge_render::{
    paint_without_text, paint_without_text_parallel, render_without_text_scaled,
};

/// A page with a gradient, a rounded border and a shadow per cell.
fn scene(copies: usize) -> swiftforge_display::DisplayList {
    let mut html = String::from("<body style=\"margin:0;background:#f4f4f8\">");
    for _ in 0..copies {
        html.push_str(
            "<div style=\"display:inline-block;width:96px;height:72px;margin:6px;\
             background:linear-gradient(160deg,#ff3300,#0033ff);border:3px solid #22cc44;\
             border-radius:14px;box-shadow:0 4px 10px rgba(0,0,0,0.35)\"></div>",
        );
    }
    html.push_str("</body>");
    let doc = swiftforge_html::parse(&html);
    let sheet = swiftforge_css::parse_stylesheet("");
    let styles = swiftforge_css::cascade(&doc, &sheet);
    let root = swiftforge_layout::layout_document_in_viewport(&doc, &styles, 1280.0, 900.0);
    swiftforge_display::build_display_list(&root)
}

/// Median of `runs` timings of one paint over a damaged band.
fn median_ms(runs: usize, mut paint: impl FnMut()) -> f64 {
    let mut times = Vec::with_capacity(runs);
    for _ in 0..runs {
        let start = Instant::now();
        paint();
        times.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    times[runs / 2]
}

/// The table the switch constant comes from: a damaged band of each size, at 1x
/// and 2x, serial against 3, 7 and 9 workers.
#[test]
fn the_tile_switch_cost_is_measured() {
    let list = scene(60);
    for scale in [1.0f32, 2.0] {
        let (w, h) = ((1280.0 * scale) as usize, (900.0 * scale) as usize);
        let base = render_without_text_scaled(&list, w, h, scale);
        for (dw, dh) in [
            (42usize, 22usize),
            (120, 90),
            (160, 120),
            (200, 150),
            (240, 180),
            (300, 225),
            (400, 300),
            (800, 600),
            (1280, 900),
        ] {
            let (dw, dh) = (
                (dw as f32 * scale) as usize,
                (dh as f32 * scale) as usize,
            );
            let damage = Rect {
                x: 0.0,
                y: 100.0,
                width: dw as f32,
                height: dh as f32,
            };
            let mut canvas = base_canvas(&base, damage);
            let serial = median_ms(5, || paint_without_text(&mut canvas, &list));
            let mut line = format!(
                "area {dw}x{dh} scale {scale}: serial {serial:7.2} ms"
            );
            for workers in [3usize, 7, 9] {
                let mut tiled = base_canvas(&base, damage);
                let tiled_ms = median_ms(5, || {
                    paint_without_text_parallel(&mut tiled, &list, workers)
                });
                line.push_str(&format!(
                    " | {workers}w {tiled_ms:7.2} ms ({:+.0}%)",
                    (tiled_ms / serial - 1.0) * 100.0
                ));
            }
            println!("{line}");
        }
    }
}

/// The switch keeps the serial pixels at both ends of its range: a damaged strip
/// under the threshold, and a full frame over it.
#[test]
fn paint_tiles_keeps_the_serial_pixels_on_both_sides_of_the_switch() {
    let list = scene(30);
    for (w, h) in [(1280usize, 900usize), (640, 400)] {
        let strip = Rect {
            x: 0.0,
            y: 40.0,
            width: 42.0,
            height: 22.0,
        };
        for damage in [Some(strip), None] {
            let serial = render_without_text_scaled(&list, w, h, 1.0);
            let mut chosen = base_canvas(&serial, damage.unwrap_or(Rect {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 0.0,
            }));
            // `None` means the whole frame is a candidate: no damage set.
            chosen.damage = damage.map(swiftforge_render::RectSet::from);
            let mut plain = base_canvas(&serial, strip);
            plain.damage = damage.map(swiftforge_render::RectSet::from);
            let workers = swiftforge_render::paint_tiles(&mut chosen, &list);
            swiftforge_render::paint_without_text(&mut plain, &list);
            assert_eq!(chosen.pixels, plain.pixels, "{w}x{h} damage {damage:?}");
            let area = match damage {
                Some(d) => d.width * d.height,
                None => w as f32 * h as f32,
            };
            if area < swiftforge_render::TILED_MIN_AREA as f32 {
                assert_eq!(workers, 0, "a small area was tiled");
            } else {
                assert!(workers >= 2, "a large area stayed serial");
            }
        }
    }
}

/// A canvas holding the finished frame, with `damage` reset to the background
/// and confined to it: the state the page hands to a damaged repaint.
fn base_canvas(base: &swiftforge_render::Canvas, damage: Rect) -> swiftforge_render::Canvas {
    let mut canvas = render_without_text_scaled(&empty_list(), base.width, base.height, base.scale);
    canvas.pixels.copy_from_slice(&base.pixels);
    canvas.background = base.background;
    canvas.clear_rect(damage);
    canvas.set_damage(&[damage]);
    canvas
}

/// An empty list, only to size a canvas the same way the base frame was.
fn empty_list() -> swiftforge_display::DisplayList {
    let doc = swiftforge_html::parse("<body></body>");
    let sheet = swiftforge_css::parse_stylesheet("");
    let styles = swiftforge_css::cascade(&doc, &sheet);
    let root = swiftforge_layout::layout_document_in_viewport(&doc, &styles, 0.0, 0.0);
    swiftforge_display::build_display_list(&root)
}
