//! What a full frame costs, stage by stage.
//!
//! `InteractivePage::render` recomputes styles, layout, the display list and the
//! pixels — the frame a page pays whenever its DOM changes (scroll has its own
//! damaged path). `SF_RENDER_STAGES` makes every render print
//! `cascade= layout= display= raster=` on stderr; this test only drives that and
//! groups the lines per document, ten frames each, after one warm-up render so
//! the stylesheet cache and the image cache are populated.
//!
//! ```sh
//! SF_RENDER_STAGES=1 cargo test -p swiftforge-bench --release --test frame_stages -- \
//!   --nocapture --test-threads=1
//! ```
//!
//! The tests assert nothing: the numbers are the result.

use swiftforge_page::{InteractivePage, Viewport};

const GOOGLE_HTML: &str = include_str!("google_home.html");
const FRAMES: usize = 10;

/// The real Google home page (287 KB of markup), inline scripts off: this is the
/// 125 ms render the standard quotes.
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

fn measure(page: &mut InteractivePage, label: &str) {
    let _ = page.render();
    eprintln!("--- {label}");
    for _ in 0..FRAMES {
        page.render();
    }
}

#[test]
fn card_grid_frame_stages() {
    let mut page = cards_page(360);
    measure(&mut page, "cards (360 synthetic cards, 1280x900)");
}

#[test]
fn card_grid_frame_stages_at_2x() {
    let mut page = cards_page(360);
    page.set_device_scale(2.0);
    measure(&mut page, "cards 2x (360 synthetic cards, 1280x900)");
}

#[test]
fn google_frame_stages() {
    let mut page = google_page();
    measure(&mut page, "google (1024x768)");
}

#[test]
fn google_frame_stages_at_2x() {
    let mut page = google_page();
    page.set_device_scale(2.0);
    measure(&mut page, "google 2x (1024x768)");
}
