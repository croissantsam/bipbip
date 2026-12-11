//! The single-statement arms of `exec_stmt`.
//!
//! An expression statement, a declaration, a jump, `if`, `with`, `switch` and
//! a function declaration. Split out of `exec.rs`; `Interpreter` methods, so
//! the parent's private fields and helpers arrive through
//! `use crate::runtime::*`, as in the other split modules.

use std::rc::Rc;
use crate::ast::*;
use crate::value::*;
use crate::runtime::*;

impl<'a> Interpreter<'a> {

    /// `e;` — evaluate, then keep the value as the completion value.
    pub(crate) fn exec_expr_stmt(&mut self, e: &Expr, env: &Env) -> Result<Completion> {
        let v = self.eval(e, env)?;
        if let Some(v) = self.pending_throw.take() {
            return Ok(Completion::Throw(v));
        }
        self.set_last(v);
        Ok(Completion::Normal)
    }

    /// `var`/`let`/`const`, with or without an initializer.
    pub(crate) fn exec_var_decl(
        &mut self,
        name: &str,
        init: &Option<Expr>,
        kind: &VarKind,
        env: &Env,
    ) -> Result<Completion> {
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
                e.define(name.to_string(), v);
            }
        } else {
            // `let`/`const` are block-scoped and not hoisted: define the
            // binding in the current (block) scope, shadowing any outer
            // binding of the same name.
            env.borrow_mut().define(name.to_string(), v);
        }
        Ok(Completion::Normal)
    }

    /// `return;` or `return expr;`.
    pub(crate) fn exec_return(&mut self, e: &Option<Expr>, env: &Env) -> Result<Completion> {
        let v = match e {
            Some(e) => self.eval(e, env)?,
            None => Value::Undefined,
        };
        if let Some(v) = self.pending_throw.take() {
            return Ok(Completion::Throw(v));
        }
        Ok(Completion::Return(v))
    }

    /// `throw expr;` — the value is the completion, not a Rust error.
    pub(crate) fn exec_throw_stmt(&mut self, e: &Expr, env: &Env) -> Result<Completion> {
        let v = self.eval(e, env)?;
        if crate::debug_flag!("SF_DEBUG_THROW2") && matches!(v, Value::Undefined | Value::Null) {
            let stack = self.stack_trace(10);
            eprintln!("THROW2 value={} mod={:?} off={} stack=[{}]", v.to_string(), self.current_module, self.last_call_offset, stack);
        }
        Ok(Completion::Throw(v))
    }

    /// `if (test) consequent else alternate`.
    pub(crate) fn exec_if(
        &mut self,
        test: &Expr,
        consequent: &Stmt,
        alternate: Option<&Stmt>,
        env: &Env,
    ) -> Result<Completion> {
        let t = self.eval(test, env)?;
        if t.is_truthy() {
            self.exec_stmt(consequent, env)
        } else if let Some(alt) = alternate {
            self.exec_stmt(alt, env)
        } else {
            Ok(Completion::Normal)
        }
    }

    /// `with (object) body`.
    pub(crate) fn exec_with(&mut self, object: &Expr, body: &Stmt, env: &Env) -> Result<Completion> {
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

    /// `switch (discriminant) { case …: … }`, with fallthrough.
    pub(crate) fn exec_switch(
        &mut self,
        discriminant: &Expr,
        cases: &[(Option<Expr>, Vec<Stmt>)],
        env: &Env,
    ) -> Result<Completion> {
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

    /// `function f() {}` at statement position.
    pub(crate) fn exec_function_decl(
        &mut self,
        name: &str,
        params: &Rc<Vec<String>>,
        body: &Rc<Vec<Stmt>>,
        async_: bool,
        generator: bool,
        env: &Env,
    ) -> Result<Completion> {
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
            name: Some(Rc::from(name)),
            params: params.clone(),
            body: body.clone(),
            closure: env.clone(),
            this: None,
            async_,
            generator,
            strict: body_is_strict(body),
        }));
        env.borrow_mut().define(name.to_string(), f);
        Ok(Completion::Normal)
    }
}
