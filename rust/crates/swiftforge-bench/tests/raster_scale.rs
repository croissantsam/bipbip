//! Frame costs that decide whether Retina sharpness is affordable.
//!
//! Run in release for meaningful numbers:
//!
//! ```sh
//! cargo test -p swiftforge-bench --release --test raster_scale -- --nocapture --test-threads=1
//! ```
//!
//! Documents, all offline:
//! - the saved Google home page (287 KB of markup, inline scripts off);
//! - the Croissant app snapshot (`scripts/fetch-croissant.sh`), skipped when
//!   absent;
//! - a paint-heavy card grid and an image-heavy grid, both **synthetic**: the
//!   two real pages paint almost nothing offline, so the cost of a full
//!   viewport of effects and images needs a stand-in.
//!
//! The tests assert nothing: the numbers are the result.

use std::path::Path;
use std::time::Instant;

use swiftforge_display::{DisplayItem, DisplayList, Paint, Rect};
use swiftforge_net::{FetchError, Fetcher, RedirectPolicy, Response};
use swiftforge_page::{navigate, InteractivePage, Viewport};
use swiftforge_render::{paint_without_text, Canvas};

const GOOGLE_HTML: &str = include_str!("google_home.html");
const VIEWPORT: Viewport = Viewport {
    width: 1024.0,
    height: 768.0,
};
const CROISSANT: &str = "/tmp/croissant";

fn google_page() -> InteractivePage {
    let mut page = InteractivePage::new(GOOGLE_HTML, VIEWPORT);
    page.set_step_budget(150_000);
    page.set_pump_budget(1000);
    page.set_max_nodes(200_000);
    page
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(|a, b| a.partial_cmp(b).expect("finite timings"));
    values[values.len() / 2]
}

fn ms_since(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1000.0
}

struct Measured {
    scale: f32,
    canvas: (usize, usize),
    items: usize,
    /// Style, layout, display list and raster (`page.render()`).
    full_ms: f64,
    /// Raster of the whole viewport from the cached list — what a scroll frame
    /// cost before damage tracking.
    repaint_ms: f64,
    /// A scroll frame: shift the previous one, paint the revealed strip.
    scroll_ms: f64,
    /// The copy the FFI hands the host every frame (`sf_page_copy_pixels`).
    copy_ms: f64,
}

fn bench_page(page: &mut InteractivePage, scale: f32) -> Measured {
    page.set_device_scale(scale);
    let (w, h) = {
        let canvas = page.render();
        (canvas.width, canvas.height)
    };
    let items = page.display_items();

    let mut full = Vec::new();
    let mut repaint = Vec::new();
    let mut scroll = Vec::new();
    let mut copy = Vec::new();
    // The host keeps one buffer per size and fills it in place (`copyPixels`).
    let mut host = Vec::new();
    for _ in 0..5 {
        let started = Instant::now();
        page.render();
        full.push(ms_since(started));

        {
            let started = Instant::now();
            let mut canvas = Canvas::new_scaled(w, h, scale);
            paint_without_text(&mut canvas, page.display_list().expect("a rendered list"));
            repaint.push(ms_since(started));
        }

        {
            let pixels = &page.canvas().expect("a rendered frame").pixels;
            if host.len() != pixels.len() {
                host.resize(pixels.len(), 0);
            }
            let started = Instant::now();
            host.copy_from_slice(pixels);
            copy.push(ms_since(started));
        }

        // Real scroll steps: 17 CSS px per frame, then back up.
        let mut frames = Vec::new();
        for i in 0..20 {
            let y = if i % 2 == 0 { 17.0 } else { 0.0 };
            let started = Instant::now();
            page.scroll_to(y);
            frames.push(ms_since(started));
        }
        scroll.push(median(frames));
    }

    Measured {
        scale,
        canvas: (w, h),
        items,
        full_ms: median(full),
        repaint_ms: median(repaint),
        scroll_ms: median(scroll),
        copy_ms: median(copy),
    }
}

fn report(label: &str, one: &Measured, two: &Measured) {
    for m in [one, two] {
        println!(
            "{label} {}x: {}x{} ({:.1} MPx), {} items | full render {:.1} ms | \
             whole-viewport repaint {:.2} ms | damaged scroll {:.3} ms | host copy {:.2} ms",
            m.scale,
            m.canvas.0,
            m.canvas.1,
            (m.canvas.0 * m.canvas.1) as f64 / 1e6,
            m.items,
            m.full_ms,
            m.repaint_ms,
            m.scroll_ms,
            m.copy_ms
        );
    }
    let saved = |m: &Measured| {
        if m.scroll_ms > 0.0 {
            format!("x{:.1}", m.repaint_ms / m.scroll_ms)
        } else {
            "n/a (nothing to scroll)".to_string()
        }
    };
    let scale_ratio = if two.scroll_ms > 0.0 && one.scroll_ms > 0.0 {
        format!("x{:.2}", two.scroll_ms / one.scroll_ms)
    } else {
        "n/a".to_string()
    };
    println!(
        "{label}: damage vs full repaint {} (2x), {} (1x); damaged scroll 2x vs 1x {scale_ratio}",
        saved(two),
        saved(one)
    );
}

/// A paint-heavy document: cards with gradient, border, rounded corners and
/// shadow, at a density where most of the viewport is covered.
fn stress_page(cards: usize) -> InteractivePage {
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
    let vp = Viewport {
        width: 1280.0,
        height: 900.0,
    };
    InteractivePage::new(&html, vp)
}

#[test]
fn raster_scale_cost_on_the_saved_google_home() {
    let mut page = google_page();
    let one = bench_page(&mut page, 1.0);
    let two = bench_page(&mut page, 2.0);
    report("google", &one, &two);
}

#[test]
fn raster_scale_cost_on_a_paint_heavy_page() {
    let mut page = stress_page(360);
    let one = bench_page(&mut page, 1.0);
    let two = bench_page(&mut page, 2.0);
    report("stress (synthetic cards)", &one, &two);
}

#[derive(Clone)]
struct Local;

impl Fetcher for Local {
    fn fetch(&self, url: &str, _p: RedirectPolicy) -> Result<Response, FetchError> {
        let path = url
            .split("://")
            .nth(1)
            .and_then(|s| s.splitn(2, '/').nth(1))
            .unwrap_or("");
        let rel = if path.is_empty() { "index.html" } else { path };
        let rel = rel.replace("%28", "(").replace("%29", ")");
        let file = Path::new(CROISSANT).join(&rel);
        let body = std::fs::read(&file)
            .map_err(|e| FetchError::Transport(format!("{}: {e}", file.display())))?;
        let ct = match rel.rsplit('.').next().unwrap_or("") {
            "js" => "text/javascript",
            "css" => "text/css",
            "html" => "text/html",
            _ => "application/octet-stream",
        };
        Ok(Response {
            status: 200,
            url: url.to_string(),
            headers: vec![("content-type".into(), ct.into())],
            body,
        })
    }
}

#[test]
fn raster_scale_cost_on_the_real_croissant_app() {
    if !Path::new(CROISSANT).join("index.html").exists() {
        eprintln!("SKIP: {CROISSANT}/index.html missing; run scripts/fetch-croissant.sh");
        return;
    }
    // The JS interpreter recurses deeply while evaluating the module graph.
    std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(run_croissant)
        .expect("spawn")
        .join()
        .expect("join");
}

fn run_croissant() {
    let (mut page, loaded) = navigate(
        &Local,
        "http://local.test/",
        Viewport {
            width: 1280.0,
            height: 900.0,
        },
    )
    .expect("navigate");
    // Let React flush what it can offline (the site's server functions have no
    // server to reach, so the document settles on its error boundary).
    for _ in 0..120 {
        let _ = page.run_script("0");
    }
    let _ = page.render();
    println!(
        "croissant: scripts={} modules={} display_items={} text_runs={} failed={}",
        loaded.scripts,
        page.module_count(),
        page.display_items(),
        page.text_runs().len(),
        loaded.failed.len()
    );

    let one = bench_page(&mut page, 1.0);
    let two = bench_page(&mut page, 2.0);
    report("croissant", &one, &two);
}

// ---------------------------------------------------------------------------
// Image filtering
// ---------------------------------------------------------------------------

const IMG_BOX: f32 = 64.0;
const IMG_COLS: usize = 16;
const IMG_COUNT: usize = 240;

/// A busier-than-real texture: every texel differs, so interpolation actually
/// runs instead of returning one of four equal neighbours.
fn checker(size: u32) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let on = ((x / 3) + (y / 5)) % 2 == 0;
            let v = if on { 230 } else { 20 };
            pixels.extend_from_slice(&[v, (x % 256) as u8, (y % 256) as u8, 255]);
        }
    }
    pixels
}

/// `IMG_COUNT` image boxes of 64×64 CSS px, all backed by a `source`² texture.
fn image_list(source: u32) -> DisplayList {
    let pixels = checker(source);
    let mut items = Vec::with_capacity(IMG_COUNT);
    for i in 0..IMG_COUNT {
        items.push(DisplayItem {
            node: i as u32,
            clip: None,
            paint: Paint::Image {
                rect: Rect {
                    x: (i % IMG_COLS) as f32 * IMG_BOX,
                    y: (i / IMG_COLS) as f32 * IMG_BOX,
                    width: IMG_BOX,
                    height: IMG_BOX,
                },
                pixels: pixels.clone(),
                img_width: source,
                img_height: source,
            },
        });
    }
    DisplayList::from_items(items)
}

fn time_paint(list: &DisplayList, width: usize, height: usize, scale: f32) -> f64 {
    let mut samples = Vec::new();
    for _ in 0..7 {
        let started = Instant::now();
        let mut canvas = Canvas::new_scaled(width, height, scale);
        paint_without_text(&mut canvas, list);
        samples.push(ms_since(started));
    }
    median(samples)
}

#[test]
fn bilinear_filter_cost_on_an_image_heavy_frame() {
    let css_w = IMG_COLS as f32 * IMG_BOX;
    let css_h = (IMG_COUNT / IMG_COLS) as f32 * IMG_BOX;
    let (w, h) = (css_w as usize, css_h as usize);

    // Same destination pixels, same item count: only the sampling differs.
    let exact = image_list(IMG_BOX as u32); // 64² source into a 64² box: 1:1 copy
    let downscaled = image_list(2 * IMG_BOX as u32); // 128² source into 64²: 4-tap bilinear
    let upscaled = image_list(IMG_BOX as u32); // 64² source into 128² device px at 2x

    let t_exact = time_paint(&exact, w, h, 1.0);
    let t_down = time_paint(&downscaled, w, h, 1.0);
    let t_up = time_paint(&upscaled, w * 2, h * 2, 2.0);

    println!(
        "images (synthetic, {IMG_COUNT} × {IMG_BOX}px): \
         1:1 copy {t_exact:.2} ms | bilinear downscale {t_down:.2} ms (x{:.2}) | \
         bilinear 2x upscale {t_up:.2} ms (x{:.2} vs 1x copy, x{:.2} per pixel)",
        t_down / t_exact,
        t_up / t_exact,
        (t_up / 4.0) / t_exact
    );
}
