//! CSS transitions: a property that changes between two cascades walks to its
//! new value over the transition's duration instead of jumping.
//!
//! The cascade computes the target value exactly as before. This module compares
//! that value with the one the previous cascade left, and writes the
//! interpolated value back into the style before the walk returns. Layout and
//! paint therefore need no change: they read a computed style, and a transition
//! is a computed style that moves over time.
//!
//! The clock is the same `ANIM_MS` value `@keyframes` uses (`cascade.rs` sets it
//! from the page's frame boundary, and a caller that owns time can pin it with
//! [`set_anim_time_override`]). A host that keeps drawing frames while
//! [`has_running_transitions`] answers `true` gets the steps for free.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use swiftforge_dom::NodeId;

use crate::computed::{value_to_css, ComputedStyle};
use crate::value::{LengthUnit, Value};

/// A host-provided clock (ms). `None` means "read `ANIM_MS`", which the page
/// sets at every frame boundary.
thread_local! {
    static OVERRIDE_MS: Cell<Option<f32>> = const { Cell::new(None) };
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// Pin the transition clock, or hand it back to `ANIM_MS` with `None`.
///
/// A test that renders a page at controlled instants uses this; a normal page
/// never calls it, so its transitions follow the frame clock.
pub fn set_anim_time_override(ms: Option<f32>) {
    OVERRIDE_MS.with(|c| c.set(ms));
}

/// Whether a caller pinned the clock.
pub fn anim_time_overridden() -> bool {
    OVERRIDE_MS.with(|c| c.get().is_some())
}

/// The clock a transition reads: the pinned one, or the frame clock. The page
/// hands the same reading to a Web Animation (ADR 0081).
pub fn clock() -> f32 {
    OVERRIDE_MS
        .with(|c| c.get())
        .unwrap_or_else(crate::cascade::anim_time)
}

/// The properties a `transition: all` watches.
///
/// The map holds every property the cascade applied, including the ones this
/// engine does not interpolate (a shorthand blob), so `all` reads a fixed list
/// of the properties that do move. A property that is absent from a style is
/// simply skipped.
const ANIMATABLE: &[&str] = &[
    "background-color",
    "border-bottom-color",
    "border-bottom-width",
    "border-left-color",
    "border-left-width",
    "border-right-color",
    "border-right-width",
    "border-top-color",
    "border-top-width",
    "bottom",
    "color",
    "filter",
    "font-size",
    "height",
    "left",
    "letter-spacing",
    "line-height",
    "margin-bottom",
    "margin-left",
    "margin-right",
    "margin-top",
    "max-height",
    "max-width",
    "min-height",
    "min-width",
    "opacity",
    "outline-color",
    "padding-bottom",
    "padding-left",
    "padding-right",
    "padding-top",
    "right",
    "top",
    "width",
    "word-spacing",
];

/// One running transition: where it came from, where it goes and when it began.
#[derive(Debug, Clone)]
struct Running {
    from: Value,
    to: Value,
    /// Animation clock reading (ms) when the change was first seen.
    start: f32,
    duration: f32,
    delay: f32,
    easing: String,
}

/// The per-node state: what is running, and what the last cascade left, so a
/// change can be noticed at all.
#[derive(Default)]
struct State {
    runs: HashMap<u32, HashMap<String, Running>>,
    last: HashMap<u32, HashMap<String, Value>>,
    /// The document this state belongs to. Node ids repeat from one document to
    /// the next, so a page that replaces another must not inherit its rows.
    document: usize,
}

/// One element's transition declaration.
#[derive(Default)]
struct Spec {
    /// The properties to watch, or `all`.
    properties: Vec<String>,
    duration: f32,
    delay: f32,
    easing: String,
}

/// Apply the transitions of one element, writing the running value into `style`.
///
/// Called once per element at the end of the cascade, after every other stage
/// has set the target value.
pub(crate) fn apply(id: NodeId, style: &mut ComputedStyle) {
    let Some(spec) = spec(style).filter(|s| !s.properties.is_empty()) else {
        forget(id);
        return;
    };
    let now = clock();
    let key = id.0;
    let names: Vec<String> = if spec.properties.iter().any(|p| p == "all") {
        ANIMATABLE.iter().map(|name| name.to_string()).collect()
    } else {
        spec.properties.clone()
    };
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        for name in names {
            let Some(target) = style.get(&name).cloned() else {
                continue;
            };
            let previous = state
                .last
                .get(&key)
                .and_then(|values| values.get(&name))
                .cloned();
            // Remember the target, not the value written below: the next frame
            // must compare against what the sheet asked for, or a running
            // transition would restart itself on every frame.
            state
                .last
                .entry(key)
                .or_default()
                .insert(name.clone(), target.clone());
            let running = state.runs.get(&key).and_then(|runs| runs.get(&name)).cloned();
            if let Some(run) = running {
                if run.to == target {
                    let progress = progress(&run, now);
                    if progress >= 1.0 {
                        style.set(&name, target);
                        if let Some(runs) = state.runs.get_mut(&key) {
                            runs.remove(&name);
                        }
                    } else {
                        style.set(&name, interpolate(&run.from, &target, progress));
                    }
                    continue;
                }
                // The target moved again mid-flight: walk from where the value
                // is on screen now, as a browser does.
                let from = value_now(&run, now);
                let run = Running {
                    from,
                    to: target,
                    start: now,
                    duration: spec.duration,
                    delay: spec.delay,
                    easing: spec.easing.clone(),
                };
                write(style, &name, &run, now);
                state.runs.entry(key).or_default().insert(name, run);
                continue;
            }
            let Some(from) = previous else {
                continue; // first cascade of this element: nothing to move from
            };
            if from == target {
                continue;
            }
            let run = Running {
                from,
                to: target,
                start: now,
                duration: spec.duration,
                delay: spec.delay,
                easing: spec.easing.clone(),
            };
            write(style, &name, &run, now);
            state.runs.entry(key).or_default().insert(name, run);
        }
    });
}

/// Drop every transition row for one element: it declares no transition any
/// more, so nothing may keep moving.
fn forget(id: NodeId) {
    let key = id.0;
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.runs.remove(&key);
        state.last.remove(&key);
    });
}

/// Start a cascade of `document`, forgetting the rows of a previous document.
///
/// The identity is the document's own address: a new document has new node ids
/// that happen to repeat, and a transition from a page that no longer exists
/// would paint one wrong frame.
pub(crate) fn begin(document: usize) {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        if state.document != document {
            state.runs.clear();
            state.last.clear();
            state.document = document;
        }
    });
}

/// Drop the rows of nodes the last cascade did not visit.
///
/// A page that removes a card must not keep its transition rows for ever. The
/// cascade knows every element it styled, so it hands that set here.
pub(crate) fn prune(seen: &[NodeId]) {
    let live: std::collections::HashSet<u32> = seen.iter().map(|id| id.0).collect();
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.runs.retain(|node, _| live.contains(node));
        state.last.retain(|node, _| live.contains(node));
    });
}

/// Whether a transition is still walking to its value.
///
/// A host draws a frame while this answers `true`, and stops when it answers
/// `false`: the page then becomes idle again, as before any transition existed.
///
/// A row stays until the cascade that reads it is finalised, which costs one
/// frame at the end: the frame that drops the row is also the frame that has to
/// paint the target value, and a host that stopped drawing one frame early would
/// leave the last painted colour short of the target.
pub fn has_running_transitions() -> bool {
    STATE.with(|state| !state.borrow().runs.is_empty())
}

/// Forget every running transition and every remembered value.
///
/// A new document has no past to transition from, so its first cascade must not
/// see the rows of the page it replaces.
pub fn clear() {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.runs.clear();
        state.last.clear();
        state.document = 0;
    });
}

/// Where a transition stands: 0 = still at `from`, 1 = arrived.
fn progress(run: &Running, now: f32) -> f32 {
    if run.duration <= 0.0 {
        return 1.0;
    }
    let t = (now - run.start - run.delay) / run.duration;
    crate::cascade::ease(Some(&run.easing), t.clamp(0.0, 1.0))
}

/// The value a running transition shows right now.
fn value_now(run: &Running, now: f32) -> Value {
    let progress = progress(run, now);
    if progress >= 1.0 {
        run.to.clone()
    } else if progress <= 0.0 {
        run.from.clone()
    } else {
        interpolate(&run.from, &run.to, progress)
    }
}

/// Write one transition's current value into the style.
fn write(style: &mut ComputedStyle, name: &str, run: &Running, now: f32) {
    style.set(name, value_now(run, now));
}

/// Read the transition declaration of one element.
fn spec(style: &ComputedStyle) -> Option<Spec> {
    let mut spec = Spec {
        easing: "ease".to_string(),
        ..Spec::default()
    };
    if let Some(value) = style.get("transition") {
        parse_shorthand(&value_to_css(value), &mut spec);
    }
    // A longhand wins over what the shorthand said for its own part.
    if let Some(value) = style.get("transition-property") {
        let properties = properties(&value_to_css(value));
        if !properties.is_empty() {
            spec.properties = properties;
        }
    }
    if let Some(value) = style.get("transition-duration") {
        if let Some(ms) = first_time(&value_to_css(value)) {
            spec.duration = ms;
        }
    }
    if let Some(value) = style.get("transition-delay") {
        if let Some(ms) = first_time(&value_to_css(value)) {
            spec.delay = ms;
        }
    }
    if let Some(value) = style.get("transition-timing-function") {
        let text = value_to_css(value);
        let first = text.split(',').next().unwrap_or("").trim();
        if !first.is_empty() {
            spec.easing = first.to_string();
        }
    }
    Some(spec)
}

/// `transition: color 200ms ease-in` — one or more comma-separated parts.
///
/// The parts are read for their properties, and the first duration, delay and
/// timing function apply to all of them. CSS can name a different duration per
/// property; this engine keeps one, which is what a single-property transition
/// (the common case) writes anyway.
fn parse_shorthand(text: &str, spec: &mut Spec) {
    for part in split_top_level(text) {
        let mut times: Vec<f32> = Vec::new();
        for token in part.split_whitespace() {
            if let Some(ms) = time_ms(token) {
                times.push(ms);
                continue;
            }
            let lower = token.to_ascii_lowercase();
            if is_easing(&lower) {
                spec.easing = lower;
            } else if lower == "none" {
                // `transition: none` cancels everything.
                spec.properties.clear();
                return;
            } else if !lower.is_empty() {
                spec.properties.push(lower);
            }
        }
        if let Some(duration) = times.first() {
            spec.duration = *duration;
        }
        if let Some(delay) = times.get(1) {
            spec.delay = *delay;
        }
    }
}

/// The `transition-property` list, one name per entry.
fn properties(text: &str) -> Vec<String> {
    split_top_level(text)
        .iter()
        .map(|part| part.trim().to_ascii_lowercase())
        .filter(|name| !name.is_empty() && name != "none")
        .collect()
}

/// Split a comma-separated list, but not inside parentheses: a
/// `cubic-bezier(0.4, 0, 0.2, 1)` is one value.
fn split_top_level(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut depth = 0i32;
    for c in text.chars() {
        match c {
            '(' => {
                depth += 1;
                current.push(c);
            }
            ')' => {
                depth -= 1;
                current.push(c);
            }
            ',' if depth == 0 => {
                parts.push(std::mem::take(&mut current));
            }
            _ => current.push(c),
        }
    }
    if !current.trim().is_empty() {
        parts.push(current);
    }
    parts
}

/// The first time in a comma-separated duration or delay list, in ms.
fn first_time(text: &str) -> Option<f32> {
    text.split(',').find_map(|part| time_ms(part.trim()))
}

/// A CSS time in ms: `200ms`, `0.2s`, or a bare number (already ms).
fn time_ms(token: &str) -> Option<f32> {
    let token = token.trim();
    if let Some(ms) = token.strip_suffix("ms") {
        return ms.trim().parse().ok();
    }
    if let Some(seconds) = token.strip_suffix('s') {
        return seconds.trim().parse::<f32>().ok().map(|s| s * 1000.0);
    }
    token.parse::<f32>().ok()
}

/// Whether a token names a timing function.
fn is_easing(token: &str) -> bool {
    matches!(
        token,
        "linear" | "ease" | "ease-in" | "ease-out" | "ease-in-out" | "step-start" | "step-end"
    ) || token.starts_with("cubic-bezier(")
        || token.starts_with("steps(")
        || token.starts_with("linear(")
}

/// Interpolate two values at `f` (0 = `from`, 1 = `to`).
///
/// Colours, numbers and lengths move. Two lengths of the same unit keep it; a
/// mix of `px`/`em`/`rem` resolves through the fixed 16px root, and a
/// percentage only interpolates against another percentage. Every other pair is
/// discrete: it shows `from` until halfway, then `to`, which is what CSS does
/// with a value it cannot interpolate.
pub fn interpolate(from: &Value, to: &Value, f: f32) -> Value {
    if let (Some(a), Some(b)) = (rgba(from), rgba(to)) {
        let mix = |x: u8, y: u8| {
            (x as f32 + (y as f32 - x as f32) * f)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        let alpha = a.3 + (b.3 - a.3) * f;
        let (r, g, bl) = (mix(a.0, b.0), mix(a.1, b.1), mix(a.2, b.2));
        if alpha >= 0.999 {
            return Value::Color(r, g, bl);
        }
        // `ColorA` carries the colour already composited over white, the way
        // the rest of the engine stores a translucent colour.
        let over = |c: u8| (c as f32 * alpha + 255.0 * (1.0 - alpha)).round().clamp(0.0, 255.0) as u8;
        return Value::ColorA(over(r), over(g), over(bl), alpha);
    }
    match (from, to) {
        (Value::Number(x), Value::Number(y)) => Value::Number(x + (y - x) * f),
        (Value::Length(x, unit), Value::Length(y, other)) if unit == other => {
            Value::Length(x + (y - x) * f, *unit)
        }
        (Value::Length(x, unit), Value::Length(y, other)) => {
            match (px(*x, *unit), px(*y, *other)) {
                (Some(a), Some(b)) => Value::Length(a + (b - a) * f, LengthUnit::Px),
                _ => discrete(from, to, f),
            }
        }
        _ => discrete(from, to, f),
    }
}

/// A length in px, for a unit that has a fixed size. A percentage has none
/// without its container, so it cannot be mixed with another unit.
fn px(n: f32, unit: LengthUnit) -> Option<f32> {
    match unit {
        LengthUnit::Px => Some(n),
        LengthUnit::Em | LengthUnit::Rem => Some(n * 16.0),
        LengthUnit::Percent => None,
    }
}

/// The value to show for a pair CSS does not interpolate.
fn discrete(from: &Value, to: &Value, f: f32) -> Value {
    if f >= 0.5 {
        to.clone()
    } else {
        from.clone()
    }
}

/// A colour as RGBA, with `transparent` read as transparent black: fading a
/// colour out to `transparent` is the most common transition there is.
fn rgba(value: &Value) -> Option<(u8, u8, u8, f32)> {
    if matches!(value, Value::NamedColor(crate::value::NamedColor::Transparent)) {
        return Some((0, 0, 0, 0.0));
    }
    value.to_rgba()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Why: `transparent` is stored as a named colour with no RGB, so a colour
    /// fading out to it would have no endpoint to interpolate to.
    #[test]
    fn a_colour_fades_towards_transparent() {
        let red = Value::NamedColor(crate::value::NamedColor::Red);
        let clear = Value::NamedColor(crate::value::NamedColor::Transparent);
        let Value::ColorA(_, _, _, alpha) = interpolate(&red, &clear, 0.5) else {
            panic!("a half-faded red must stay translucent");
        };
        assert!((alpha - 0.5).abs() < 0.01, "alpha 0.5, got {alpha}");
    }

    /// Why: a length pair in the same unit must keep that unit, or a `%` width
    /// would be rewritten as pixels the layout then reads differently.
    #[test]
    fn a_length_keeps_its_unit() {
        let from = Value::Length(0.0, LengthUnit::Percent);
        let to = Value::Length(100.0, LengthUnit::Percent);
        assert_eq!(
            interpolate(&from, &to, 0.5),
            Value::Length(50.0, LengthUnit::Percent)
        );
    }

    /// Why: a value with no numeric meaning must not be made up.
    #[test]
    fn a_pair_that_cannot_interpolate_flips_at_halfway() {
        let from = Value::Ident("block".to_string());
        let to = Value::Ident("flex".to_string());
        assert_eq!(interpolate(&from, &to, 0.4), from);
        assert_eq!(interpolate(&from, &to, 0.6), to);
    }
}
