//! What one scroll frame costs on painted pages with anchored boxes.
//!
//! Why: `InteractivePage::redraw` can build a scroll frame two ways — shift the
//! previous pixels and repaint the revealed strip, or repaint the whole canvas.
//! A page with a `position: fixed` or `position: sticky` box used to take the
//! second way on every step, because those boxes must not move with the copy.
//! This test prints what the engine did on each frame (`last_frame_is_full`,
//! the regions it repainted, the ops whose bounds overlapped them) and the
//! median frame time, so a dated before/after run can be taken on the same
//! workload.
//!
//! Two pages, at 1x and 2x: a cheap striped document (solid fills and text) and
//! a paint-heavy card grid (gradient, rounded corner, border and shadow on
//! every card). The cheap page shows whether the copy itself costs more than a
//! repaint; the heavy one shows what the repaint saved.
//!
//! It measures fixtures on the developer machine, not a site and not a browser
//! benchmark: **no Speedometer figure comes from this file.**
//!
//! ```sh
//! cargo test -p swiftforge-bench --release --test scroll_frame -- --nocapture
//! ```

use swiftforge_page::{InteractivePage, Viewport};

const STEPS: usize = 10;
const STEP_PX: f32 = 30.0;
const VIEWPORT_W: f32 = 800.0;
const VIEWPORT_H: f32 = 600.0;

/// The anchored boxes every scenario carries: a sticky header and a fixed box.
const ANCHORED: &str = "\
<div style=\"position:sticky;top:0;height:40px;background:#333\"></div>\
<div style=\"position:fixed;right:8px;bottom:8px;width:120px;height:40px;background:#ff0000\"></div>";

/// A document longer than the viewport, painted op by op: rows with a border
/// and text. Every op is a solid fill, so a repaint of the whole canvas is the
/// cheapest thing a scroll frame can do here.
fn cheap_page() -> String {
    let mut html = String::from(
        "<body style=\"margin:0;background:#f5f5f7;font:14px sans-serif\">",
    );
    html.push_str(ANCHORED);
    for i in 0..60 {
        html.push_str(&format!(
            "<div style=\"height:36px;background:#{:02x}{:02x}{:02x};border-bottom:1px solid #101010\">\
             row {i}</div>",
            (i * 17) % 200 + 40,
            (i * 41) % 200 + 40,
            (i * 73) % 200 + 40
        ));
    }
    html.push_str("</body>");
    html
}

/// The card grid `raster_scale` measures, plus the same anchored boxes: every
/// card paints a gradient, a rounded border and a shadow, so a full repaint has
/// real work to do.
fn heavy_page(cards: usize) -> String {
    let mut html = String::from("<body style=\"margin:0;background:#f5f5f7\">");
    html.push_str(ANCHORED);
    for i in 0..cards {
        let c1 = format!("{:02x}{:02x}ff", (i * 37) % 200 + 30, (i * 91) % 200 + 30);
        let c2 = format!("ff{:02x}{:02x}", (i * 53) % 200 + 30, (i * 17) % 200 + 30);
        html.push_str(&format!(
            "<div style=\"display:block;width:180px;height:150px;margin:12px auto;\
             background:linear-gradient(160deg,#{c1},#{c2});border:1px solid #d0d0d5;\
             border-radius:12px;box-shadow:0 2px 6px rgba(0,0,0,0.18)\">card {i}</div>"
        ));
    }
    html.push_str("</body>");
    html
}

fn page(html: &str, scale: f32) -> InteractivePage {
    let mut page = InteractivePage::new(
        html,
        Viewport {
            width: VIEWPORT_W,
            height: VIEWPORT_H,
        },
    );
    page.set_device_scale(scale);
    page.render();
    page
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).expect("no NaN"));
    let mid = v.len() / 2;
    if v.len() % 2 == 0 {
        (v[mid - 1] + v[mid]) / 2.0
    } else {
        v[mid]
    }
}

/// Scroll `page` in ten steps, three rounds, and print what one step cost.
///
/// Rounds, not one pass: another build on the machine moves a single median by
/// tens of percent, so the report gives every round and the lowest one.
fn measure(name: &str, mut page: InteractivePage) {
    let mut rounds = Vec::new();
    for _ in 0..3 {
        rounds.push(measure_round(name, &mut page));
    }
    let best = rounds.iter().cloned().fold(f64::INFINITY, f64::min);
    println!("{name}: rounds {rounds:?}, best {best:.3} ms");
    // Rewind so the next round starts at the top.
    page.scroll_to(0.0);
}

fn measure_round(name: &str, page: &mut InteractivePage) -> f64 {
    assert!(
        page.content_height() > VIEWPORT_H + STEPS as f32 * STEP_PX,
        "{name}: the fixture must scroll further than the measured steps"
    );
    let total = page.display_items();
    page.scroll_to(0.0);
    let mut times = Vec::new();
    let mut full = 0;
    let mut painted_delta = Vec::new();
    let mut region_counts = Vec::new();
    for step in 1..=STEPS {
        let started = std::time::Instant::now();
        page.scroll_to(step as f32 * STEP_PX);
        times.push(started.elapsed().as_secs_f64() * 1000.0);
        if page.last_frame_is_full() {
            full += 1;
        }
        // `None` means the engine did not report a repainted region: a full
        // repaint, so every op painted.
        match page.last_scroll_paint() {
            Some((painted, regions)) => {
                painted_delta.push(painted);
                region_counts.push(regions.len());
            }
            None => {
                painted_delta.push(total);
                region_counts.push(0);
            }
        }
    }
    println!(
        "{name}: median {:.3} ms, {full} full / {} damaged, ops {total}, \
         ops painted per step {painted_delta:?}, regions {region_counts:?}",
        median(times.clone()),
        STEPS - full,
    );
    let _ = name;
    median(times)
}

#[test]
fn a_scroll_frame_with_anchored_layers_at_1x() {
    measure("cheap 1x", page(&cheap_page(), 1.0));
    measure("heavy 1x", page(&heavy_page(40), 1.0));
    measure("dense 1x", page(&heavy_page(400), 1.0));
}

#[test]
fn a_scroll_frame_with_anchored_layers_at_2x() {
    measure("cheap 2x", page(&cheap_page(), 2.0));
    measure("heavy 2x", page(&heavy_page(40), 2.0));
    measure("dense 2x", page(&heavy_page(400), 2.0));
}
