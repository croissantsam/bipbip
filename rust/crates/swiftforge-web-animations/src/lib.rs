//! Web Animations: the records behind `element.animate()` and
//! `getAnimations()`, and the value each one shows at the frame clock.
//!
//! Why its own crate: rule 7 says a second API family gets a crate (ADR 0081).
//! This one owns the animation model — keyframes, timing, play state, the
//! playhead — and names no document, no interpreter and no host state. The
//! binding in `swiftforge-webapi` reads a page's objects into [`Keyframe`]s and
//! [`Options`], and the page samples [`tick`] once per frame. The values and
//! their interpolation are `swiftforge-css`'s, which owns how a CSS value moves.
//!
//! The clock is the style engine's: a page hands [`tick`] the value of
//! `swiftforge_css::animation_clock_ms`, so a test that pins the clock pins the
//! animation with it.

use std::cell::RefCell;
use std::collections::HashMap;

use swiftforge_css::Value;
use swiftforge_dom::NodeId;

mod sample;
use sample::values_at;

/// One keyframe of an animation: where it sits and what it sets there.
#[derive(Debug, Clone)]
pub struct Keyframe {
    /// Its place in the interval, 0 to 1.
    pub offset: f32,
    /// The declarations it names, already parsed as CSS values.
    pub values: Vec<(String, Value)>,
}

/// What an animation shows outside its active interval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fill {
    /// Nothing: the element takes its own style again.
    None,
    /// The last keyframe, from the end of the interval on.
    Forwards,
    /// The first keyframe, during the delay.
    Backwards,
    /// Both ends.
    Both,
}

/// The timing a page passed to `animate()`.
#[derive(Debug, Clone)]
pub struct Options {
    /// The active interval, in ms.
    pub duration: f32,
    /// How long the animation waits before it starts, in ms.
    pub delay: f32,
    /// How many times the interval repeats.
    pub iterations: f32,
    pub fill: Fill,
    /// The timing function, as CSS names it; `None` is `linear`.
    pub easing: Option<String>,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            duration: 0.0,
            delay: 0.0,
            iterations: 1.0,
            fill: Fill::None,
            easing: None,
        }
    }
}

/// One animation a page started.
struct Record {
    id: u64,
    doc_key: usize,
    node: NodeId,
    keyframes: Vec<Keyframe>,
    options: Options,
    /// The clock reading it began at; `None` until the first [`tick`].
    start: Option<f32>,
    /// Where the playhead sat when `pause()` was called, in ms from `start`.
    paused_at: Option<f32>,
    /// `finish()` was called: the playhead sits at the end.
    finished: bool,
}

#[derive(Default)]
struct State {
    animations: Vec<Record>,
    next_id: u64,
    /// The clock the last [`tick`] read, so `pause()` has a time.
    now: f32,
}

thread_local! {
    static STATE: RefCell<State> = const {
        RefCell::new(State {
            animations: Vec::new(),
            next_id: 0,
            now: 0.0,
        })
    };
}

/// Start an animation on `node` and answer its id. Nothing moves until the page
/// samples it with [`tick`], which happens at the following frame.
pub fn animate(doc_key: usize, node: NodeId, keyframes: Vec<Keyframe>, options: Options) -> u64 {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.next_id += 1;
        let id = s.next_id;
        s.animations.push(Record {
            id,
            doc_key,
            node,
            keyframes: sorted(keyframes),
            options,
            start: None,
            paused_at: None,
            finished: false,
        });
        id
    })
}

/// The ids of the animations of `doc_key`: those of `node`, or every one when
/// it names no node (`document.getAnimations()`).
pub fn animations(doc_key: usize, node: Option<NodeId>) -> Vec<u64> {
    STATE.with(|s| {
        s.borrow()
            .animations
            .iter()
            .filter(|r| r.doc_key == doc_key && node.map_or(true, |n| r.node == n))
            .map(|r| r.id)
            .collect()
    })
}

/// `Animation.playState`: `running`, `paused`, `finished` or `idle`.
pub fn play_state(id: u64) -> &'static str {
    STATE.with(|s| {
        let s = s.borrow();
        let Some(r) = s.animations.iter().find(|r| r.id == id) else {
            return "idle";
        };
        if r.paused_at.is_some() {
            "paused"
        } else if r.finished || after_end(r, s.now) {
            "finished"
        } else {
            "running"
        }
    })
}

/// `Animation.finish()`: the playhead moves to the end of the interval.
pub fn finish(id: u64) {
    STATE.with(|s| {
        if let Some(r) = s.borrow_mut().animations.iter_mut().find(|r| r.id == id) {
            r.finished = true;
            r.paused_at = None;
        }
    });
}

/// `Animation.cancel()`: the animation is gone, and the element keeps only its
/// own style.
pub fn cancel(id: u64) {
    STATE.with(|s| {
        s.borrow_mut().animations.retain(|r| r.id != id);
    });
}

/// `Animation.pause()`: the playhead stops where the last frame left it.
pub fn pause(id: u64) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let now = s.now;
        if let Some(r) = s.animations.iter_mut().find(|r| r.id == id) {
            if r.paused_at.is_none() && !r.finished {
                r.paused_at = Some(local_time(r, now));
            }
        }
    });
}

/// `Animation.play()`: a paused animation continues from its playhead.
pub fn play(id: u64) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let now = s.now;
        if let Some(r) = s.animations.iter_mut().find(|r| r.id == id) {
            if let Some(paused) = r.paused_at.take() {
                r.start = Some(now - paused);
            }
            r.finished = false;
        }
    });
}

/// Sample every animation at `now` (ms on the style clock): the value each
/// element shows this frame, ready for the cascade.
///
/// One entry per element, holding every property of every animation on it; a
/// later animation wins over an earlier one for the same property.
pub fn tick(now: f32) -> HashMap<NodeId, Vec<(String, Value)>> {
    let mut out: HashMap<NodeId, Vec<(String, Value)>> = HashMap::new();
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.now = now;
        for r in s.animations.iter_mut() {
            if r.start.is_none() {
                r.start = Some(now);
            }
            let t = local_time(r, now);
            if let Some(values) = values_at(&r.keyframes, &r.options, t) {
                out.entry(r.node).or_default().extend(values);
            }
        }
    });
    out
}

/// Whether an animation still has frames to play. The page draws the next frame
/// while this answers `true`, and stops when it answers `false`; a finished
/// animation that fills keeps its value without needing a frame.
pub fn has_running() -> bool {
    STATE.with(|s| {
        let s = s.borrow();
        s.animations
            .iter()
            .any(|r| r.paused_at.is_none() && !r.finished && !after_end(r, s.now))
    })
}

/// Forget every animation. A fresh page calls this: its node ids repeat the
/// previous page's, so an animation from a document that no longer exists would
/// paint one wrong frame.
pub fn clear() {
    STATE.with(|s| *s.borrow_mut() = State::default());
}

/// The playhead of `r`, in ms from its start: before the delay while it is
/// negative, at the end once `finish()` was called.
fn local_time(r: &Record, now: f32) -> f32 {
    if r.finished {
        return end_of_active(r);
    }
    if let Some(paused) = r.paused_at {
        return paused;
    }
    match r.start {
        Some(start) => now - start,
        None => 0.0,
    }
}

/// The delay plus the active interval, in ms.
fn end_of_active(r: &Record) -> f32 {
    r.options.delay + r.options.duration.max(0.0) * r.options.iterations.max(0.0)
}

/// Whether the playhead is past the active interval: no frame needed.
fn after_end(r: &Record, now: f32) -> bool {
    local_time(r, now) >= end_of_active(r)
}

/// Keyframes in offset order; a list the page left unsorted still samples in
/// the order the offsets name.
fn sorted(mut keyframes: Vec<Keyframe>) -> Vec<Keyframe> {
    keyframes.sort_by(|a, b| a.offset.total_cmp(&b.offset));
    keyframes
}
