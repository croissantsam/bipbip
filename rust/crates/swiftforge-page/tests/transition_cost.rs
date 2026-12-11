//! What one frame costs while a transition runs.
//!
//! Why: a running transition drops the style cache, so every step is a full
//! cascade, layout and paint. That is the price of the feature; a measurement is
//! the only way to keep it honest. The clock is pinned, so a "frame" here is a
//! known instant, not a race with wall time.

use swiftforge_css::set_anim_time_override;
use swiftforge_page::{FrameStages, InteractivePage, Viewport};

/// Enough boxes that the cascade's walk shows up in the numbers.
///
/// `SF_TRANSITION_CELLS` scales the page, so the same test can show how the cost
/// grows with the DOM instead of only reporting one size.
fn cells() -> usize {
    std::env::var("SF_TRANSITION_CELLS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(400)
}

/// A page of `CELLS` red boxes; `transition` is the declaration under test.
fn page(transition: &str) -> InteractivePage {
    set_anim_time_override(Some(0.0));
    let mut html = String::from("<body style='margin:0'>");
    for _ in 0..cells() {
        html.push_str("<div class='cell'></div>");
    }
    html.push_str("</body>");
    let mut page = InteractivePage::new(
        &html,
        Viewport {
            width: 400.0,
            height: 400.0,
        },
    );
    page.add_author_css(&format!(
        ".cell{{display:inline-block;width:18px;height:18px;\
         background-color:rgb(255,0,0);{transition}}}"
    ));
    page.render();
    page
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    values[values.len() / 2]
}

/// One measured state: the median of `rounds` frames.
struct Measured {
    cascade: f64,
    layout: f64,
    display: f64,
    raster: f64,
    total: f64,
}

impl Measured {
    fn of(stages: &[FrameStages]) -> Measured {
        let pick = |f: &dyn Fn(&FrameStages) -> f64| median(stages.iter().map(f).collect());
        Measured {
            cascade: pick(&|s| s.cascade),
            layout: pick(&|s| s.layout),
            display: pick(&|s| s.display),
            raster: pick(&|s| s.raster),
            total: pick(&|s| s.total()),
        }
    }

    fn report(&self, label: &str) {
        println!(
            "{label:<34} cascade {:6.2}  layout {:6.2}  display {:6.2}  raster {:6.2}  total {:6.2} ms",
            self.cascade, self.layout, self.display, self.raster, self.total
        );
    }
}

/// `rounds` frames of `page`, each one timed by the page itself.
fn frames(page: &mut InteractivePage, rounds: usize) -> Vec<FrameStages> {
    let mut out = Vec::with_capacity(rounds);
    for _ in 0..rounds {
        page.render();
        out.push(page.last_frame_stages());
    }
    out
}

fn pixel(page: &InteractivePage, x: usize, y: usize) -> (u8, u8, u8) {
    let canvas = page.canvas().expect("canvas");
    let i = (y * canvas.width + x) * 4;
    (canvas.pixels[i], canvas.pixels[i + 1], canvas.pixels[i + 2])
}

#[test]
fn a_transition_step_paints_a_new_colour_and_a_quiet_frame_paints_nothing() {
    let mut page = page("transition:background-color 400ms linear");
    // Nothing changed: the sheet, the DOM and the clock are all the same.
    page.render();
    assert!(
        page.last_damage().is_empty(),
        "a frame with nothing to change must repaint nothing"
    );
    assert!(!page.last_frame_is_full(), "and it is not a full frame");

    // The colour changes once, and the transition starts on the frame after it.
    page.add_author_css(".cell{background-color:rgb(0,0,255)}");
    set_anim_time_override(Some(0.0));
    page.render();
    set_anim_time_override(Some(200.0));
    page.render();
    let (r, g, b) = pixel(&page, 5, 5);
    assert_eq!(g, 0, "green never moves: ({r}, {g}, {b})");
    assert!(
        (60..=200).contains(&r) && (60..=200).contains(&b),
        "half the duration paints half the change: ({r}, {g}, {b})"
    );
    set_anim_time_override(None);
}

#[test]
fn the_cost_of_one_frame_while_a_transition_runs() {
    // Quiet frame: nothing changed since the last one.
    let mut quiet_page = page("transition:background-color 400ms linear");
    frames(&mut quiet_page, 2); // warm: sheet and style cache in place
    let quiet = Measured::of(&frames(&mut quiet_page, 9));

    // Transition frame: the colour moves over 400 ms, and every step is a full
    // cascade because the cache is dropped for it.
    let mut moving = page("transition:background-color 400ms linear");
    moving.add_author_css(".cell{background-color:rgb(0,0,255)}");
    set_anim_time_override(Some(200.0));
    frames(&mut moving, 2);
    let transition = Measured::of(&frames(&mut moving, 9));

    // Full cascade without a transition: a class toggle changes the document, so
    // the cache misses, exactly as a transition step does. This is the cost of
    // the cascade alone, and the difference is what the feature adds.
    let mut toggling = page("transition:none");
    for _ in 0..5 {
        let _ = toggling
            .run_script("document.body.className = document.body.className === 'a' ? 'b' : 'a'");
        toggling.render();
    }
    let mut toggling_frames = Vec::new();
    for _ in 0..9 {
        let _ = toggling
            .run_script("document.body.className = document.body.className === 'a' ? 'b' : 'a'");
        toggling.render();
        toggling_frames.push(toggling.last_frame_stages());
    }
    let full = Measured::of(&toggling_frames);

    println!(
        "\n{} boxes, 400x400, pinned clock; median of 9 frames each:",
        cells()
    );
    quiet.report("quiet frame (cache hit)");
    transition.report("frame with a transition running");
    full.report("full cascade, no transition");
    println!();

    assert!(
        transition.cascade >= quiet.cascade,
        "a transition step costs at least the quiet frame's cascade: {} vs {}",
        transition.cascade,
        quiet.cascade
    );
    set_anim_time_override(None);
}
