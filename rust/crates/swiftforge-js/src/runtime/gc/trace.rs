//! The pass's vocabulary: what a container is, and the edges it holds.
//!
//! Identity is a kind and an address, valid only inside one pass while the
//! collector holds every candidate alive (ADR 0042). `Slot::edges` is the only
//! place that reads a container's slots, and every unreadable field it skips
//! stays an external reference — the safe direction.

use std::cell::RefCell;
use std::rc::Rc;

use crate::value::{Function, Object, Promise, Value};

use super::Env;

/// Which kind of container a candidate is.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Kind {
    Object,
    Function,
    Scope,
    Promise,
}

/// A container's identity during one pass: its kind and its allocation address.
///
/// The address is only ever used inside a single pass, while every candidate is
/// held alive by the collector, so it cannot be confused with the address of a
/// container allocated later. Object identity for the language and the inline
/// cache stays `Object::uid`, as the ADR requires.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) struct NodeId {
    pub(super) kind: Kind,
    pub(super) ptr: usize,
}

impl NodeId {
    pub(super) fn of_value(v: &Value) -> Option<NodeId> {
        Some(match v {
            Value::Object(o) => NodeId {
                kind: Kind::Object,
                ptr: Rc::as_ptr(o) as usize,
            },
            Value::Function(f) => NodeId {
                kind: Kind::Function,
                ptr: Rc::as_ptr(f) as usize,
            },
            Value::Promise(p) => NodeId {
                kind: Kind::Promise,
                ptr: Rc::as_ptr(p) as usize,
            },
            _ => return None,
        })
    }

    pub(super) fn of_env(env: &Env) -> NodeId {
        NodeId {
            kind: Kind::Scope,
            ptr: Rc::as_ptr(env) as usize,
        }
    }
}

/// One live candidate, held alive for the duration of a pass.
pub(super) enum Slot {
    Object(Rc<RefCell<Object>>),
    Function(Rc<Function>),
    Scope(Env),
    Promise(Rc<RefCell<Promise>>),
}

fn push_value(v: &Value, out: &mut Vec<NodeId>, limit: usize) {
    if out.len() >= limit {
        return;
    }
    if let Some(id) = NodeId::of_value(v) {
        out.push(id);
    }
}

impl Slot {
    fn id(&self) -> NodeId {
        match self {
            Slot::Object(rc) => NodeId {
                kind: Kind::Object,
                ptr: Rc::as_ptr(rc) as usize,
            },
            Slot::Function(rc) => NodeId {
                kind: Kind::Function,
                ptr: Rc::as_ptr(rc) as usize,
            },
            Slot::Scope(rc) => NodeId::of_env(rc),
            Slot::Promise(rc) => NodeId {
                kind: Kind::Promise,
                ptr: Rc::as_ptr(rc) as usize,
            },
        }
    }

    /// Every container this one holds a strong reference to, at most `limit` of
    /// them.
    ///
    /// A borrow that fails (a container mutably borrowed right now) contributes
    /// no edges, which understates internal references and therefore keeps the
    /// target alive: the safe direction. Exceeding `limit` is reported by the
    /// caller as "no edges" (see `collect_inner`), which is the same safe
    /// direction: a container with thousands of slots contributes no edge and
    /// everything it points at stays rooted.
    pub(super) fn edges(&self, out: &mut Vec<NodeId>, values: &mut Vec<Value>, limit: usize) {
        match self {
            Slot::Object(rc) => {
                let Ok(o) = rc.try_borrow() else { return };
                for v in o.props.values() {
                    if out.len() >= limit {
                        return;
                    }
                    push_value(v, out, limit);
                }
                for v in o.setters.values() {
                    if out.len() >= limit {
                        return;
                    }
                    push_value(v, out, limit);
                }
                for v in o.getters.values() {
                    if out.len() >= limit {
                        return;
                    }
                    push_value(v, out, limit);
                }
                for v in &o.elements {
                    if out.len() >= limit {
                        return;
                    }
                    push_value(v, out, limit);
                }
                if let Some(v) = &o.proto {
                    push_value(v, out, limit);
                }
                if let Some(v) = &o.boxed {
                    push_value(v, out, limit);
                }
                if let Some((target, handler)) = &o.proxy {
                    push_value(target, out, limit);
                    push_value(handler, out, limit);
                }
                // `assign_hook` is a host closure; what it captures is opaque to
                // the collector and stays an external reference.
            }
            Slot::Function(rc) => {
                if let Function::User { closure, .. } = &**rc {
                    out.push(NodeId::of_env(closure));
                }
                if let Function::Bound { target, this, args } = &**rc {
                    push_value(target, out, limit);
                    push_value(this, out, limit);
                    for a in args {
                        push_value(a, out, limit);
                    }
                }
                // Statics, accessors and the prototype object live in the
                // address-keyed table in `proto.rs`; they are owned by the
                // function and die with it (`Drop for Function` removes the
                // entry), so they are edges of this node. They are pushed into
                // the pass's reusable buffer: a `Vec` per function was 1 695 of
                // the 1 731 allocation calls a pass made. The clones stay there
                // until the next function clears it or the pass ends; every
                // candidate is held alive by the pass anyway, so nothing can be
                // freed early.
                values.clear();
                super::super::proto::push_fn_entry_values(rc, values);
                for v in values.iter() {
                    if out.len() >= limit {
                        return;
                    }
                    push_value(v, out, limit);
                }
            }
            Slot::Scope(rc) => {
                let Ok(s) = rc.try_borrow() else { return };
                for v in s.vars.values() {
                    if out.len() >= limit {
                        return;
                    }
                    push_value(v, out, limit);
                }
                if let Some(args) = &s.args {
                    for v in args {
                        if out.len() >= limit {
                            return;
                        }
                        push_value(v, out, limit);
                    }
                }
                if let Some(parent) = &s.parent {
                    out.push(NodeId::of_env(parent));
                }
            }
            Slot::Promise(rc) => {
                let Ok(p) = rc.try_borrow() else { return };
                push_value(&p.value, out, limit);
                for (on_ok, on_err, chained) in &p.reactions {
                    push_value(on_ok, out, limit);
                    push_value(on_err, out, limit);
                    if let Some(v) = chained {
                        push_value(v, out, limit);
                    }
                }
                for v in p.props.values() {
                    if out.len() >= limit {
                        return;
                    }
                    push_value(v, out, limit);
                }
            }
        }
    }
}

/// Slots of one container the pass reads. Past it the container contributes no
/// edge (everything it points at stays rooted) so a single huge array cannot
/// make one pass unbounded.
pub(super) const MAX_EDGES_PER_NODE: usize = 16_384;
