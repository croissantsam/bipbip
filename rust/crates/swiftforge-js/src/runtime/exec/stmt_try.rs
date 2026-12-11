//! The `try`/`catch`/`finally` arm of `exec_stmt`, in three phases: the try
//! block, the catch clause and the finally block.
//!
//! Split out of `exec.rs`; `Interpreter` methods, so the parent's private
//! fields and helpers arrive through `use crate::runtime::*`.

use crate::ast::*;
use crate::value::*;
use crate::runtime::*;

impl<'a> Interpreter<'a> {

    /// `try { } catch (e) { } finally { }`.
    ///
    /// A `return`/`break`/`continue` from the try block is superseded only if
    /// the catch or finally block itself completes with one.
    pub(crate) fn exec_try(
        &mut self,
        try_block: &[Stmt],
        catch_param: Option<&String>,
        catch_block: Option<&Vec<Stmt>>,
        finally_block: Option<&Vec<Stmt>>,
        env: &Env,
    ) -> Result<Completion> {
        let mut result: Completion = Completion::Normal;
        let thrown = self.run_try_block(try_block, env, &mut result);
        // If thrown, run catch.
        if let Some(v) = thrown {
            if crate::debug_flag!("SF_DEBUG_CATCH") && matches!(v, Value::Undefined | Value::Null) {
                let stack = self.stack_trace(10);
                eprintln!("CATCH value={} mod={:?} off={} stack=[{}]", v.to_string(), self.current_module, self.last_call_offset, stack);
            }
            match catch_block {
                Some(cb) => {
                    let catch_result = self.run_catch(catch_param, cb, env, v);
                    // A `break`/`continue`/`return` from the try block is
                    // superseded only if the catch block itself completes
                    // with one; otherwise keep the try's completion.
                    if !matches!(catch_result, Completion::Normal) {
                        result = catch_result;
                    }
                }
                // No catch: rethrow.
                None => result = Completion::Throw(v),
            }
        }
        // Finally. A completion from `finally` (`break`/`continue`/
        // `return`/`throw`) overrides whatever the try/catch produced;
        // otherwise the pending completion is preserved.
        if let Some(fb) = finally_block {
            self.run_finally(fb, env, &mut result);
        }
        Ok(result)
    }

    /// Run the try block. A non-throw completion lands in `result`; a thrown
    /// value is answered to the caller, which decides what to catch.
    fn run_try_block(&mut self, body: &[Stmt], env: &Env, result: &mut Completion) -> Option<Value> {
        // The try block is a block: a `let`/`const`/class in it is scoped
        // to the block, not to the enclosing function. Without this, a
        // `let` in a `try` overwrites an outer binding of the same name
        // (Next's `let {component: t} = e` inside `try` replaced the
        // outer `t` that the catch was meant to fill).
        let try_env = if Self::block_needs_scope(body) {
            Scope::new(Some(env.clone()))
        } else {
            env.clone()
        };
        for s in body {
            match self.exec_stmt(s, &try_env) {
                Ok(Completion::Normal) => {}
                Ok(Completion::Return(v)) => { *result = Completion::Return(v); break; }
                Ok(Completion::Throw(v)) => { return Some(v); }
                // `break`/`continue` must escape the try — they target
                // an enclosing loop, not this statement. Swallowing
                // them here turns `do { break } while(1)` into an
                // infinite loop.
                Ok(Completion::Break(l)) => { *result = Completion::Break(l); break; }
                Ok(Completion::Continue(l)) => { *result = Completion::Continue(l); break; }
                Err(e) => { return Some(self.take_error_value(&e)); }
            }
        }
        None
    }

    /// Run the catch clause with its parameter bound. A non-`Normal` answer
    /// overrides the try block's completion.
    fn run_catch(
        &mut self,
        param: Option<&String>,
        body: &[Stmt],
        env: &Env,
        v: Value,
    ) -> Completion {
        // Create scope with catch param bound.
        let scope = Scope::new(Some(env.clone()));
        if let Some(p) = param {
            scope.borrow_mut().define(p.clone(), v.clone());
        }
        let mut catch_result: Completion = Completion::Normal;
        for s in body {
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
        catch_result
    }

    /// Run the finally block; its own completion overrides `result`.
    fn run_finally(&mut self, body: &[Stmt], env: &Env, result: &mut Completion) {
        let fin_env = if Self::block_needs_scope(body) {
            Scope::new(Some(env.clone()))
        } else {
            env.clone()
        };
        for s in body {
            let step = match self.exec_stmt(s, &fin_env) {
                Ok(c) => c,
                Err(e) => Completion::Throw(self.take_error_value(&e)),
            };
            match step {
                Completion::Normal => {}
                Completion::Return(rv) => { *result = Completion::Return(rv); break; }
                Completion::Throw(rv) => { *result = Completion::Throw(rv); break; }
                Completion::Break(l) => { *result = Completion::Break(l); break; }
                Completion::Continue(l) => { *result = Completion::Continue(l); break; }
            }
        }
    }
}
