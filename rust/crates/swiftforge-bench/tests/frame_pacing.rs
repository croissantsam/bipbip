//! Inter-tick pacing at 60 Hz and 120 Hz — the test prints the histogram.
//!
//! ADR 0055 D1 owns the clock and D6 owns what a late frame does. This test
//! drives the engine the way a display link does: one beat every period, ask
//! `frame_due`, draw when the answer is yes, and measure when the beats really
//! happened. The periods are driven by this loop, not by a panel: a machine has
//! one display, and the point here is the engine's pacing, not the panel's.
//!
//! What it records, per period and per page:
//! - the inter-tick interval, p50 and p95, in milliseconds and in periods;
//! - the histogram of that interval against the period;
//! - the beats whose frame ran past the next deadline (a swallowed tick), per
//!   hundred beats;
//! - what one `frame_due` costs and what one frame costs.
//!
//! ```sh
//! cargo test -p swiftforge-bench --release --test frame_pacing -- --nocapture
//! ```
//!
//! A debug build runs 60 beats per row instead of 300, so a workspace test run
//! stays short; the recorded run is the release one, which says so.

use std::time::{Duration, Instant};

use swiftforge_page::{InteractivePage, Viewport};

const GOOGLE_HTML: &str = include_str!("google_home.html");
/// 300 beats is five seconds of a 60 Hz display and is what
/// `docs/performance/frame-pacing.md` records. A debug build renders the Google
/// page several times slower, so the suite runs a fifth of the beats there: the
/// gate below is the same, only its sample is smaller.
const BEATS: usize = if cfg!(debug_assertions) { 60 } else { 300 };

/// A small page with the same animating box: it separates "the clock keeps
/// time" from "this document is too slow for this period".
const SMALL_HTML: &str = "<html><body style=\"margin:0;background:#fff\">\
<div style=\"height:40px\"></div><p>pacing</p></body></html>";

/// One box, pinned to the viewport corner, whose colour the animation frame
/// toggles. It stays in the same place, so the frame is a real mutation frame
/// (a DOM change that repaints a small region) and never a full repaint.
const SETUP: &str = "\
var d = document.createElement('div');\
d.id = 'sf-pacing';\
d.setAttribute('style', 'position:fixed;right:8px;bottom:8px;width:40px;height:20px;background:#ff0000');\
document.body.appendChild(d);\
var on = false;\
function step() {\
  on = !on;\
  d.setAttribute('style', on\
    ? 'position:fixed;right:8px;bottom:8px;width:40px;height:20px;background:#0000ff'\
    : 'position:fixed;right:8px;bottom:8px;width:40px;height:20px;background:#ff0000');\
  requestAnimationFrame(step);\
}\
requestAnimationFrame(step);\
'ok'";

/// Percentile of a sorted slice, on the nearest rank.
fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let rank = ((sorted.len() as f64) * p).ceil() as usize;
    sorted[rank.clamp(1, sorted.len()) - 1]
}

struct Pacing {
    period_ms: f64,
    beats: usize,
    frames: usize,
    intervals: Vec<f64>,
    late: usize,
    ask_us: Vec<f64>,
    frame_ms: Vec<f64>,
}

impl Pacing {
    fn histogram(&self) -> [usize; 4] {
        let mut buckets = [0usize; 4];
        for interval in &self.intervals {
            let ratio = interval / self.period_ms;
            let at = if ratio <= 0.5 {
                0
            } else if ratio <= 1.0 {
                1
            } else if ratio <= 1.5 {
                2
            } else {
                3
            };
            buckets[at] += 1;
        }
        buckets
    }

    fn report(&self, page: &str) {
        let mut sorted = self.intervals.clone();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let p50 = percentile(&sorted, 0.5);
        let p95 = percentile(&sorted, 0.95);
        let mut ask = self.ask_us.clone();
        ask.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let mut frames = self.frame_ms.clone();
        frames.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let [b0, b1, b2, b3] = self.histogram();
        let late_per_100 = self.late as f64 * 100.0 / self.beats as f64;
        let gate = if p95 <= 1.5 * self.period_ms && late_per_100 <= 1.0 {
            "PASS"
        } else {
            "FAIL"
        };
        println!(
            "{page:<8} {:>7.3} Hz  beats {:>4}  frames {:>4} ({:>5.1} per 100)\n\
             \x20        interval p50 {:>7.3} ms ({:.2} periods)  p95 {:>7.3} ms ({:.2} periods)\n\
             \x20        histogram  <=0.5p {} | 0.5-1p {} | 1-1.5p {} | >1.5p {}\n\
             \x20        swallowed ticks {:>3} ({:.1} per 100)   frame_due p50 {:.1} us   frame p50 {:.3} ms\n\
             \x20        gate p95<=1.5 periods and <=1 swallowed per 100: {gate}",
            1000.0 / self.period_ms,
            self.beats,
            self.frames,
            self.frames as f64 * 100.0 / self.beats as f64,
            p50,
            p50 / self.period_ms,
            p95,
            p95 / self.period_ms,
            b0,
            b1,
            b2,
            b3,
            self.late,
            late_per_100,
            percentile(&ask, 0.5),
            percentile(&frames, 0.5),
        );
    }
}

/// Drive `page` for `beats` display refreshes of `period_ms`, drawing when the
/// page asks for it, and record what really happened.
fn drive(page: &mut InteractivePage, period_ms: f64) -> Pacing {
    let _ = page.run_script(SETUP);
    page.render();
    let period = Duration::from_secs_f64(period_ms / 1000.0);
    let start = Instant::now();
    let mut pacing = Pacing {
        period_ms,
        beats: BEATS,
        frames: 0,
        intervals: Vec::with_capacity(BEATS),
        late: 0,
        ask_us: Vec::with_capacity(BEATS),
        frame_ms: Vec::new(),
    };
    let mut previous: Option<Instant> = None;
    for beat in 0..BEATS {
        let deadline = start + period * (beat as u32 + 1);
        sleep_until(deadline);
        let asked = Instant::now();
        if let Some(previous) = previous {
            pacing
                .intervals
                .push((asked - previous).as_secs_f64() * 1000.0);
        }
        previous = Some(asked);

        let now_ms = (asked - start).as_secs_f64() * 1000.0;
        let ask_started = Instant::now();
        let due = page.frame_due(now_ms);
        pacing.ask_us.push(ask_started.elapsed().as_secs_f64() * 1e6);
        if due {
            let frame_started = Instant::now();
            page.render();
            pacing
                .frame_ms
                .push(frame_started.elapsed().as_secs_f64() * 1000.0);
            pacing.frames += 1;
        }
        // A beat that came back after its own deadline plus one period swallowed
        // the refresh that followed it: that is the tick a real display link
        // would have dropped.
        if Instant::now() > deadline + period {
            pacing.late += 1;
        }
    }
    pacing
}

/// Sleep until `deadline`, spinning the last fraction of a millisecond so the
/// beat lands on the period instead of on the scheduler's granularity.
fn sleep_until(deadline: Instant) {
    let now = Instant::now();
    if deadline <= now {
        return;
    }
    let remaining = deadline - now;
    if remaining > Duration::from_micros(600) {
        std::thread::sleep(remaining - Duration::from_micros(300));
    }
    while Instant::now() < deadline {
        std::hint::spin_loop();
    }
}

fn viewport() -> Viewport {
    Viewport {
        width: 1024.0,
        height: 768.0,
    }
}

#[test]
fn pacing_intervals_are_recorded_at_sixty_and_one_hundred_twenty_hertz() {
    for (name, html) in [("google", GOOGLE_HTML), ("small", SMALL_HTML)] {
        for period_ms in [1000.0 / 60.0, 1000.0 / 120.0] {
            let mut page = InteractivePage::new(html, viewport());
            let pacing = drive(&mut page, period_ms);
            pacing.report(name);
            // The engine side of the gate that cannot flake on a loaded
            // machine: an animating page answers yes at every beat, so the
            // clock never idles through an animation.
            assert_eq!(
                pacing.frames, pacing.beats,
                "{name} at {:.0} Hz: an animating page must ask for every frame",
                1000.0 / period_ms
            );
        }
    }
}
