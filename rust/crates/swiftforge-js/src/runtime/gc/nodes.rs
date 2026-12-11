//! The interpreter's half of the collector: what a container's edges are, and
//! what clearing it means (ADR 0042, ADR 0074).
//!
//! The collector names no `Value` and no `Env`; this file is where the two meet.
//! `Object`, `Scope` and `Promise` are read through their `RefCell`, so they
//! implement [`GcCell`] and the blanket impl in `swiftforge-js-gc` makes the cell
//! a node. `Function` is shared without a cell, so it implements [`GcNode`]
//! itself. Every unreadable borrow contributes no edge and therefore keeps its
//! targets rooted: the safe direction.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_js_gc::{GcCell, GcNode, NodeId, NodeKind};

use crate::value::{Function, Object, Promise, Value};

use super::super::{Env, Scope};

/// The in-pass identity of an allocation: its kind and its address.
fn id<T: ?Sized>(kind: NodeKind, rc: &Rc<T>) -> NodeId {
    NodeId {
        kind,
        ptr: Rc::as_ptr(rc) as *const () as usize,
    }
}

pub(super) fn id_of_object(rc: &Rc<RefCell<Object>>) -> NodeId {
    id(NodeKind::Object, rc)
}

pub(super) fn id_of_function(rc: &Rc<Function>) -> NodeId {
    id(NodeKind::Function, rc)
}

pub(super) fn id_of_promise(rc: &Rc<RefCell<Promise>>) -> NodeId {
    id(NodeKind::Promise, rc)
}

pub(super) fn id_of_env(env: &Env) -> NodeId {
    id(NodeKind::Scope, env)
}

/// The identity of a value, when it is a container the collector tracks.
pub(crate) fn id_of_value(v: &Value) -> Option<NodeId> {
    Some(match v {
        Value::Object(o) => id_of_object(o),
        Value::Function(f) => id_of_function(f),
        Value::Promise(p) => id_of_promise(p),
        _ => return None,
    })
}

fn push_value(v: &Value, out: &mut Vec<NodeId>, limit: usize) {
    if out.len() >= limit {
        return;
    }
    if let Some(id) = id_of_value(v) {
        out.push(id);
    }
}

impl GcCell for Object {
    /// Every container this object holds: its named properties, its getters and
    /// setters, its indexed elements, its prototype, a boxed primitive and a
    /// proxy's target and handler. `assign_hook` is a host closure; what it
    /// captures is opaque to the collector and stays an external reference.
    fn edges(&self, out: &mut Vec<NodeId>, limit: usize) {
        for v in self.props.values() {
            if out.len() >= limit {
                return;
            }
            push_value(v, out, limit);
        }
        for v in self.setters.values() {
            if out.len() >= limit {
                return;
            }
            push_value(v, out, limit);
        }
        for v in self.getters.values() {
            if out.len() >= limit {
                return;
            }
            push_value(v, out, limit);
        }
        for v in &self.elements {
            if out.len() >= limit {
                return;
            }
            push_value(v, out, limit);
        }
        if let Some(v) = &self.proto {
            push_value(v, out, limit);
        }
        if let Some(v) = &self.boxed {
            push_value(v, out, limit);
        }
        if let Some((target, handler)) = &self.proxy {
            push_value(target, out, limit);
            push_value(handler, out, limit);
        }
    }

    /// Clear a dead object's slots. The taken maps drop at the end of the call,
    /// once the slots no longer name them.
    fn clear(&mut self) {
        let props = std::mem::take(&mut self.props);
        let getters = std::mem::take(&mut self.getters);
        let setters = std::mem::take(&mut self.setters);
        let elements = std::mem::take(&mut self.elements);
        self.order.clear();
        self.proto = None;
        self.boxed = None;
        self.proxy = None;
        self.assign_hook = None;
        drop(props);
        drop(getters);
        drop(setters);
        drop(elements);
    }
}

impl GcCell for Scope {
    /// A scope's bindings, a materialised `arguments` list and its parent link.
    /// The parent is the edge that closes `frame -> function -> closure`.
    fn edges(&self, out: &mut Vec<NodeId>, limit: usize) {
        for v in self.vars.values() {
            if out.len() >= limit {
                return;
            }
            push_value(v, out, limit);
        }
        if let Some(args) = &self.args {
            for v in args {
                if out.len() >= limit {
                    return;
                }
                push_value(v, out, limit);
            }
        }
        if let Some(parent) = &self.parent {
            out.push(id_of_env(parent));
        }
    }

    /// Clear a dead scope, which is what breaks `frame -> function -> closure`.
    fn clear(&mut self) {
        let vars = std::mem::take(&mut self.vars);
        let args = self.args.take();
        let parent = self.parent.take();
        drop(vars);
        drop(args);
        drop(parent);
    }
}

impl GcCell for Promise {
    fn edges(&self, out: &mut Vec<NodeId>, limit: usize) {
        push_value(&self.value, out, limit);
        for (on_ok, on_err, chained) in &self.reactions {
            push_value(on_ok, out, limit);
            push_value(on_err, out, limit);
            if let Some(v) = chained {
                push_value(v, out, limit);
            }
        }
        for v in self.props.values() {
            if out.len() >= limit {
                return;
            }
            push_value(v, out, limit);
        }
    }

    fn clear(&mut self) {
        let reactions = std::mem::take(&mut self.reactions);
        let props = std::mem::take(&mut self.props);
        self.value = Value::Undefined;
        drop(reactions);
        drop(props);
    }
}

thread_local! {
    /// Buffer for the values a function's address-keyed table entry holds. One
    /// `Vec` per function was most of the allocations a pass made; the clones
    /// stay here until the next function clears it or the pass ends, and every
    /// candidate is held alive by the pass anyway, so nothing can be freed early.
    static ENTRY_VALUES: RefCell<Vec<Value>> = const { RefCell::new(Vec::new()) };
}

impl GcNode for Function {
    fn edges(&self, out: &mut Vec<NodeId>, limit: usize) {
        match self {
            Function::User { closure, .. } => out.push(id_of_env(closure)),
            Function::Bound { target, this, args } => {
                push_value(target, out, limit);
                push_value(this, out, limit);
                for a in args {
                    push_value(a, out, limit);
                }
            }
            _ => {}
        }
        // Statics, accessors and the prototype object live in the address-keyed
        // table in `proto.rs`; they are owned by the function and die with it
        // (`Drop for Function` removes the entry), so they are edges of this node.
        ENTRY_VALUES.with(|cell| {
            let Ok(mut values) = cell.try_borrow_mut() else {
                return;
            };
            values.clear();
            super::super::proto::push_fn_entry_values(self as *const Function, &mut values);
            for v in values.iter() {
                if out.len() >= limit {
                    return;
                }
                push_value(v, out, limit);
            }
        });
    }

    /// `Rc<Function>` is immutable: nothing to clear. A dead function goes when
    /// the scope that binds it is cleared (or when its last external holder
    /// releases it).
    fn clear(&self) {}
}
