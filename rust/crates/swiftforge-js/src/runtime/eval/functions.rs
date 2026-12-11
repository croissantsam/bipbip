//! Function and arrow expressions.
//!
//! `Interpreter` methods split out of `runtime/eval.rs` for size (see
//! `docs/engineering/rust-guidelines.md`). A function *declaration* is a
//! statement and lives in `runtime/exec/decls.rs`; these two build the value
//! an expression produces.

use std::rc::Rc;

use crate::ast::*;
use crate::error::*;
use crate::value::*;
use crate::runtime::*;

/// The fields of an `Expr::Function` node, so the builder takes one argument
/// instead of seven.
pub(crate) struct FunctionLiteral<'a> {
    pub name: Option<&'a String>,
    pub is_method: bool,
    pub params: &'a [String],
    pub body: &'a [Stmt],
    pub async_: bool,
    pub generator: bool,
}

impl<'a> Interpreter<'a> {

    /// A function expression: a named one binds its own name in a scope
    /// between the function and its closure.
    pub(crate) fn eval_function_expr(&mut self, lit: FunctionLiteral<'_>, env: &Env) -> Result<Value> {
        // A named function expression binds its own name in a scope
        // between the function and its closure: `(function f() {
        // return f; })` can call itself and the name is not visible
        // outside. A declaration (`Stmt::FunctionDecl`) defines the
        // name where it is declared instead, so only this path adds
        // the extra scope.
        // A method is not a named function expression: `{ c() {
        // return c; } }` reads the enclosing `c`. Binding the method
        // name in a scope of its own made the minified Svelte bundle's
        // `let c` unreachable from inside its own method `c()`, so a
        // todo item appended a *function* instead of its `<div>`.
        let name = lit.name;
        let is_method = lit.is_method;
        let closure = match name {
            Some(n) if !is_method => {
                let scope = Scope::new(Some(env.clone()));
                scope
                    .borrow_mut()
                    .define(n.clone(), Value::Undefined);
                scope
            }
            Some(_) | None => env.clone(),
        };
        let f = Value::Function(crate::runtime::gc::function(Function::User {
            name: name.as_ref().map(|n| std::rc::Rc::from(n.as_str())),
            params: std::rc::Rc::new(lit.params.to_vec()),
            body: std::rc::Rc::new(lit.body.to_vec()),
            closure: closure.clone(),
            // Regular function expressions have dynamic `this`
            // (determined by the call site), like declarations. Only
            // arrows capture lexical `this`.
            this: None,
            async_: lit.async_,
            generator: lit.generator,
            strict: crate::runtime::body_is_strict(lit.body),
        }));
        if let Some(n) = name {
            if !is_method {
                closure.borrow_mut().define(n.clone(), f.clone());
            }
        }
        Ok(f)
    }

    /// An arrow: no `name`, lexical `this`, and an expression body wrapped in
    /// a `return`.
    pub(crate) fn eval_arrow(&mut self, params: &[String], body: &ArrowBody, async_: bool, env: &Env) -> Result<Value> {
        let body_stmts = match body {
            ArrowBody::Expr(e) => vec![Stmt::Return(Some(e.clone()))],
            ArrowBody::Block(b) => b.clone(),
        };
        Ok(Value::Function(crate::runtime::gc::function(Function::User {
            name: None,
            params: std::rc::Rc::new(params.to_vec()),
            body: Rc::new(body_stmts),
            closure: env.clone(),
            this: self.this.clone(),
            async_: async_,
            generator: false,
            // An arrow never rebinds `this`; the flag is unused.
            strict: true,
        })))
    }
}
