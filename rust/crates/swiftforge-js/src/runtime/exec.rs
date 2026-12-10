//! Statement execution, hoisting, and the run loop.
//!
//! Split out of runtime.rs. `Interpreter` methods; `pub(crate)` so sibling
//! submodules and the parent can call them. Access the parent's private free
//! helpers, thread_locals, and `Interpreter` fields via `use crate::runtime::*`.

use std::cell::RefCell;
use std::rc::Rc;
use crate::ast::*;
use crate::error::*;
use crate::value::*;
use crate::runtime::*;

impl<'a> Interpreter<'a> {

    pub fn global(&self) -> Env {
        self.global.clone()
    }

    /// Define a global binding the host owns. The engine installs its own
    /// builtins directly; a host module (`swiftforge-wasm`) comes in through
    /// here so it needs no access to the scope.
    pub fn define_global(&mut self, name: &str, value: Value) {
        self.global.borrow_mut().define(name.to_string(), value);
    }

    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    pub fn invoke(&mut self, this: Value, f: Value, args: Vec<Value>) -> Result<Value> {
        self.call_with_this(this, f, args)
    }

    pub fn run(&mut self, program: &Program) -> Result<Value> {
        self.run_with_this(program, Value::Undefined)
    }

    /// Run a program with `this` bound, restoring the previous binding when it
    /// returns. A classic `<script>`'s top level is `this === window`, and UMD
    /// bundles (`}(this, function (exports) { … })`) hand that value to the
    /// factory that publishes their global.
    pub fn run_with_this(&mut self, program: &Program, this: Value) -> Result<Value> {
        let prev = self.this.replace(this);
        let r = self.run_program(program);
        self.this = prev;
        r
    }

    fn run_program(&mut self, program: &Program) -> Result<Value> {
        self.thrown_values.clear();
        // `run` stays on the tree walker: the tier is opt-in through
        // `run_bytecode`. Tried as this path on 2026-12-10: 3 module/eval tests
        // failed, all on *where microtasks are drained*. Draining after every
        // statement fixed two and broke the documented `run` rule that a
        // trailing `Ident`/`Member` completion is re-read after the drain while a
        // computed one is not (`tests/js.rs`,
        // `documented_import_limits_match_the_engine`). Matching the walker
        // exactly needs its drain points and completion re-read, which live in
        // `eval.rs`/`run_body`, not in this file. A dynamic import now keeps its
        // whole program on the walker for the same reason.
        let env = self.global.clone();
        let value = self.run_in(program, &env)?;
        // The end of a program is a safepoint: the script has returned, and the
        // value it returned is still an external reference, so it survives.
        self.gc_safepoint();
        Ok(value)
    }

    /// Run a script in `env`.
    pub(crate) fn run_in(&mut self, program: &Program, env: &Env) -> Result<Value> {
        // Hoist top-level function declarations (and var bindings) so code
        // that references them before their textual position resolves — as it
        // must per JS semantics.
        self.hoist(&program.body, env);
        self.run_body(program, env)
    }

    /// Run `program`'s statements in `env`: the scope they execute in.
    fn run_body(&mut self, program: &Program, env: &Env) -> Result<Value> {
        // A program's value comes from its own statements. Without this reset a
        // program ending in a declaration would report the last value of an
        // earlier program, which `eval('var q = 1')` must not.
        Self::LAST.with(|l| *l.borrow_mut() = None);
        let mut last: Option<&Expr> = None;
        let mut last_val = Value::Undefined;
        for stmt in &program.body {
            match self.exec_stmt(stmt, env)? {
                Completion::Normal => {}
                Completion::Return(v) => return Ok(v),
                Completion::Throw(v) => return Err(self.throw_to_error(v)),
                Completion::Break(_) | Completion::Continue(_) => {}
            }
            if let Some(v) = Self::LAST.with(|l| l.borrow().clone()) {
                last_val = v;
            }
            last = match stmt {
                Stmt::Expr(e) => Some(e),
                _ => None,
            };
        }
        self.drain_microtasks()?;
        // Re-read a trailing *pure* expression (identifier/member) so `run`
        // observes post-microtask state without re-running side effects.
        if let Some(e @ (Expr::Ident(_) | Expr::IdentAt(_, _) | Expr::Member { .. })) = last {
            if pure_read(e) {
                return self.eval(e, env);
            }
        }
        Ok(last_val)
    }

    /// `eval(x)`: a non-string argument is returned unchanged, a string is
    /// parsed and run against `env`.
    ///
    /// `var` and function declarations belong to the calling function, so they
    /// are hoisted into `env`; the statements themselves run in a child scope,
    /// which is what keeps a `let`/`const` of the source from leaking into the
    /// caller (and from overwriting a caller binding of the same name).
    pub(crate) fn eval_source_value(&mut self, arg: Option<Value>, env: &Env) -> Result<Value> {
        match arg {
            None => Ok(Value::Undefined),
            Some(Value::String(src)) => {
                let program = crate::parser::parse(&src)
                    .map_err(|e| Error::new(format!("SyntaxError: {}", e)))?;
                // `var` and function declarations belong to the enclosing
                // function (or module/global) frame, not to the block the call
                // happens to sit in.
                self.hoist(&program.body, &enclosing_var_scope(env));
                // The last-value slot belongs to the caller's program: `eval`
                // must not rewrite the completion the caller is building.
                let outer_last = Self::LAST.with(|l| l.borrow().clone());
                let scope = Scope::new(Some(env.clone()));
                let result = self.run_body(&program, &scope);
                Self::LAST.with(|l| *l.borrow_mut() = outer_last);
                result
            }
            Some(other) => Ok(other),
        }
    }

    /// Whether `f` is the global `eval` (rather than a binding that shadows it).
    pub(crate) fn is_builtin_eval(&self, f: &Value) -> bool {
        match (f, &self.builtin_eval) {
            (Value::Function(a), Some(Value::Function(b))) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }

    pub(crate) fn throw_to_error(&mut self, v: Value) -> Error {
        let msg = if let Value::Object(o) = &v {
            if let Some(Value::String(m)) = o.borrow().get("message") {
                m.to_string()
            } else {
                v.to_string()
            }
        } else {
            v.to_string()
        };
        self.thrown_values.push((msg.clone(), v));
        Error::new(msg)
    }

    /// The value a thrown error came from. Public because a host-installed
    /// layer (`swiftforge-wasm`) rejects the promise it made from it.
    pub fn take_error_value(&mut self, e: &Error) -> Value {
        // Recover the newest value whose message matches: errors unwind
        // innermost-first, so an exact match is nearly always the last entry.
        if let Some(pos) = self
            .thrown_values
            .iter()
            .rposition(|(msg, _)| *msg == e.message)
        {
            let (_, val) = self.thrown_values.remove(pos);
            return val;
        }
        if crate::debug_flag!("SF_DEBUG_THROWID") {
            eprintln!("THROWID miss msg={:?} depth={}", e.message, self.thrown_values.len());
        }
        error_as_value(e, self)
    }

    pub(crate)     fn exec_stmt(&mut self, stmt: &Stmt, env: &Env) -> Result<Completion> {
        self.tick()?;
        if let Some(v) = self.pending_throw.take() {
            return Ok(Completion::Throw(v));
        }
        match stmt {
            Stmt::Empty => Ok(Completion::Normal),
            Stmt::Expr(e) => {
                let v = self.eval(e, env)?;
                if let Some(v) = self.pending_throw.take() {
                    return Ok(Completion::Throw(v));
                }
                self.set_last(v);
                Ok(Completion::Normal)
            }
            Stmt::VarDecl { name, init, kind } => {
                // `var x;` without an initializer declares only: the binding
                // is hoisted and keeps its value (`var a = 1; var a;` is 1).
                // Writing undefined here wiped values assigned before the
                // declaration, which webpack output routinely does.
                if *kind == VarKind::Var && init.is_none() {
                    return Ok(Completion::Normal);
                }
                let v = match init {
                    Some(e) => self.eval(e, env)?,
                    None => Value::Undefined,
                };
                if let Some(v) = self.pending_throw.take() {
                    return Ok(Completion::Throw(v));
                }
                if *kind == VarKind::Var {
                    // `var` is function-scoped and was hoisted into the function
                    // scope; assign that binding rather than creating a new one
                    // in the current block scope (which would shadow it and let
                    // an inner assignment leak to an outer closure of the same
                    // name).
                    let mut e = env.borrow_mut();
                    if !e.assign(name, v.clone()) {
                        e.define(name.clone(), v);
                    }
                } else {
                    // `let`/`const` are block-scoped and not hoisted: define the
                    // binding in the current (block) scope, shadowing any outer
                    // binding of the same name.
                    env.borrow_mut().define(name.clone(), v);
                }
                Ok(Completion::Normal)
            }
            Stmt::Block(body) => {
                // A block only needs its own environment when it introduces a
                // lexical binding. Loop bodies without declarations would
                // otherwise allocate a scope (and map) on every iteration.
                if !Self::block_needs_scope(body) {
                    for s in body {
                        match self.exec_stmt(s, env)? {
                            Completion::Normal => {}
                            other => return Ok(other),
                        }
                    }
                    return Ok(Completion::Normal);
                }
                let scope = Scope::new(Some(env.clone()));
                for s in body {
                    match self.exec_stmt(s, &scope)? {
                        Completion::Normal => {}
                        other => return Ok(other),
                    }
                }
                Ok(Completion::Normal)
            }
            Stmt::NoScopeBlock(body) => {
                // Desugared for-loop update lives after the body here; a
                // `continue` in the body must still run the update, so keep
                // executing the remaining statements and propagate it up.
                // A labeled continue only runs the update when its label names
                // *this* loop (current_loop_label); otherwise it targets an
                // outer loop and must skip the update.
                let mut pending: Option<Option<String>> = None;
                for s in body {
                    match self.exec_stmt(s, env)? {
                        Completion::Normal => {}
                        Completion::Continue(l) => {
                            let targets_this = l.is_none()
                                || l.as_ref() == self.current_loop_label.as_ref();
                            if targets_this {
                                pending = Some(l);
                            } else {
                                return Ok(Completion::Continue(l));
                            }
                        }
                        other => return Ok(other),
                    }
                }
                match pending {
                    Some(l) => Ok(Completion::Continue(l)),
                    None => Ok(Completion::Normal),
                }
            }
            Stmt::Return(e) => {
                let v = match e {
                    Some(e) => self.eval(e, env)?,
                    None => Value::Undefined,
                };
                if let Some(v) = self.pending_throw.take() {
                    return Ok(Completion::Throw(v));
                }
                Ok(Completion::Return(v))
            }
            Stmt::Throw(e) => {
                let v = self.eval(e, env)?;
                if crate::debug_flag!("SF_DEBUG_THROW2") && matches!(v, Value::Undefined | Value::Null) {
                    let stack = self.stack_trace(10);
                    eprintln!("THROW2 value={} mod={:?} off={} stack=[{}]", v.to_string(), self.current_module, self.last_call_offset, stack);
                }
                Ok(Completion::Throw(v))
            }
            Stmt::Break(label) => Ok(Completion::Break(label.clone())),
            Stmt::Continue(label) => Ok(Completion::Continue(label.clone())),
            Stmt::Labeled(label, body) => {
                if is_loop_stmt(body) {
                    // Bind the label to the loop so `break label` /
                    // `continue label` target it (the for-desugar wraps the
                    // loop in a NoScopeBlock, so look through that).
                    let old = self.bound_label.replace(label.clone());
                    let r = self.exec_stmt(body, env);
                    self.bound_label = old;
                    r
                } else {
                    // A labeled non-loop statement: only `break label` is
                    // meaningful here (consume it); propagate anything else.
                    match self.exec_stmt(body, env)? {
                        Completion::Break(Some(l)) if l == *label => Ok(Completion::Normal),
                        other => Ok(other),
                    }
                }
            }
            Stmt::Try {
                try_block,
                catch_param,
                catch_block,
                finally_block,
            } => {
                // Execute try block. Native (Rust) errors surface as catchable
                // JS errors rather than aborting the whole script.
                let mut result: Completion = Completion::Normal;
                let mut thrown: Option<Value> = None;
                // The try block is a block: a `let`/`const`/class in it is scoped
                // to the block, not to the enclosing function. Without this, a
                // `let` in a `try` overwrites an outer binding of the same name
                // (Next's `let {component: t} = e` inside `try` replaced the
                // outer `t` that the catch was meant to fill).
                let try_env = if Self::block_needs_scope(try_block) {
                    Scope::new(Some(env.clone()))
                } else {
                    env.clone()
                };
                for s in try_block {
                    match self.exec_stmt(s, &try_env) {
                        Ok(Completion::Normal) => {}
                        Ok(Completion::Return(v)) => { result = Completion::Return(v); break; }
                        Ok(Completion::Throw(v)) => { thrown = Some(v); break; }
                        // `break`/`continue` must escape the try — they target
                        // an enclosing loop, not this statement. Swallowing
                        // them here turns `do { break } while(1)` into an
                        // infinite loop.
                        Ok(Completion::Break(l)) => { result = Completion::Break(l); break; }
                        Ok(Completion::Continue(l)) => { result = Completion::Continue(l); break; }
                        Err(e) => { thrown = Some(self.take_error_value(&e)); break; }
                    }
                }
                // If thrown, run catch.
                if let Some(v) = thrown.take() {
                    if crate::debug_flag!("SF_DEBUG_CATCH") && matches!(v, Value::Undefined | Value::Null) {
                        let stack = self.stack_trace(10);
                        eprintln!("CATCH value={} mod={:?} off={} stack=[{}]", v.to_string(), self.current_module, self.last_call_offset, stack);
                    }
                    if let Some(cb) = catch_block {
                        // Create scope with catch param bound.
                        let scope = Scope::new(Some(env.clone()));
                        if let Some(p) = catch_param {
                            scope.borrow_mut().define(p.clone(), v.clone());
                        }
                        let mut catch_result: Completion = Completion::Normal;
                        for s in cb {
                            match self.exec_stmt(s, &scope) {
                                Ok(Completion::Normal) => {}
                                Ok(Completion::Return(rv)) => { catch_result = Completion::Return(rv); break; }
                                Ok(Completion::Throw(rv)) => { catch_result = Completion::Throw(rv); break; }
                                // Propagate to the enclosing loop, as in `try`.
                                Ok(Completion::Break(l)) => { catch_result = Completion::Break(l); break; }
                                Ok(Completion::Continue(l)) => { catch_result = Completion::Continue(l); break; }
                                Err(e) => { catch_result = Completion::Throw(self.take_error_value(&e)); break; }
                            }
                        }
                        // A `break`/`continue`/`return` from the try block is
                        // superseded only if the catch block itself completes
                        // with one; otherwise keep the try's completion.
                        if !matches!(catch_result, Completion::Normal) {
                            result = catch_result;
                        }
                    } else {
                        // No catch: rethrow.
                        result = Completion::Throw(v);
                    }
                }
                // Finally. A completion from `finally` (`break`/`continue`/
                // `return`/`throw`) overrides whatever the try/catch produced;
                // otherwise the pending completion is preserved.
                if let Some(fb) = finally_block {
                    let fin_env = if Self::block_needs_scope(fb) {
                        Scope::new(Some(env.clone()))
                    } else {
                        env.clone()
                    };
                    for s in fb {
                        let step = match self.exec_stmt(s, &fin_env) {
                            Ok(c) => c,
                            Err(e) => Completion::Throw(self.take_error_value(&e)),
                        };
                        match step {
                            Completion::Normal => {}
                            Completion::Return(rv) => { result = Completion::Return(rv); break; }
                            Completion::Throw(rv) => { result = Completion::Throw(rv); break; }
                            Completion::Break(l) => { result = Completion::Break(l); break; }
                            Completion::Continue(l) => { result = Completion::Continue(l); break; }
                        }
                    }
                }
                Ok(result)
            }
            Stmt::If {
                test,
                consequent,
                alternate,
            } => {
                let t = self.eval(test, env)?;
                if t.is_truthy() {
                    self.exec_stmt(consequent, env)
                } else if let Some(alt) = alternate {
                    self.exec_stmt(alt, env)
                } else {
                    Ok(Completion::Normal)
                }
            }
            Stmt::While { test, body } => {
                let mut guard = 0;
                let my_label = self.bound_label.take();
                while self.eval(test, env)?.is_truthy() {
                    guard += 1;
                    if guard > 1_000_000 {
                        if crate::debug_flag!("SF_DEBUG_LOOP") {
                            let stack = self.stack_trace(12);
                            eprintln!("LOOP-LIMIT while test={:?} line={} stack=[{}]", test, self.last_call_line, stack);
                        }
                        return Err(Error::new("loop limit exceeded"));
                    }
                    let old_cll = std::mem::replace(&mut self.current_loop_label, my_label.clone());
                    let r = self.exec_stmt(body, env);
                    self.current_loop_label = old_cll;
                    match r? {
                        Completion::Normal | Completion::Continue(None) => {}
                        // A labeled break/continue matching this loop's label is
                        // consumed; otherwise it targets an outer statement.
                        Completion::Continue(Some(l)) => {
                            if my_label.as_deref() == Some(l.as_str()) { continue; }
                            return Ok(Completion::Continue(Some(l)));
                        }
                        Completion::Break(None) => break,
                        Completion::Break(Some(l)) => {
                            if my_label.as_deref() == Some(l.as_str()) { break; }
                            return Ok(Completion::Break(Some(l)));
                        }
                        Completion::Return(v) => return Ok(Completion::Return(v)),
                        Completion::Throw(v) => return Ok(Completion::Throw(v)),
                    }
                }
                Ok(Completion::Normal)
            }
            Stmt::DoWhile { body, test } => {
                let mut guard = 0;
                let my_label = self.bound_label.take();
                loop {
                    guard += 1;
                    if guard > 1_000_000 {
                        if crate::debug_flag!("SF_DEBUG_LOOP") {
                            eprintln!("LOOP-LIMIT dowhile test={:?} line={}", test, self.last_call_line);
                        }
                        return Err(Error::new("loop limit exceeded"));
                    }
                    let old_cll = std::mem::replace(&mut self.current_loop_label, my_label.clone());
                    let r = self.exec_stmt(body, env);
                    self.current_loop_label = old_cll;
                    match r? {
                        Completion::Normal | Completion::Continue(None) => {}
                        Completion::Break(None) => break,
                        Completion::Continue(Some(l)) => {
                            if my_label.as_deref() == Some(l.as_str()) {
                                if !self.eval(test, env)?.is_truthy() { break; }
                                continue;
                            }
                            return Ok(Completion::Continue(Some(l)));
                        }
                        Completion::Break(Some(l)) => {
                            if my_label.as_deref() == Some(l.as_str()) { break; }
                            return Ok(Completion::Break(Some(l)));
                        }
                        other => return Ok(other),
                    }
                    if !self.eval(test, env)?.is_truthy() { break; }
                }
                Ok(Completion::Normal)
            }
            Stmt::With { object, body } => {
                let obj = self.eval(object, env)?;
                // Copy the object's own names into a block scope that sits in
                // front of the enclosing one: a template body only reads its
                // data, and a name the object lacks still resolves outward.
                let scope = Scope::new(Some(env.clone()));
                if matches!(obj, Value::Object(_) | Value::Function(_)) {
                    for key in crate::runtime::object_keys(&obj) {
                        let name = key.to_string();
                        let v = self.get_member(&obj, &name)?;
                        scope.borrow_mut().define(name, v);
                    }
                }
                self.exec_stmt(body, &scope)
            }
            Stmt::Switch { discriminant, cases } => {
                let value = self.eval(discriminant, env)?;
                // The switch block is its own scope: a `let`/`const` in a case
                // body must not leak into the enclosing function. Only create
                // one when a case actually declares something.
                let switch_env = if cases.iter().any(|(_, body)| Self::block_needs_scope(body)) {
                    Scope::new(Some(env.clone()))
                } else {
                    env.clone()
                };
                let env = &switch_env;
                let mut start = None;
                for (i, (label, _)) in cases.iter().enumerate() {
                    if let Some(e) = label {
                        if self.eval(e, env)?.strict_eq(&value) {
                            start = Some(i);
                            break;
                        }
                    }
                }
                if start.is_none() {
                    start = cases.iter().position(|(label, _)| label.is_none());
                }
                if let Some(i) = start {
                    for (_, body) in cases.iter().skip(i) {
                        for s in body {
                            match self.exec_stmt(s, env)? {
                                Completion::Normal => {}
                                // Unlabeled `break` exits the switch; a labeled
                                // break targets an outer statement.
                                Completion::Break(None) => return Ok(Completion::Normal),
                                other => return Ok(other),
                            }
                        }
                    }
                }
                Ok(Completion::Normal)
            }
            Stmt::FunctionDecl {
                name,
                params,
                body,
                async_,
                generator,
            } => {
                // A declaration is instantiated once, when its scope is
                // entered: `var a = f; function f(){}` has to see the same
                // object in `a` and in `f`. When hoisting already put this
                // exact function in the binding, the statement has nothing
                // left to do — creating a second one would give the name a
                // new identity (and a fresh, unlinked `prototype`) after the
                // code that ran before the statement had used the first.
                let already_hoisted = match env.borrow().get(name) {
                    Some(Value::Function(existing)) => match &*existing {
                        Function::User { body: b, closure: c, .. } => {
                            Rc::ptr_eq(b, body) && Rc::ptr_eq(c, env)
                        }
                        _ => false,
                    },
                    _ => false,
                };
                if already_hoisted {
                    return Ok(Completion::Normal);
                }
                let f = Value::Function(crate::runtime::gc::function(Function::User {
                    name: Some(Rc::from(name.as_str())),
                    params: params.clone(),
                    body: body.clone(),
                    closure: env.clone(),
                    this: None,
                    async_: *async_,
                    generator: *generator,
                    strict: body_is_strict(body),
                }));
                env.borrow_mut().define(name.clone(), f);
                Ok(Completion::Normal)
            }
            Stmt::ForOf { var, kind, iterable, body } => {
                let it = self.eval(iterable, env)?;
                let items = crate::runtime::objects::spread_values(&it);
                let my_label = self.bound_label.take();
                let is_lexical = matches!(kind, Some(VarKind::Let | VarKind::Const));
                for item in items {
                    let target_env = if is_lexical {
                        let scope = Scope::new(Some(env.clone()));
                        scope.borrow_mut().define(var.clone(), item);
                        scope
                    } else {
                        if !env.borrow_mut().assign(var, item.clone()) {
                            env.borrow_mut().define(var.clone(), item);
                        }
                        env.clone()
                    };
                    let old_cll = std::mem::replace(&mut self.current_loop_label, my_label.clone());
                    let r = self.exec_stmt(body, &target_env);
                    self.current_loop_label = old_cll;
                    match r? {
                        Completion::Normal | Completion::Continue(None) => {}
                        Completion::Continue(Some(l)) => {
                            if my_label.as_deref() == Some(l.as_str()) { continue; }
                            return Ok(Completion::Continue(Some(l)));
                        }
                        Completion::Break(None) => break,
                        Completion::Break(Some(l)) => {
                            if my_label.as_deref() == Some(l.as_str()) { break; }
                            return Ok(Completion::Break(Some(l)));
                        }
                        Completion::Return(v) => return Ok(Completion::Return(v)),
                        Completion::Throw(v) => return Ok(Completion::Throw(v)),
                    }
                }
                Ok(Completion::Normal)
            }
            Stmt::ForIn { var, kind, object, body } => {
                let obj = self.eval(object, env)?;
                let keys: Vec<String> = match &obj {
                    Value::Object(o) => {
                        let o = o.borrow();
                        if o.is_array {
                            (0..o.elements.len()).map(|i| i.to_string()).collect()
                        } else {
                            o.keys()
                                .into_iter()
                                .filter(|k| !k.starts_with(crate::value::SYMBOL_KEY_PREFIX))
                                .collect()
                        }
                    }
                    _ => Vec::new(),
                };
                let my_label = self.bound_label.take();
                let is_lexical = matches!(kind, Some(VarKind::Let | VarKind::Const));
                for k in keys {
                    let val = Value::string(k);
                    let target_env = if is_lexical {
                        let scope = Scope::new(Some(env.clone()));
                        scope.borrow_mut().define(var.clone(), val);
                        scope
                    } else {
                        if !env.borrow_mut().assign(var, val.clone()) {
                            env.borrow_mut().define(var.clone(), val);
                        }
                        env.clone()
                    };
                    let old_cll = std::mem::replace(&mut self.current_loop_label, my_label.clone());
                    let r = self.exec_stmt(body, &target_env);
                    self.current_loop_label = old_cll;
                    match r? {
                        Completion::Normal | Completion::Continue(None) => {}
                        Completion::Continue(Some(l)) => {
                            if my_label.as_deref() == Some(l.as_str()) { continue; }
                            return Ok(Completion::Continue(Some(l)));
                        }
                        Completion::Break(None) => break,
                        Completion::Break(Some(l)) => {
                            if my_label.as_deref() == Some(l.as_str()) { break; }
                            return Ok(Completion::Break(Some(l)));
                        }
                        Completion::Return(v) => return Ok(Completion::Return(v)),
                        Completion::Throw(v) => return Ok(Completion::Throw(v)),
                    }
                }
                Ok(Completion::Normal)
            }
            Stmt::Import { spec, bindings } => {
                self.exec_import(spec, bindings, env)?;
                Ok(Completion::Normal)
            }
            Stmt::Export(kind) => {
                self.exec_export(kind, env)?;
                Ok(Completion::Normal)
            }
        }
    }

    pub fn set_step_budget(&mut self, budget: u64) {
        self.step_budget = budget;
    }

    pub(crate)     fn tick(&mut self) -> Result<()> {
        if self.step_budget == 0 {
            return Err(Error::new("StepLimit: script exceeded its execution budget"));
        }
        self.step_budget -= 1;
        Ok(())
    }

    pub(crate)     fn hoist(&mut self, body: &[Stmt], env: &Env) {
        for stmt in body {
            self.hoist_stmt(stmt, env);
        }
    }

    pub(crate)     fn hoist_stmt(&mut self, stmt: &Stmt, env: &Env) {
        if let Some(watch) = debug_watch() {
            let dbg = |what: &str, name: &str| {
                if name == watch {
                    eprintln!("HOIST {what} {name} env={:p} own={}", Rc::as_ptr(env), env.borrow().has_own(name));
                }
            };
            match stmt {
                Stmt::FunctionDecl { name, .. } => dbg("fn", name),
                Stmt::VarDecl { name, .. } => dbg("var", name),
                _ => {}
            }
        }
        match stmt {
            Stmt::FunctionDecl { name, params, body, async_, generator } => {
                let f = Value::Function(crate::runtime::gc::function(Function::User {
                    name: Some(Rc::from(name.as_str())),
                    params: params.clone(),
                    body: body.clone(),
                    closure: env.clone(),
                    this: None,
                    async_: *async_,
                    generator: *generator,
                    strict: body_is_strict(body),
                }));
                env.borrow_mut().define(name.clone(), f);
                // Do not recurse into the body: its `var`s belong to the
                // function's own scope, hoisted when it is called.
            }
            Stmt::VarDecl { name, kind, .. } => {
                // Only `var` is hoisted (function-scoped). `let`/`const` are
                // block-scoped and defined when their statement executes, so
                // hoisting them here would wrongly shadow an outer binding of
                // the same name for the whole function.
                if *kind == VarKind::Var {
                    if !env.borrow().has_own(name) {
                        env.borrow_mut().define(name.clone(), Value::Undefined);
                    }
                }
            }
            Stmt::Block(inner) | Stmt::NoScopeBlock(inner) => {
                for s in inner {
                    self.hoist_stmt(s, env);
                }
            }
            Stmt::Labeled(_, inner) => self.hoist_stmt(inner, env),
            Stmt::If { consequent, alternate, .. } => {
                self.hoist_stmt(consequent, env);
                if let Some(a) = alternate {
                    self.hoist_stmt(a, env);
                }
            }
            Stmt::While { body, .. } | Stmt::DoWhile { body, .. } | Stmt::With { body, .. } => {
                self.hoist_stmt(body, env)
            }
            Stmt::ForOf { var, kind, body, .. } | Stmt::ForIn { var, kind, body, .. } => {
                if matches!(kind, Some(VarKind::Var)) && !env.borrow().has_own(var) {
                    env.borrow_mut().define(var.clone(), Value::Undefined);
                }
                self.hoist_stmt(body, env);
            }
            Stmt::Try { try_block, catch_block, finally_block, .. } => {
                for s in try_block {
                    self.hoist_stmt(s, env);
                }
                if let Some(cb) = catch_block {
                    for s in cb {
                        self.hoist_stmt(s, env);
                    }
                }
                if let Some(fb) = finally_block {
                    for s in fb {
                        self.hoist_stmt(s, env);
                    }
                }
            }
            Stmt::Switch { cases, .. } => {
                for (_, body) in cases {
                    for s in body {
                        self.hoist_stmt(s, env);
                    }
                }
            }
            _ => {}
        }
    }

    pub(crate)     fn exec_body(&mut self, body: &[Stmt], env: &Env) -> Result<Completion> {
        self.hoist(body, env);
        for s in body {
            match self.exec_stmt(s, env)? {
                Completion::Normal => {}
                other => return Ok(other),
            }
        }
        Ok(Completion::Normal)
    }

    pub(crate)     fn set_last(&self, v: Value) {
        Self::LAST.with(|l| *l.borrow_mut() = Some(v));
    }
    /// Whether a block needs an environment of its own.
    ///
    /// A block runs directly in the enclosing scope unless one of its own
    /// statements can bind a name in it. Loop bodies of expressions and control
    /// flow are the common case, and they used to allocate a scope (and its
    /// hash map) on every iteration.
    pub(crate) fn block_needs_scope(body: &[Stmt]) -> bool {
        body.iter().any(|s| {
            !matches!(
                s,
                Stmt::Expr(_)
                    | Stmt::Empty
                    | Stmt::If { .. }
                    | Stmt::Return(_)
                    | Stmt::Break(_)
                    | Stmt::Continue(_)
                    | Stmt::While { .. }
                    | Stmt::DoWhile { .. }
                    | Stmt::ForOf { .. }
                    | Stmt::ForIn { .. }
                    | Stmt::Labeled(..)
            )
        })
    }

}

/// Whether re-reading an expression is harmless: a name, or a member chain of
/// names and literals. A call, `new`, assignment or update anywhere inside makes
/// it unsafe — a script ending in `r.exec(s).index` must not run `exec` twice
/// (the trailing re-read exists for state that changes after microtasks).
fn pure_read(e: &Expr) -> bool {
    match e {
        // Reading a name, `this` or a literal twice costs nothing.
        Expr::Ident(_) | Expr::IdentAt(_, _) | Expr::This => true,
        Expr::Number(_) | Expr::String(_) | Expr::Bool(_) | Expr::Null | Expr::Undefined => true,
        // A member chain is as safe as what it is read from, and a computed
        // key must be safe on its own (`o[k()]` runs `k`).
        Expr::Member {
            object,
            property,
            computed,
        } => pure_read(object) && (!*computed || pure_read(property)),
        _ => false,
    }
}
