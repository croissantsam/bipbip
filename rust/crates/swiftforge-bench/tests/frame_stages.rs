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

/// The same box, appended last but pinned to the viewport corner: the card grid
/// is taller than the viewport, and a block added at the end of it would be
/// off-screen (the engine repaints nothing at all for that, correctly).
const TICK_LAST_FIXED: &str = "\
var d = document.getElementById('sf-tick-fixed');\
if (!d) {\
  d = document.createElement('div');\
  d.id = 'sf-tick-fixed';\
  d.setAttribute('style', 'position:fixed;right:8px;bottom:8px;width:40px;height:20px;background:#ff0000');\
  document.body.appendChild(d);\
}\
window.__tick = !window.__tick;\
d.setAttribute('style', window.__tick\
  ? 'position:fixed;right:8px;bottom:8px;width:40px;height:20px;background:#ff0000'\
  : 'position:fixed;right:8px;bottom:8px;width:40px;height:20px;background:#0000ff');\
'ok'";

/// The same box, inserted as the first child of `<body>`: every other op of the
/// page is painted after it, so a rule that widened the damage to "all of what
/// follows the first difference" would repaint the whole document.
const TICK_FIRST: &str = "\
var d = document.getElementById('sf-tick-early');\
if (!d) {\
  d = document.createElement('div');\
  d.id = 'sf-tick-early';\
  d.setAttribute('style', 'display:block;width:40px;height:20px;background:#ff0000');\
  document.body.insertBefore(d, document.body.firstChild);\
}\
window.__tick = !window.__tick;\
d.setAttribute('style', window.__tick\
  ? 'display:block;width:40px;height:20px;background:#ff0000'\
  : 'display:block;width:40px;height:20px;background:#0000ff');\
'ok'";

/// A box inserted and removed inside the first card: no layout outside that box
/// moves, but every later op shifts by one index, which is what a diff that
/// compares indices only would report as the whole document changing.
const TICK_INSERT: &str = "\
var c = document.getElementById('sf-ins');\
if (c) {\
  c.parentNode.removeChild(c);\
} else {\
  c = document.createElement('div');\
  c.id = 'sf-ins';\
  c.setAttribute('style', 'display:block;width:40px;height:20px;background:#ff0000');\
  document.getElementById('card0').appendChild(c);\
}\
'ok'";

/// A box inserted and removed under a sticky header, in the strip just below it.
const TICK_STICKY: &str = "\
var c = document.getElementById('sf-sticky-tick');\
if (c) {\
  c.parentNode.removeChild(c);\
} else {\
  c = document.createElement('div');\
  c.id = 'sf-sticky-tick';\
  c.setAttribute('style', 'display:block;width:40px;height:20px;background:#ff0000');\
  document.getElementById('host').appendChild(c);\
}\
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
        let id = if i == 0 { " id=\"card0\"" } else { "" };
        html.push_str(&format!(
            "<div{id} style=\"display:inline-block;width:118px;height:150px;margin:4px;\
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

/// A sticky header over a document taller than the viewport. The header's ops
/// sit in the middle of the list and do not move with the content, so a damaged
/// frame has to leave them exactly as a full repaint would.
fn sticky_page() -> InteractivePage {
    let mut html = String::from(
        "<body style=\"margin:0;background:#f5f5f7\">\
         <div style=\"position:sticky;top:0;height:40px;background:#333\"></div>\
         <div id=\"host\" style=\"height:60px;background:#e8e8ee\"></div>",
    );
    for i in 0..80u32 {
        let shade = 200 + (i * 7) % 55;
        html.push_str(&format!(
            "<div style=\"height:24px;background:#{shade:02x}{shade:02x}f0\"></div>"
        ));
    }
    html.push_str("</body>");
    InteractivePage::new(
        &html,
        Viewport {
            width: 800.0,
            height: 600.0,
        },
    )
}

/// A damaged frame must be pixel-identical to the same document painted from an
/// empty canvas. The resize is how the test forces the full path: one pixel
/// wider invalidates the previous canvas, and coming back re-lays out the same
/// document at the same size.
fn damaged_equals_full(page: &mut InteractivePage, label: &str, tick: &str) {
    page.run_script(tick).expect("toggle the tick box");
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

/// Median of a sample, sorted in place. The frame medians use it too.
fn median_f64(values: &mut [f64]) -> f64 {
    values.sort_by(|a, b| a.partial_cmp(b).expect("finite timings"));
    values[values.len() / 2]
}

/// Where the changed op is expected to sit in paint order.
#[derive(Clone, Copy)]
enum Position {
    /// The first ops of the list.
    First,
    /// Near the front, with the rest of the document after it.
    FirstInserted,
    /// The last op of the list.
    Last,
    /// Anywhere: only the pixels and the damage are asserted.
    Anywhere,
}

fn measure(mut page: InteractivePage, label: &str, scale: f32, tick: &str, position: Position) {
    page.set_device_scale(scale);
    // Ask the cascade for its match/apply split. Off by default in the engine,
    // so this is the only place that pays for the two extra clock reads.
    page.set_cascade_timing(true);
    // Warm-up: the stylesheet cache and the image cache are cold on frame one.
    let _ = page.render();
    page.run_script(tick).expect("the tick box");
    let _ = page.render();
    let mut before = page.display_list().cloned().expect("a display list");
    let mut stages: Vec<FrameStages> = Vec::with_capacity(FRAMES);
    let mut changed = 0;
    let mut last_diff = 0;
    let mut last_len = 0;
    for _ in 0..FRAMES {
        page.run_script(tick).expect("toggle the tick box");
        let _ = page.render();
        let now = page.display_list().cloned().expect("a display list");
        if now.items != before.items {
            changed += 1;
        }
        last_diff = now
            .items
            .iter()
            .zip(before.items.iter())
            .position(|(a, b)| a != b)
            .unwrap_or(now.items.len().min(before.items.len()));
        last_len = now.items.len();
        before = now;
        stages.push(page.last_frame_stages());
    }
    assert_eq!(
        changed, FRAMES,
        "{label}: every frame must change the display list, or the numbers measure nothing"
    );
    // Where the changed op sits in paint order, and how much of the canvas the
    // frame actually repainted.
    match position {
        Position::First => assert!(
            last_diff <= 1,
            "{label}: the changed op must be painted before the rest of the list, it is item {last_diff}"
        ),
        Position::FirstInserted => {
            assert!(
                last_diff <= 8,
                "{label}: the inserted op must be near the front, it is item {last_diff}"
            );
            assert!(
                last_len - last_diff > 100,
                "{label}: only {} ops follow the inserted one",
                last_len - last_diff
            );
        }
        Position::Last => assert!(
            last_diff + 1 >= last_len,
            "{label}: the changed op must be the last of the list, it is item {last_diff} of {last_len}"
        ),
        Position::Anywhere => {}
    }
    // What the stage spends outside the five per-element segments: building the
    // rule index over every rule of the sheet, then the walk itself (recursion,
    // node lookups, inserting each style). Read before the split is turned off;
    // a cache hit reports zero for both, which is the point of the cache.
    let (c_build, c_walk, c_drop) = swiftforge_css::last_cascade_extra_ms();
    // The same frames with the split off: `cascade` then carries no clock read
    // from the cascade, so the gap to the number above is what the
    // instrumentation costs. The push is read after each frame renders.
    page.set_cascade_timing(false);
    let mut clean: Vec<f64> = Vec::with_capacity(FRAMES);
    for _ in 0..FRAMES {
        page.run_script(tick).expect("the tick box");
        let _ = page.render();
        clean.push(page.last_frame_stages().cascade);
    }
    page.set_cascade_timing(true);
    let cascade_clean = median_f64(&mut clean);

    let canvas = page.canvas().expect("a rendered frame");
    let (cw, ch) = (canvas.width, canvas.height);
    let damage = page.last_damage();
    assert!(
        !damage.is_empty(),
        "{label}: a mutation frame repaints a narrowed region"
    );
    // The regions, not one union: a list may cover less than its bounds.
    let area: f32 = damage.iter().map(|r| r.width * r.height).sum();
    assert!(
        area < (cw * ch) as f32 * 0.01,
        "{label}: repainted {area} of {} device pixels",
        cw * ch
    );
    let median = |f: fn(&FrameStages) -> f64| {
        let mut values: Vec<f64> = stages.iter().map(f).collect();
        values.sort_by(|a, b| a.partial_cmp(b).expect("finite timings"));
        values[values.len() / 2]
    };
    let cascade = median(|s| s.cascade);
    // The two halves of the cascade: which rules applied, then writing them.
    let c_match = median(|s| s.cascade_match);
    let c_apply = median(|s| s.cascade_apply);
    // The three setup segments, then the CSS collection, inside the stage too.
    let c_tag = median(|s| s.cascade_tag);
    let c_inherit = median(|s| s.cascade_inherit);
    let c_custom = median(|s| s.cascade_custom);
    let c_css = median(|s| s.cascade_css);
    // How much of the sheet each element had to look at: the rule index's job.
    let c_rules = median(|s| s.cascade_candidates as f64);
    let c_tests = median(|s| s.cascade_selector_tests as f64);
    let layout = median(|s| s.layout);
    let display = median(|s| s.display);
    let raster = median(|s| s.raster);
    let total = cascade + layout + display + raster;
    // The damage as a list (ADR 0055 D2): how many regions, and how much of the
    // canvas they cover together.
    let damage_rects = damage.len();
    let damage_area: f32 = damage.iter().map(|r| r.width * r.height).sum();
    assert!(total > 0.0, "{label}: the stage marks must measure something");
    println!(
        "{label:16} n={FRAMES} cascade {cascade:6.2} ms ({:3.0}%) [clean {cascade_clean:5.2}] \
         [tag {c_tag:5.2} + inh {c_inherit:5.2} + cus {c_custom:5.2} + match {c_match:5.2} \
         + apply {c_apply:5.2} + build {c_build:5.2} + walk {c_walk:5.2} + drop {c_drop:5.2} \
         + css {c_css:5.2} | \
         rules {c_rules:6.0} tests {c_tests:6.0}] | \
         layout {layout:5.2} ms ({:3.0}%) | \
         display {display:5.2} ms ({:3.0}%) | raster {raster:6.2} ms ({:3.0}%) | total {total:6.2} ms | \
         damage {damage_rects} rects {:.0} px",
        100.0 * cascade / total,
        100.0 * layout / total,
        100.0 * display / total,
        100.0 * raster / total,
        damage_area,
    );
    damaged_equals_full(&mut page, label, tick);
}

/// A text update: no attribute and no child changes, so nothing a selector can
/// read has moved. This is what a counter or a clock produces.
const TICK_TEXT: &str = "\
var t = document.getElementById('sf-text');\
if (!t) {\
  t = document.createElement('p');\
  t.id = 'sf-text';\
  t.textContent = 'a';\
  document.body.appendChild(t);\
}\
t.textContent = (t.textContent === 'a') ? 'b' : 'a';\
'ok'";

#[test]
fn a_text_update_restyles_nothing() {
    let mut page = cards_page(360);
    page.set_cascade_timing(true);
    // The first tick creates the paragraph; the rest only change its text.
    for _ in 0..4 {
        page.run_script(TICK_TEXT).expect("the text tick");
        let _ = page.render();
    }
    let stages = page.last_frame_stages();
    println!(
        "text tick        cascade {:6.2} ms | candidates {}",
        stages.cascade, stages.cascade_candidates
    );
    assert_eq!(
        stages.cascade_candidates, 0,
        "a text change re-matched {} rules",
        stages.cascade_candidates
    );
}

/// A page with a real stylesheet: the card grid has none, so a cascade there
/// proves nothing about skipping one. 400 elements against 150 rules.
fn ruled_page() -> InteractivePage {
    let mut html = String::from("<style>");
    for i in 0..150u32 {
        html.push_str(&format!(
            ".k{i} {{ color: #{:02x}{:02x}{:02x}; margin: 1px }}\n",
            (i * 37) % 200 + 30,
            (i * 91) % 200 + 30,
            (i * 53) % 200 + 30
        ));
    }
    html.push_str("</style><body>");
    for i in 0..400u32 {
        html.push_str(&format!("<div class='k{}'>row {i}</div>", i % 150));
    }
    html.push_str("<p id='sf-text'>a</p></body>");
    InteractivePage::new(
        &html,
        Viewport {
            width: 800.0,
            height: 600.0,
        },
    )
}

/// A text write that keeps the node: `textContent = …` replaces the text node,
/// and a replaced node is a structural change the style cache must not ignore.
const TICK_RULED_TEXT: &str =
    "var t=document.getElementById('sf-text'); var d=t.firstChild; d.nodeValue=(d.nodeValue==='a')?'b':'a'; 'ok'";

/// A text update changes nothing a selector reads, so the cascade has nothing to
/// do. This is the case the style cache exists for.
#[test]
fn a_text_update_on_a_ruled_page_skips_the_cascade() {
    let mut page = ruled_page();
    page.set_cascade_timing(true);
    let _ = page.render();
    for _ in 0..4 {
        page.run_script(TICK_RULED_TEXT).expect("the text tick");
        let _ = page.render();
    }
    let stages = page.last_frame_stages();
    println!(
        "text on rules    cascade {:6.2} ms | candidates {}",
        stages.cascade, stages.cascade_candidates
    );
    assert_eq!(
        stages.cascade_candidates, 0,
        "a text change re-matched {} rules",
        stages.cascade_candidates
    );
    // The time is printed, never asserted: `cargo test --workspace` runs this in
    // debug, where the same frame takes ten times the release figure.
}

/// The same page, one attribute changed: the whole document restyles, and the
/// cache must not hide that.
#[test]
fn an_attribute_update_on_a_ruled_page_restyles() {
    let mut page = ruled_page();
    page.set_cascade_timing(true);
    let _ = page.render();
    page.run_script("document.getElementById('sf-text').setAttribute('class','k7'); 'ok'")
        .expect("the class change");
    let _ = page.render();
    let stages = page.last_frame_stages();
    println!(
        "class on rules   cascade {:6.2} ms | candidates {}",
        stages.cascade, stages.cascade_candidates
    );
    assert!(
        stages.cascade_candidates > 0,
        "an attribute change re-matched nothing"
    );
}

#[test]
fn card_grid_frame_stages() {
    measure(cards_page(360), "cards", 1.0, TICK_LAST_FIXED, Position::Last);
}

#[test]
fn card_grid_frame_stages_at_2x() {
    measure(cards_page(360), "cards 2x", 2.0, TICK_LAST_FIXED, Position::Last);
}

#[test]
fn card_grid_early_frame_stages() {
    measure(cards_page(360), "cards early", 1.0, TICK_FIRST, Position::First);
}

#[test]
fn card_grid_early_frame_stages_at_2x() {
    measure(cards_page(360), "cards early 2x", 2.0, TICK_FIRST, Position::First);
}

// The Google fixture runs past the fold, so a block appended at the end of it is
// off-screen: the diff is real but the damage clamps away and the frame paints
// nothing (`raster` 0.0, nothing to compare). Its mutation case is the box at
// the top of the document, which is on screen.

#[test]
fn google_early_frame_stages() {
    measure(google_page(), "google early", 1.0, TICK_FIRST, Position::First);
}

#[test]
fn google_early_frame_stages_at_2x() {
    measure(google_page(), "google early 2x", 2.0, TICK_FIRST, Position::First);
}

#[test]
fn card_grid_insert_frame_stages() {
    measure(cards_page(360), "cards insert", 1.0, TICK_INSERT, Position::FirstInserted);
}

#[test]
fn card_grid_insert_frame_stages_at_2x() {
    measure(cards_page(360), "cards insert 2x", 2.0, TICK_INSERT, Position::FirstInserted);
}

#[test]
fn sticky_header_frame_stages() {
    measure(sticky_page(), "sticky", 1.0, TICK_STICKY, Position::Anywhere);
}

#[test]
fn sticky_header_frame_stages_at_2x() {
    measure(sticky_page(), "sticky 2x", 2.0, TICK_STICKY, Position::Anywhere);
}
