//! The loop arms of `exec_stmt`: `while`, `do … while`, `for … of` and
//! `for … in`.
//!
//! Split out of `exec.rs`; `Interpreter` methods, so the parent's private
//! fields and helpers arrive through `use crate::runtime::*`.

use crate::ast::*;
use crate::value::*;
use crate::runtime::*;

impl<'a> Interpreter<'a> {

    /// Apply the loop variable for one iteration: lexical kinds get a fresh
    /// per-iteration scope, `var` assigns the hoisted binding.
    fn bind_loop_var(&self, var: &str, kind: &Option<VarKind>, value: Value, env: &Env) -> Env {
        let is_lexical = matches!(kind, Some(VarKind::Let | VarKind::Const));
        if is_lexical {
            let scope = Scope::new(Some(env.clone()));
            scope.borrow_mut().define(var.to_string(), value);
            scope
        } else {
            if !env.borrow_mut().assign(var, value.clone()) {
                env.borrow_mut().define(var.to_string(), value);
            }
            env.clone()
        }
    }

    /// `while (test) body`.
    pub(crate) fn exec_while(&mut self, test: &Expr, body: &Stmt, env: &Env) -> Result<Completion> {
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

    /// `do body while (test)` — the test runs after the body.
    pub(crate) fn exec_do_while(&mut self, body: &Stmt, test: &Expr, env: &Env) -> Result<Completion> {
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

    /// `for (var x of iterable) body`.
    pub(crate) fn exec_for_of(
        &mut self,
        var: &str,
        kind: &Option<VarKind>,
        iterable: &Expr,
        body: &Stmt,
        env: &Env,
    ) -> Result<Completion> {
        let it = self.eval(iterable, env)?;
        let items = crate::runtime::objects::spread_values(&it);
        let my_label = self.bound_label.take();
        for item in items {
            let target_env = self.bind_loop_var(var, kind, item, env);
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

    /// `for (var k in object) body`.
    pub(crate) fn exec_for_in(
        &mut self,
        var: &str,
        kind: &Option<VarKind>,
        object: &Expr,
        body: &Stmt,
        env: &Env,
    ) -> Result<Completion> {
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
        for k in keys {
            let val = Value::string(k);
            let target_env = self.bind_loop_var(var, kind, val, env);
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
}
