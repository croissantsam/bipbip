//! `IntersectionObserver` and `ResizeObserver`.
//!
//! Geometry has exactly one source: the boxes the **host** laid out and painted
//! ([`LayoutSnapshot`], published with [`WebContext::set_layout_snapshot`]). The
//! web API never runs a second cascade or layout: that would diverge from the
//! painted frame — a `<style>` blocked by `style-src`, an external sheet, a
//! `matchMedia` branch the renderer resolved, a scroll translation — and report
//! rectangles no one can see. Without a snapshot (a host that never renders, or
//! a test that supplies no boxes) observers report nothing rather than guess.
//!
//! A flush is skipped while the host's snapshot revision is unchanged, so an
//! idle document costs one comparison per pump; re-publishing a revision is how
//! a host says "the frame moved" (a render, a scroll, a resize).
//!
//! Element `root` and percentage `rootMargin` are not modelled: the root is
//! always the viewport from the snapshot, and margins are read in px.
//!
//! Entries are delivered by [`WebContext::flush_observers`], which the event
//! loop calls at the end of every pump: the callback runs with
//! `(entries, observer)` as a browser would queue it, but synchronously inside
//! the flush. A record therefore never waits for a delivery and `takeRecords()`
//! always returns `[]` (documented in `docs/standards/js.md`).

use std::collections::HashMap;
use std::rc::Rc;

use swiftforge_dom::NodeId;
use swiftforge_js::{Error, Function, Interpreter, Value};

use crate::context::WebState;
use crate::dom::{unwrap_doc_key, unwrap_node};
use crate::WebContext;

/// An observed node: its document key and node id.
type Observed = (usize, NodeId);

/// A border-box rectangle in document coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
struct BoxRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

/// One laid-out box, in document coordinates, as the host's layout computed it.
#[derive(Clone, Copy, Debug)]
pub struct LayoutBoxRect {
    /// Document the node belongs to (0 = the page's own document).
    pub document: usize,
    pub node: NodeId,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// The layout the host painted: every box it drew, the viewport, the scroll
/// offset, and a revision that changes whenever the frame moves.
#[derive(Clone)]
pub struct LayoutSnapshot {
    pub revision: u64,
    pub viewport: (f32, f32),
    pub scroll: (f32, f32),
    boxes: Rc<HashMap<(usize, NodeId), BoxRect>>,
}

impl LayoutSnapshot {
    pub fn new(
        revision: u64,
        viewport: (f32, f32),
        scroll: (f32, f32),
        boxes: Vec<LayoutBoxRect>,
    ) -> Self {
        let boxes = boxes
            .into_iter()
            .map(|b| {
                (
                    (b.document, b.node),
                    BoxRect {
                        x: b.x,
                        y: b.y,
                        w: b.width,
                        h: b.height,
                    },
                )
            })
            .collect();
        LayoutSnapshot {
            revision,
            viewport,
            scroll,
            boxes: Rc::new(boxes),
        }
    }

    /// The painted size of a node's box, if the host laid it out.
    pub(crate) fn box_size(&self, doc_key: usize, node: NodeId) -> Option<(f32, f32)> {
        self.boxes.get(&(doc_key, node)).map(|b| (b.w, b.h))
    }
}

/// Registered observers, drained by [`WebContext::flush_observers`].
#[derive(Default)]
pub struct ObserverRegistry {
    intersection: Vec<IntersectionRegistration>,
    resize: Vec<ResizeRegistration>,
    next_id: u64,
    /// Snapshot revision the last flush consumed: an unchanged revision means an
    /// unchanged frame, and the flush costs one comparison. `None` forces the
    /// next flush, which is what an `observe`/`unobserve` does so a target is
    /// reported even when the frame did not move.
    flushed_revision: Option<u64>,
}

struct IntersectionRegistration {
    id: u64,
    observer: Value,
    callback: Value,
    targets: Vec<Observed>,
    /// Sorted thresholds in `[0, 1]`; the default is `[0]`.
    thresholds: Vec<f64>,
    /// `top right bottom left`, in px.
    root_margin: [f32; 4],
    /// Last delivered `(isIntersecting, threshold bucket)` per target; absent
    /// until the target has been reported once.
    last: HashMap<Observed, (bool, usize)>,
}

struct ResizeRegistration {
    id: u64,
    observer: Value,
    callback: Value,
    targets: Vec<Observed>,
    /// Last delivered border-box size per target.
    last: HashMap<Observed, (f32, f32)>,
}

impl ObserverRegistry {
    fn new_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }
}

impl WebContext {
    /// Publish the layout the host just painted.
    ///
    /// This is the observers' only source of geometry. A render, a scroll or a
    /// resize publishes a new `revision`; an unchanged revision lets a flush
    /// return after one comparison.
    pub fn set_layout_snapshot(&self, snapshot: LayoutSnapshot) {
        *self.state.layout.borrow_mut() = Some(snapshot);
    }

    /// The viewport the host lays the page out for. `getComputedStyle` answers
    /// a block element's width from it while no boxes are published yet (a page
    /// that renders in its first script, before the first redraw).
    pub fn set_viewport(&self, width: f32, height: f32) {
        self.state.viewport.set((width, height));
    }

    /// Deliver observer entries from the host's latest layout.
    ///
    /// Called by the event loop after every pump; a host that renders should
    /// call it itself after publishing a snapshot (render, scroll, resize) so a
    /// callback sees the frame that is on screen.
    pub fn flush_observers(&self, interp: &mut Interpreter) -> swiftforge_js::Result<()> {
        let state = &*self.state;
        let Some(snapshot) = state.layout.borrow().clone() else {
            // No host layout: no geometry to report, and no guessing.
            return Ok(());
        };

        // Build every entry under the registry borrow, then drop it before
        // invoking callbacks: a callback may call `observe`/`disconnect`.
        let deliveries: Vec<(Value, Value, Vec<Value>)> = {
            let mut registry = state.observers.borrow_mut();
            if registry.flushed_revision == Some(snapshot.revision) {
                return Ok(());
            }
            registry.flushed_revision = Some(snapshot.revision);

            let mut deliveries: Vec<(Value, Value, Vec<Value>)> = Vec::new();
            let time = state.perf_start.elapsed().as_secs_f64() * 1000.0;
            let root = BoxRect {
                x: snapshot.scroll.0,
                y: snapshot.scroll.1,
                w: snapshot.viewport.0,
                h: snapshot.viewport.1,
            };
            let none = BoxRect {
                x: 0.0,
                y: 0.0,
                w: 0.0,
                h: 0.0,
            };
            for reg in registry.intersection.iter_mut() {
                let root = expand(root, reg.root_margin);
                let mut entries = Vec::new();
                for &(key, node) in &reg.targets {
                    let rect = snapshot.boxes.get(&(key, node)).copied().unwrap_or(none);
                    let hit = intersect(rect, root);
                    let ratio = ratio(rect, hit);
                    let bucket = reg.thresholds.iter().filter(|t| ratio > 0.0 && ratio >= **t).count();
                    let intersecting = hit.w > 0.0 && hit.h > 0.0;
                    let state_now = (intersecting, bucket);
                    if reg.last.get(&(key, node)) == Some(&state_now) {
                        continue;
                    }
                    reg.last.insert((key, node), state_now);
                    let target = self.wrap(key, node);
                    let entry = intersection_entry(target, rect, hit, root, ratio, intersecting, time);
                    entries.push(entry);
                }
                if !entries.is_empty() {
                    deliveries.push((reg.callback.clone(), reg.observer.clone(), entries));
                }
            }
            for reg in registry.resize.iter_mut() {
                let mut entries = Vec::new();
                for &(key, node) in &reg.targets {
                    let rect = snapshot.boxes.get(&(key, node)).copied().unwrap_or(none);
                    if reg.last.get(&(key, node)) == Some(&(rect.w, rect.h)) {
                        continue;
                    }
                    reg.last.insert((key, node), (rect.w, rect.h));
                    let target = self.wrap(key, node);
                    let entry = resize_entry(target, rect);
                    entries.push(entry);
                }
                if !entries.is_empty() {
                    deliveries.push((reg.callback.clone(), reg.observer.clone(), entries));
                }
            }
            deliveries
        };

        for (callback, observer, entries) in deliveries {
            interp.invoke(observer.clone(), callback, vec![Value::array(entries), observer])?;
            interp.drain_microtasks()?;
        }
        Ok(())
    }

    /// Whether any observer is registered (diagnostics and tests).
    pub fn has_observers(&self) -> bool {
        let registry = self.state.observers.borrow();
        !registry.intersection.is_empty() || !registry.resize.is_empty()
    }
}

/// Install `IntersectionObserver` and `ResizeObserver` on the global object.
pub(crate) fn install(interp: &mut Interpreter, state: &Rc<WebState>) {
    let global = interp.global();
    let state_io = state.clone();
    global.borrow_mut().define(
        "IntersectionObserver".to_string(),
        Value::Function(Rc::new(Function::Native(Box::new(move |_it, _this, args| {
            let callback = args.first().cloned().unwrap_or(Value::Undefined);
            if !matches!(callback, Value::Function(_)) {
                return Err(Error::new(
                    "TypeError: IntersectionObserver requires a callback function",
                ));
            }
            let options = args.get(1).cloned().unwrap_or(Value::Undefined);
            let thresholds = thresholds_option(&options)?;
            let margin = root_margin_option(&options)?;
            let id = state_io.observers.borrow_mut().new_id();

            let inst = Value::object();
            inst.as_object().borrow_mut().set("root", Value::Null);
            inst.as_object().borrow_mut().set(
                "rootMargin",
                Value::string(margin.map(|m| format!("{}px {}px {}px {}px", m[0], m[1], m[2], m[3])).unwrap_or_default()),
            );
            inst.as_object().borrow_mut().set(
                "thresholds",
                Value::array(thresholds.iter().map(|t| Value::Number(*t)).collect()),
            );

            let observe_state = state_io.clone();
            inst.as_object().borrow_mut().set(
                "observe",
                Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, a| {
                    let target = a.first().cloned().unwrap_or(Value::Undefined);
                    let observed = as_observed(&target, "IntersectionObserver")?;
                    let mut registry = observe_state.observers.borrow_mut();
                    registry.flushed_revision = None;
                    let Some(reg) = registry.intersection.iter_mut().find(|r| r.id == id) else {
                        return Ok(Value::Undefined);
                    };
                    // Re-observing reports the target again, as a browser does.
                    reg.last.remove(&observed);
                    if !reg.targets.contains(&observed) {
                        reg.targets.push(observed);
                    }
                    Ok(Value::Undefined)
                })))),
            );

            let unobserve_state = state_io.clone();
            inst.as_object().borrow_mut().set(
                "unobserve",
                Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, a| {
                    let target = a.first().cloned().unwrap_or(Value::Undefined);
                    if let Some(observed) = as_observed_opt(&target) {
                        let mut registry = unobserve_state.observers.borrow_mut();
                        registry.flushed_revision = None;
                        if let Some(reg) = registry.intersection.iter_mut().find(|r| r.id == id) {
                            reg.targets.retain(|t| *t != observed);
                            reg.last.remove(&observed);
                        }
                    }
                    Ok(Value::Undefined)
                })))),
            );

            let disconnect_state = state_io.clone();
            inst.as_object().borrow_mut().set(
                "disconnect",
                Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                    let mut registry = disconnect_state.observers.borrow_mut();
                    registry.flushed_revision = None;
                    registry.intersection.retain(|r| r.id != id);
                    Ok(Value::Undefined)
                })))),
            );

            // A flush delivers in the same step, so no record is ever waiting
            // here (`js.md` documents the difference from a browser).
            inst.as_object().borrow_mut().set(
                "takeRecords",
                Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                    Ok(Value::array(Vec::new()))
                })))),
            );

            state_io.observers.borrow_mut().intersection.push(IntersectionRegistration {
                id,
                observer: inst.clone(),
                callback,
                targets: Vec::new(),
                thresholds,
                root_margin: margin.unwrap_or([0.0; 4]),
                last: HashMap::new(),
            });
            Ok(inst)
        })))),
    );

    let state_ro = state.clone();
    global.borrow_mut().define(
        "ResizeObserver".to_string(),
        Value::Function(Rc::new(Function::Native(Box::new(move |_it, _this, args| {
            let callback = args.first().cloned().unwrap_or(Value::Undefined);
            if !matches!(callback, Value::Function(_)) {
                return Err(Error::new(
                    "TypeError: ResizeObserver requires a callback function",
                ));
            }
            let id = state_ro.observers.borrow_mut().new_id();
            let inst = Value::object();

            let observe_state = state_ro.clone();
            inst.as_object().borrow_mut().set(
                "observe",
                Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, a| {
                    let target = a.first().cloned().unwrap_or(Value::Undefined);
                    let observed = as_observed(&target, "ResizeObserver")?;
                    let mut registry = observe_state.observers.borrow_mut();
                    registry.flushed_revision = None;
                    if let Some(reg) = registry.resize.iter_mut().find(|r| r.id == id) {
                        reg.last.remove(&observed);
                        if !reg.targets.contains(&observed) {
                            reg.targets.push(observed);
                        }
                    }
                    Ok(Value::Undefined)
                })))),
            );

            let unobserve_state = state_ro.clone();
            inst.as_object().borrow_mut().set(
                "unobserve",
                Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, a| {
                    let target = a.first().cloned().unwrap_or(Value::Undefined);
                    if let Some(observed) = as_observed_opt(&target) {
                        let mut registry = unobserve_state.observers.borrow_mut();
                        registry.flushed_revision = None;
                        if let Some(reg) = registry.resize.iter_mut().find(|r| r.id == id) {
                            reg.targets.retain(|t| *t != observed);
                            reg.last.remove(&observed);
                        }
                    }
                    Ok(Value::Undefined)
                })))),
            );

            let disconnect_state = state_ro.clone();
            inst.as_object().borrow_mut().set(
                "disconnect",
                Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                    let mut registry = disconnect_state.observers.borrow_mut();
                    registry.flushed_revision = None;
                    registry.resize.retain(|r| r.id != id);
                    Ok(Value::Undefined)
                })))),
            );

            state_ro.observers.borrow_mut().resize.push(ResizeRegistration {
                id,
                observer: inst.clone(),
                callback,
                targets: Vec::new(),
                last: HashMap::new(),
            });
            Ok(inst)
        })))),
    );
}

/// `(doc_key, node)` for an element argument, or a `TypeError` naming the API.
fn as_observed(target: &Value, api: &str) -> swiftforge_js::Result<Observed> {
    as_observed_opt(target)
        .ok_or_else(|| Error::new(format!("TypeError: {api}.observe requires an element")))
}

fn as_observed_opt(target: &Value) -> Option<Observed> {
    Some((unwrap_doc_key(target), unwrap_node(target)?))
}

/// Whether `v` is a JS array (arrays are objects tagged `Array`).
fn is_array(v: &Value) -> bool {
    matches!(v, Value::Object(o) if o.borrow().class == "Array")
}

/// `options.threshold`: a number or an array of numbers in `[0, 1]`, default `[0]`.
fn thresholds_option(options: &Value) -> swiftforge_js::Result<Vec<f64>> {
    let raw = option_field(options, "threshold");
    let values: Vec<f64> = match raw {
        None | Some(Value::Undefined) => vec![0.0],
        Some(Value::Number(n)) => vec![n],
        Some(v) if is_array(&v) => array_elements(&v).iter().map(number).collect(),
        Some(_) => return Err(Error::new("TypeError: threshold must be a number or an array")),
    };
    if values.iter().any(|t| !(0.0..=1.0).contains(t)) {
        return Err(Error::new("RangeError: threshold must be between 0 and 1"));
    }
    let mut thresholds = values;
    thresholds.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    Ok(thresholds)
}

/// `options.rootMargin`: `"10px 20px"` (1–4 px values, CSS order), else none.
fn root_margin_option(options: &Value) -> swiftforge_js::Result<Option<[f32; 4]>> {
    let raw = option_field(options, "rootMargin");
    let text = match raw {
        None | Some(Value::Undefined) => return Ok(None),
        Some(v) => v.to_string(),
    };
    let parts: Vec<f32> = text
        .split_ascii_whitespace()
        .filter_map(|p| p.strip_suffix("px").or(Some(p)))
        .filter_map(|p| p.trim().parse::<f32>().ok())
        .collect();
    if parts.is_empty() || parts.len() > 4 {
        return Err(Error::new("TypeError: rootMargin must be one to four px values"));
    }
    // CSS shorthand: one value applies to all sides, two to vertical/horizontal,
    // three to top/horizontal/bottom.
    let [top, right, bottom, left] = match parts.len() {
        1 => [parts[0]; 4],
        2 => [parts[0], parts[1], parts[0], parts[1]],
        3 => [parts[0], parts[1], parts[2], parts[1]],
        _ => [parts[0], parts[1], parts[2], parts[3]],
    };
    Ok(Some([top, right, bottom, left]))
}

/// One field of an options object, cloned out of the borrow.
fn option_field(options: &Value, name: &str) -> Option<Value> {
    match options {
        Value::Object(o) => {
            let o = o.borrow();
            o.get(name).cloned()
        }
        _ => None,
    }
}

fn array_elements(v: &Value) -> Vec<Value> {
    match v {
        Value::Object(o) => o.borrow().elements.clone(),
        _ => Vec::new(),
    }
}

fn number(v: &Value) -> f64 {
    match v {
        Value::Number(n) => *n,
        other => other.to_string().parse::<f64>().unwrap_or(0.0),
    }
}

fn intersect(a: BoxRect, b: BoxRect) -> BoxRect {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let right = (a.x + a.w).min(b.x + b.w);
    let bottom = (a.y + a.h).min(b.y + b.h);
    BoxRect {
        x,
        y,
        w: (right - x).max(0.0),
        h: (bottom - y).max(0.0),
    }
}

/// Intersection ratio, 1 for a zero-area target that is inside the root.
fn ratio(bounding: BoxRect, hit: BoxRect) -> f64 {
    let area = (bounding.w * bounding.h) as f64;
    let covered = (hit.w * hit.h) as f64;
    if area > 0.0 {
        (covered / area).clamp(0.0, 1.0)
    } else if hit.w > 0.0 && hit.h > 0.0 {
        1.0
    } else {
        0.0
    }
}

fn rect_value(rect: BoxRect) -> Value {
    let out = Value::object();
    {
        let mut o = out.as_object().borrow_mut();
        o.set("x", Value::Number(rect.x as f64));
        o.set("y", Value::Number(rect.y as f64));
        o.set("top", Value::Number(rect.y as f64));
        o.set("left", Value::Number(rect.x as f64));
        o.set("right", Value::Number((rect.x + rect.w) as f64));
        o.set("bottom", Value::Number((rect.y + rect.h) as f64));
        o.set("width", Value::Number(rect.w as f64));
        o.set("height", Value::Number(rect.h as f64));
    }
    out
}

fn intersection_entry(
    target: Value,
    bounding: BoxRect,
    hit: BoxRect,
    root: BoxRect,
    ratio: f64,
    is_intersecting: bool,
    time: f64,
) -> Value {
    let entry = Value::object();
    {
        let mut o = entry.as_object().borrow_mut();
        o.set("target", target);
        o.set("boundingClientRect", rect_value(bounding));
        o.set("intersectionRect", rect_value(hit));
        o.set("rootBounds", rect_value(root));
        o.set("intersectionRatio", Value::Number(ratio));
        o.set("isIntersecting", Value::Bool(is_intersecting));
        o.set("time", Value::Number(time));
    }
    entry
}

fn resize_entry(target: Value, rect: BoxRect) -> Value {
    let entry = Value::object();
    {
        let mut o = entry.as_object().borrow_mut();
        o.set("target", target);
        o.set("contentRect", rect_value(rect));
        let size = Value::object();
        {
            let mut s = size.as_object().borrow_mut();
            s.set("inlineSize", Value::Number(rect.w as f64));
            s.set("blockSize", Value::Number(rect.h as f64));
        }
        o.set("borderBoxSize", Value::array(vec![size.clone()]));
        o.set("contentBoxSize", Value::array(vec![size]));
    }
    entry
}

/// Grow `rect` by an observer's `rootMargin` (CSS order: top right bottom left).
fn expand(rect: BoxRect, margin: [f32; 4]) -> BoxRect {
    BoxRect {
        x: rect.x - margin[3],
        y: rect.y - margin[0],
        w: rect.w + margin[1] + margin[3],
        h: rect.h + margin[0] + margin[2],
    }
}
