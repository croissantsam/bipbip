use super::super::*;

/// The next timer already due in this document or one of its frames, without
/// running an animation frame or moving the clock.
fn next_due_timer(state: &Rc<WebState>) -> Option<Value> {
    if let Some(cb) = state.timers.borrow_mut().fire_due() {
        return Some(cb);
    }
    let children: Vec<Rc<WebState>> = state.child_loops.borrow().clone();
    for child in children {
        if let Some(cb) = next_due_timer(&child) {
            return Some(cb);
        }
    }
    None
}

/// The next timer or animation-frame callback this document has due, or one of
/// its frames has.
///
/// Frames run on the embedder's thread and share its pump: a parent's event
/// loop advances a child's timers and `requestAnimationFrame` too, which is how
/// an app inside an `iframe` ever gets to render. Nesting is walked depth first.
pub(super) fn next_loop_callback(state: &Rc<WebState>) -> Option<Value> {
    {
        let mut timers = state.timers.borrow_mut();
        if let Some(cb) = timers.fire_due() {
            return Some(cb);
        }
        if timers.has_raf() {
            let mut frame = timers.next_frame();
            let first = frame.remove(0);
            for cb in frame {
                timers.schedule_raf(cb);
            }
            return Some(first);
        }
        if timers.advance_to_next_due() {
            // Nothing due and no frame pending: jump to the next timer's due
            // time so real `setTimeout` deadlines (timeouts, retries) can be
            // honoured.
            if let Some(cb) = timers.fire_due() {
                return Some(cb);
            }
        }
    }
    let children: Vec<Rc<WebState>> = state.child_loops.borrow().clone();
    for child in children {
        if let Some(cb) = next_loop_callback(&child) {
            return Some(cb);
        }
    }
    None
}

impl WebContext {
    /// Hand out the next timer that is already due in this document or one of
    /// its frames, without running it, and without moving the clock.
    ///
    /// A host that only draws a page which asks for it (the shell draws a page
    /// whose `has_animations` is true) uses this at a frame boundary: a page
    /// that waits on a timer between frames would otherwise never run again.
    /// Animation frames are not handed out here, because the frame boundary
    /// already runs exactly one batch of them.
    pub fn pump_due_timer(&self) -> Option<Value> {
        next_due_timer(&self.state)
    }

    /// Whether `object` is the window's `location` (and not a plain object that
    /// happens to have an `href`).
    pub(super) fn is_location(&self, object: &Value) -> bool {
        // Frame documents have their own location object, so identity against
        // the page's is not enough: the marker `mark_location` puts on every
        // location object names them all.
        if let Value::Object(o) = object {
            if matches!(o.borrow().get("__isLocation"), Some(Value::Bool(true))) {
                return true;
            }
        }
        match (object, self.state.location_obj.borrow().as_ref()) {
            (Value::Object(a), Some(Value::Object(b))) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// Queue the `hashchange` a `location.hash` write causes.
///
/// The task is queued rather than run inside the assignment, as a browser does:
/// the writing script finishes first, then the window's `hashchange` listeners
/// and `window.onhashchange` see an event carrying `oldURL`/`newURL`.
pub(super) fn schedule_hashchange(state: &Rc<WebState>, window: Value, old_url: String, new_url: String) {
    let st = state.clone();
    let cb = Value::Function(Rc::new(Function::Native(Box::new(
        move |it, _t, _a| {
            let ev = crate::context::make_event("hashchange", &Value::Undefined, "Event");
            if let Value::Object(o) = &ev {
                let mut b = o.borrow_mut();
                b.set("oldURL", Value::string(old_url.clone()));
                b.set("newURL", Value::string(new_url.clone()));
                b.set("target", window.clone());
                b.set("currentTarget", window.clone());
                b.set("eventPhase", Value::Number(2.0));
                b.set("isTrusted", Value::Bool(true));
            }
            let listeners: Vec<Value> = st
                .window_handlers
                .borrow()
                .iter()
                .filter(|(ty, _)| ty == "hashchange")
                .map(|(_, cb)| cb.clone())
                .collect();
            let mut errors = Vec::new();
            for h in listeners {
                if let Err(e) = it.invoke(window.clone(), h, vec![ev.clone()]) {
                    errors.push(e.to_string());
                }
            }
            let handler = match &window {
                Value::Object(o) => o.borrow().get("onhashchange").cloned(),
                _ => None,
            };
            if let Some(handler) = handler {
                if !matches!(handler, Value::Undefined | Value::Null) {
                    if let Err(e) = it.invoke(window.clone(), handler, vec![ev.clone()]) {
                        errors.push(e.to_string());
                    }
                }
            }
            for e in errors {
                st.console
                    .borrow_mut()
                    .push(format!("[uncaught] hashchange: {e}"));
            }
            Ok(Value::Undefined)
        },
    ))));
    state.timers.borrow_mut().schedule(0.0, None, cb);
}

/// The next node after `cur` in document order, or `None` at the end of the
/// tree `cur` belongs to (a detached fragment ends at its own root).
pub(super) fn tree_next(d: &swiftforge_dom::Document, cur: swiftforge_dom::NodeId) -> Option<swiftforge_dom::NodeId> {
    if let Some(c) = d.node(cur).children().first() {
        return Some(*c);
    }
    let mut n = cur;
    loop {
        let parent = d.node(n).parent()?;
        let kids = d.node(parent).children();
        if let Some(pos) = kids.iter().position(|k| *k == n) {
            if let Some(sibling) = kids.get(pos + 1) {
                return Some(*sibling);
            }
        }
        n = parent;
    }
}

/// The node before `cur` in document order: its last preceding sibling's
/// deepest last child, or its parent.
pub(super) fn tree_prev(d: &swiftforge_dom::Document, cur: swiftforge_dom::NodeId) -> Option<swiftforge_dom::NodeId> {
    let parent = d.node(cur).parent()?;
    let kids = d.node(parent).children();
    let pos = kids.iter().position(|k| *k == cur)?;
    if pos == 0 {
        return Some(parent);
    }
    let mut n = kids[pos - 1];
    while let Some(c) = d.node(n).children().last() {
        n = *c;
    }
    Some(n)
}
