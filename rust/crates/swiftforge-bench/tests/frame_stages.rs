//! What a full frame costs, stage by stage — the test prints the medians.
//!
//! `InteractivePage::render` recomputes styles, layout, the display list and the
//! pixels, and `last_frame_stages()` returns what each of those took. No log line
//! and no parsing: the page keeps the four numbers and the test medians them.
//!
//! Each measured frame toggles the background of one small box, so the frame is
//! a real mutation frame (a DOM change that has to repaint) rather than the
//! "nothing changed" path, which now costs no rasterisation at all. After the
//! ten frames the test repaints the same document from an empty canvas and
//! compares the pixels: a damaged frame has to be identical to a full one.
//!
//! ```sh
//! cargo test -p swiftforge-bench --release --test frame_stages -- --nocapture
//! ```

use swiftforge_page::{FrameStages, InteractivePage, Viewport};

const GOOGLE_HTML: &str = include_str!("google_home.html");
const FRAMES: usize = 10;

/// Add a small block once, then flip its colour: a local change that still has
/// to repaint, without touching layout outside its own box.
const TICK: &str = "\
var d = document.getElementById('sf-tick');\
if (!d) {\
  d = document.createElement('div');\
  d.id = 'sf-tick';\
  d.setAttribute('style', 'display:block;width:40px;height:20px;background:#ff0000');\
  document.body.appendChild(d);\
}\
window.__tick = !window.__tick;\
d.setAttribute('style', window.__tick\
  ? 'display:block;width:40px;height:20px;background:#ff0000'\
  : 'display:block;width:40px;height:20px;background:#0000ff');\
'ok'";

/// The real Google home page (287 KB of markup), inline scripts off.
fn google_page() -> InteractivePage {
    let mut page = InteractivePage::new(
        GOOGLE_HTML,
        Viewport {
            width: 1024.0,
            height: 768.0,
        },
    );
    page.set_step_budget(150_000);
    page.set_pump_budget(1000);
    page.set_max_nodes(200_000);
    page
}

/// The paint-heavy card grid `raster_scale` measures: gradient, border, rounded
/// corners and a shadow on every card, at a density that covers the viewport.
fn cards_page(cards: usize) -> InteractivePage {
    let mut html = String::from("<body style=\"margin:0;background:#f5f5f7\">");
    for i in 0..cards {
        let c1 = format!("{:02x}{:02x}ff", (i * 37) % 200 + 30, (i * 91) % 200 + 30);
        let c2 = format!("ff{:02x}{:02x}", (i * 53) % 200 + 30, (i * 17) % 200 + 30);
        html.push_str(&format!(
            "<div style=\"display:inline-block;width:118px;height:150px;margin:4px;\
             background:linear-gradient(160deg,#{c1},#{c2});border:1px solid #d0d0d5;\
             border-radius:12px;box-shadow:0 2px 6px rgba(0,0,0,0.18)\"></div>"
        ));
    }
    html.push_str("</body>");
    InteractivePage::new(
        &html,
        Viewport {
            width: 1280.0,
            height: 900.0,
        },
    )
}

/// A damaged frame must be pixel-identical to the same document painted from an
/// empty canvas. The resize is how the test forces the full path: one pixel
/// wider invalidates the previous canvas, and coming back re-lays out the same
/// document at the same size.
fn damaged_equals_full(page: &mut InteractivePage, label: &str) {
    page.run_script(TICK).expect("toggle the tick box");
    let _ = page.render();
    let damaged = page.canvas().expect("a damaged frame").pixels.clone();
    let viewport = page.viewport();
    page.set_viewport(Viewport {
        width: viewport.width + 1.0,
        height: viewport.height,
    });
    let _ = page.render();
    page.set_viewport(viewport);
    let _ = page.render();
    let full = page.canvas().expect("a full frame");
    assert_eq!(
        damaged.len(),
        full.pixels.len(),
        "{label}: the two frames must have the same size"
    );
    assert!(
        damaged == full.pixels,
        "{label}: a damaged frame repainted only the region it thought changed"
    );
}

fn measure(mut page: InteractivePage, label: &str, scale: f32) {
    page.set_device_scale(scale);
    // Warm-up: the stylesheet cache and the image cache are cold on frame one.
    let _ = page.render();
    page.run_script(TICK).expect("the tick box");
    let _ = page.render();
    let mut before = page.display_list().cloned().expect("a display list");
    let mut stages: Vec<FrameStages> = Vec::with_capacity(FRAMES);
    let mut changed = 0;
    for _ in 0..FRAMES {
        page.run_script(TICK).expect("toggle the tick box");
        let _ = page.render();
        let now = page.display_list().cloned().expect("a display list");
        if now.items != before.items {
            changed += 1;
        }
        before = now;
        stages.push(page.last_frame_stages());
    }
    assert_eq!(
        changed, FRAMES,
        "{label}: every frame must change the display list, or the numbers measure nothing"
    );
    let median = |f: fn(&FrameStages) -> f64| {
        let mut values: Vec<f64> = stages.iter().map(f).collect();
        values.sort_by(|a, b| a.partial_cmp(b).expect("finite timings"));
        values[values.len() / 2]
    };
    let cascade = median(|s| s.cascade);
    let layout = median(|s| s.layout);
    let display = median(|s| s.display);
    let raster = median(|s| s.raster);
    let total = cascade + layout + display + raster;
    assert!(total > 0.0, "{label}: the stage marks must measure something");
    println!(
        "{label:12} n={FRAMES} cascade {cascade:6.2} ms ({:3.0}%) | layout {layout:5.2} ms ({:3.0}%) | \
         display {display:5.2} ms ({:3.0}%) | raster {raster:6.2} ms ({:3.0}%) | total {total:6.2} ms",
        100.0 * cascade / total,
        100.0 * layout / total,
        100.0 * display / total,
        100.0 * raster / total,
    );
    damaged_equals_full(&mut page, label);
}

#[test]
fn card_grid_frame_stages() {
    measure(cards_page(360), "cards", 1.0);
}

#[test]
fn card_grid_frame_stages_at_2x() {
    measure(cards_page(360), "cards 2x", 2.0);
}

#[test]
fn google_frame_stages() {
    measure(google_page(), "google", 1.0);
}

#[test]
fn google_frame_stages_at_2x() {
    measure(google_page(), "google 2x", 2.0);
}
