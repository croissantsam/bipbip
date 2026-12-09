//! DOM event dispatch: the three phases, run from the interpreter.
//!
//! The host (the DOM layer) owns the listener registry and the tree; this
//! module walks the propagation path and invokes the listeners, so
//! `node.dispatchEvent(event)` from script and the host's own dispatch share
//! one implementation instead of drifting apart.
//!
//! Order is the DOM's: capture from the root down to the target's parent, the
//! target itself (capture *and* bubble listeners, in registration order), then
//! bubbling while `event.bubbles` is set. `stopPropagation` ends the walk,
//! `stopImmediatePropagation` also ends the current node's listeners, a `once`
//! listener is unregistered before it runs (so a throw cannot leave it
//! installed), and a `passive` listener runs with `preventDefault` muted.

use crate::error::*;
use crate::runtime::*;
use crate::value::*;

impl<'a> Interpreter<'a> {
    /// Dispatch `event` at `target` and answer `dispatchEvent`'s result:
    /// `false` when a listener called `preventDefault()` on a cancelable event.
    ///
    /// A `Value::Bool(true)` also means the event was not cancelable, as in a
    /// browser.
    pub fn dispatch_event(&mut self, target: Value, event: Value) -> Result<Value> {
        let path = self.ctx.event_path(&target);
        // An `Event` says whether it bubbles. A plain object handed to
        // `dispatchEvent` is not an `Event` at all (a browser throws a
        // `TypeError`); the engine has always accepted one and walked the
        // ancestors, so an object that says nothing bubbles rather than
        // silently losing the propagation its caller expected.
        let bubbles = match self.event_field(&event, "bubbles") {
            Value::Undefined | Value::Null => true,
            v => v.is_truthy(),
        };
        let event_type = self.event_field(&event, "type").to_string();
        if crate::debug_flag!("SF_DEBUG_CALL") {
            eprintln!("DISPATCH type={event_type} path={}", path.len());
        }

        self.set_event_field(&event, "target", target.clone());
        self.set_event_field(&event, "currentTarget", Value::Null);
        self.set_event_field(&event, "eventPhase", Value::Number(0.0));
        self.set_event_field(&event, "__stopped", Value::Bool(false));
        self.set_event_field(&event, "__immediate", Value::Bool(false));
        self.set_event_field(&event, "__passive", Value::Bool(false));
        // `composedPath()` reads the path of the dispatch that is running; it
        // is emptied once the dispatch is over.
        self.set_event_field(&event, "__path", Value::array(path.clone()));

        // 1. Capture: root down to the target's parent.
        let mut stopped = false;
        for node in path.iter().skip(1).rev() {
            self.invoke_listeners(node, &event_type, &event, Some(true), 1.0);
            if self.event_flag(&event, "__stopped") {
                stopped = true;
                break;
            }
        }
        // 2. At the target: both kinds, in registration order.
        if !stopped {
            self.invoke_listeners(&target, &event_type, &event, None, 2.0);
            stopped = self.event_flag(&event, "__stopped");
        }
        // 3. Bubbling: the target's parent up to the root.
        if bubbles && !stopped {
            for node in path.iter().skip(1) {
                self.invoke_listeners(node, &event_type, &event, Some(false), 3.0);
                if self.event_flag(&event, "__stopped") {
                    break;
                }
            }
        }

        let prevented = self.event_flag(&event, "defaultPrevented");
        // Neither the phase nor the current target survives a dispatch, and the
        // path a listener could still hold is no longer the one being walked.
        self.set_event_field(&event, "eventPhase", Value::Number(0.0));
        self.set_event_field(&event, "currentTarget", Value::Null);
        self.set_event_field(&event, "__path", Value::array(Vec::new()));
        Ok(Value::Bool(!prevented))
    }

    /// Run the listeners one node carries for this event, filtered by phase
    /// (`Some(true)` capture only, `Some(false)` bubble only, `None` both).
    fn invoke_listeners(
        &mut self,
        node: &Value,
        event_type: &str,
        event: &Value,
        capture: Option<bool>,
        phase: f64,
    ) {
        let listeners = self.ctx.node_listeners(node, event_type);
        if listeners.is_empty() {
            return;
        }
        self.set_event_field(event, "currentTarget", node.clone());
        self.set_event_field(event, "eventPhase", Value::Number(phase));
        for spec in listeners {
            if let Some(want) = capture {
                if spec.capture != want {
                    continue;
                }
            }
            // A `once` listener is consumed before it runs: its own throw, or a
            // later listener's, must not leave it registered.
            if spec.once {
                self.ctx.remove_listener(spec.id);
            }
            if spec.passive {
                self.set_event_field(event, "__passive", Value::Bool(true));
            }
            // `addEventListener` also takes an object: the browser calls its
            // `handleEvent` with the object as `this` (lit-html registers every
            // part listener this way).
            let (this_arg, callback) = if matches!(spec.callback, Value::Function(_)) {
                (node.clone(), spec.callback)
            } else {
                let handler = self
                    .get_member(&spec.callback, "handleEvent")
                    .unwrap_or(Value::Undefined);
                if !matches!(handler, Value::Function(_)) {
                    continue;
                }
                (spec.callback, handler)
            };
            // A listener's error does not stop the dispatch, as in a browser: a
            // page's exception is reported by the host, not to the dispatcher.
            if let Err(err) = self.invoke(this_arg, callback, vec![event.clone()]) {
                self.ctx
                    .report_error(&format!("{event_type} listener: {err}"));
            }
            if spec.passive {
                self.set_event_field(event, "__passive", Value::Bool(false));
            }
            if self.event_flag(event, "__immediate") {
                break;
            }
        }
    }

    /// Read one field of the event object, tolerantly: a script may hand
    /// `dispatchEvent` a plain object (the engine accepts it), so a missing
    /// field is `undefined` rather than an error.
    fn event_field(&mut self, event: &Value, key: &str) -> Value {
        self.get_member(event, key).unwrap_or(Value::Undefined)
    }

    fn event_flag(&mut self, event: &Value, key: &str) -> bool {
        self.event_field(event, key).is_truthy()
    }

    fn set_event_field(&mut self, event: &Value, key: &str, value: Value) {
        let _ = self.set_member(event, key, value);
    }
}
