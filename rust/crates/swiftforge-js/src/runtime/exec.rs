//! Statement execution, hoisting, and the run loop.
//!
//! Split out of runtime.rs. `Interpreter` methods; `pub(crate)` so sibling
//! submodules and the parent can call them. Access the parent's private free
//! helpers, thread_locals, and `Interpreter` fields via `use crate::runtime::*`.

use std::cell::RefCell;
use std::rc::Rc;
use crate::ast::*;
use crate::value::*;
use crate::runtime::*;

/// The statement families live in their own files. `exec_stmt` is the whole of
/// this file's control flow: it dispatches, and each arm runs in one of these.
mod stmt_block;
mod stmt_loop;
mod stmt_simple;
mod stmt_try;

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
        // `run` takes the VM for any program the compiler accepts, and the tree
        // walker for the rest (ADR 0050 step 1). The two must answer the same
        // value for the same program, so `run_chunk` applies the walker's own
        // completion rule: one drain, then a trailing pure identifier or member
        // chain is re-read (`run_body` below).
        let env = self.global.clone();
        let value = match crate::runtime::bytecode::compile(program) {
            Some(chunk) => self.run_chunk(&chunk)?,
            None => self.run_in(program, &env)?,
        };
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

    pub(crate) fn exec_stmt(&mut self, stmt: &Stmt, env: &Env) -> Result<Completion> {
        self.tick()?;
        if let Some(v) = self.pending_throw.take() {
            return Ok(Completion::Throw(v));
        }
        match stmt {
            Stmt::Empty => Ok(Completion::Normal),
            Stmt::Expr(e) => self.exec_expr_stmt(e, env),
            Stmt::VarDecl { name, init, kind } => self.exec_var_decl(name, init, kind, env),
            Stmt::Block(body) => self.exec_block(body, env),
            Stmt::NoScopeBlock(body) => self.exec_no_scope_block(body, env),
            Stmt::Return(e) => self.exec_return(e, env),
            Stmt::Throw(e) => self.exec_throw_stmt(e, env),
            Stmt::Break(label) => Ok(Completion::Break(label.clone())),
            Stmt::Continue(label) => Ok(Completion::Continue(label.clone())),
            Stmt::Labeled(label, body) => self.exec_labeled(label, body, env),
            Stmt::Try {
                try_block,
                catch_param,
                catch_block,
                finally_block,
            } => self.exec_try(try_block, catch_param.as_ref(), catch_block.as_ref(), finally_block.as_ref(), env),
            Stmt::If {
                test,
                consequent,
                alternate,
            } => self.exec_if(test, consequent, alternate.as_deref(), env),
            Stmt::While { test, body } => self.exec_while(test, body, env),
            Stmt::DoWhile { body, test } => self.exec_do_while(body, test, env),
            Stmt::With { object, body } => self.exec_with(object, body, env),
            Stmt::Switch { discriminant, cases } => self.exec_switch(discriminant, cases, env),
            Stmt::FunctionDecl {
                name,
                params,
                body,
                async_,
                generator,
            } => self.exec_function_decl(name, params, body, *async_, *generator, env),
            Stmt::ForOf { var, kind, iterable, body } => self.exec_for_of(var, kind, iterable, body, env),
            Stmt::ForIn { var, kind, object, body } => self.exec_for_in(var, kind, object, body, env),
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
pub(crate) fn pure_read(e: &Expr) -> bool {
    match e {
        // Reading a name, `this` or a literal twice costs nothing.
        Expr::Ident(_) | Expr::IdentAt(_, _) | Expr::This => true,
        Expr::Number(_)
        | Expr::BigInt(_)
        | Expr::String(_)
        | Expr::Bool(_)
        | Expr::Null
        | Expr::Undefined => true,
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
