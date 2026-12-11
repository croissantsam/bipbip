//! The block-shaped arms of `exec_stmt`: a block, the desugared no-scope block,
//! and a labeled statement.
//!
//! Split out of `exec.rs`; `Interpreter` methods, so the parent's private
//! fields and helpers arrive through `use crate::runtime::*`.

use crate::ast::*;
use crate::value::*;
use crate::runtime::*;

impl<'a> Interpreter<'a> {

    /// `{ … }` — its own scope only when it introduces a lexical binding.
    pub(crate) fn exec_block(&mut self, body: &[Stmt], env: &Env) -> Result<Completion> {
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

    /// A group inserted by parser desugaring: it never introduces a scope.
    pub(crate) fn exec_no_scope_block(&mut self, body: &[Stmt], env: &Env) -> Result<Completion> {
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

    /// `label: stmt` — a label on a loop binds `break`/`continue` to it.
    pub(crate) fn exec_labeled(&mut self, label: &str, body: &Stmt, env: &Env) -> Result<Completion> {
        if is_loop_stmt(body) {
            // Bind the label to the loop so `break label` /
            // `continue label` target it (the for-desugar wraps the
            // loop in a NoScopeBlock, so look through that).
            let old = self.bound_label.replace(label.to_string());
            let r = self.exec_stmt(body, env);
            self.bound_label = old;
            r
        } else {
            // A labeled non-loop statement: only `break label` is
            // meaningful here (consume it); propagate anything else.
            match self.exec_stmt(body, env)? {
                Completion::Break(Some(l)) if l.as_str() == label => Ok(Completion::Normal),
                other => Ok(other),
            }
        }
    }
}
