//! Lexical environments: a scope with a parent (ADR 0076 step 3).
//!
//! `Env` lives outside `runtime.rs` so the value model can name it without
//! naming the interpreter. Scope creation still goes through the collector in
//! `runtime::gc`; that dependency leaves when the value crate exists.

use std::cell::RefCell;
use std::rc::Rc;

use crate::value::{PropMap, Value};

/// A lexical environment: a scope with a parent.
pub type Env = Rc<RefCell<Scope>>;

/// A single scope.
pub struct Scope {
    /// Read by the collector in `runtime/gc/nodes.rs`, which traces and frees
    /// the bindings of a dropped scope; nothing outside the crate reads it.
    pub(crate) vars: PropMap,
    pub(crate) parent: Option<Env>,
    /// The call's argument list, materialised into an `arguments` array only
    /// if the function (or a nested arrow) actually reads it. Building that
    /// array for every call cost an allocation per call for no benefit.
    pub(crate) args: Option<Vec<Value>>,
    /// Whether a `var` declared here belongs to this scope: a function frame, a
    /// module body or the global scope. Blocks, catch clauses and switch bodies
    /// are not, so their `var`s belong to an enclosing frame (which is where
    /// `eval` must hoist them).
    pub(crate) var_scope: bool,
}

impl Scope {
    pub fn new(parent: Option<Env>) -> Env {
        // The root scope is the global frame; anything created inside one is a
        // block until it says otherwise (see `frame`).
        let var_scope = parent.is_none();
        crate::runtime::gc::scope(Scope {
            vars: PropMap::default(),
            parent,
            args: None,
            var_scope,
        })
    }

    /// A scope that owns its `var` bindings: a function frame or a module body.
    pub fn frame(parent: Option<Env>) -> Env {
        let env = Scope::new(parent);
        env.borrow_mut().var_scope = true;
        env
    }

    /// A scope pre-sized for `n` bindings (function parameters and locals), so
    /// the map does not have to grow while the call is being set up.
    pub fn with_capacity(n: usize, parent: Option<Env>) -> Env {
        crate::runtime::gc::scope(Scope {
            vars: PropMap::with_capacity_and_hasher(n, std::hash::BuildHasherDefault::default()),
            parent,
            args: None,
            var_scope: true,
        })
    }

    /// Record this frame's argument list; the `arguments` array is built from
    /// it only if the program reads that binding.
    pub fn set_arguments(&mut self, args: Vec<Value>) {
        self.args = Some(args);
    }

    pub fn define(&mut self, name: String, v: Value) {
        self.vars.insert(name, v);
    }

    /// Whether `name` is bound in *this* scope (not an ancestor).
    pub fn has_own(&self, name: &str) -> bool {
        self.vars.contains_key(name)
    }

    pub fn get(&self, name: &str) -> Option<Value> {
        if let Some(v) = self.vars.get(name) {
            return Some(v.clone());
        }
        if name == "arguments" {
            if let Some(args) = &self.args {
                return Some(Value::array(args.clone()));
            }
        }
        match &self.parent {
            Some(p) => p.borrow().get(name),
            None => None,
        }
    }

    pub fn assign(&mut self, name: &str, v: Value) -> bool {
        if let Some(slot) = self.vars.get_mut(name) {
            *slot = v;
            return true;
        }
        // `arguments = ...` binds to this frame's implicit binding.
        if name == "arguments" {
            if let Some(args) = &self.args {
                self.vars
                    .insert(name.to_string(), Value::array(args.clone()));
                self.vars.insert(name.to_string(), v);
                return true;
            }
        }
        match &self.parent {
            Some(p) => p.borrow_mut().assign(name, v),
            None => false,
        }
    }
}

/// The nearest scope a `var` belongs to: the enclosing function frame, module
/// or the global scope. Blocks, catch clauses and switch bodies are transparent.
pub(crate) fn enclosing_var_scope(env: &Env) -> Env {
    let mut cur = env.clone();
    loop {
        let parent = {
            let scope = cur.borrow();
            if scope.var_scope {
                return cur.clone();
            }
            scope.parent.clone()
        };
        match parent {
            Some(p) => cur = p,
            None => return cur.clone(),
        }
    }
}
