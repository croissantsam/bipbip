//! A recursive-descent / Pratt parser producing an AST.

use crate::ast::*;
use crate::error::{syntax, Result};
use crate::lexer::{lex, Token, TokenKind};

pub fn debug_parse(src: &str) {
    let tokens = crate::lexer::lex(src).unwrap();
    let mut parser = Parser {
        tokens,
        pos: 0,
        strict: false,
        await_op: false,
        await_reserved: false,
        await_blocked: false,
        await_ref_blocked: false,
        yield_ctx: false,
        super_ctx: false,
        super_call_ctx: false,
        module_code: false,
    };
    eprintln!("Initial pos: {}", parser.pos);
    let stmt1 = parser.parse_stmt().unwrap();
    eprintln!("After first stmt, pos: {}", parser.pos);
    eprintln!("Current token: {:?}", parser.peek());
    let stmt2 = parser.parse_stmt().unwrap();
    eprintln!("After second stmt, pos: {}", parser.pos);
    eprintln!("Stmt1: {:?}", stmt1);
    eprintln!("Stmt2: {:?}", stmt2);
}

/// Parse source into a [`Program`].
pub fn parse(src: &str) -> Result<Program> {
    parse_with(src, false)
}

/// Parse an ES module. A module is strict code, so every function body it
/// contains is strict too: each one is marked with a `"use strict"` directive,
/// which is what keeps `this` undefined on a call with no receiver.
pub fn parse_module(src: &str) -> Result<Program> {
    parse_with(src, true)
}

fn parse_with(src: &str, strict: bool) -> Result<Program> {
    let tokens = if strict {
        crate::lexer::lex_module(src)?
    } else {
        lex(src)?
    };
    let mut p = Parser {
        tokens,
        pos: 0,
        strict,
        // Module code is strict and reserves `await`: `await x` is an
        // operator there, and `var await` is a SyntaxError.
        await_op: strict,
        await_reserved: strict,
        await_blocked: false,
        await_ref_blocked: false,
        yield_ctx: false,
        super_ctx: false,
        super_call_ctx: false,
        module_code: strict,
    };
    p.parse_program().map_err(|e| {
        let t = p.tokens.get(p.pos).cloned();
        crate::error::Error::new(format!(
            "{} [line {}, offset {}, token {:?}]",
            e,
            t.as_ref().map(|t| t.line).unwrap_or(0),
            t.as_ref().map(|t| t.offset).unwrap_or(0),
            t.as_ref().map(|t| t.kind.clone()).unwrap_or(TokenKind::Eof)
        ))
    })
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    /// The code being parsed is strict: a module, a class body, or code after
    /// a `"use strict"` directive. Strict function bodies get a
    /// `"use strict"` directive so the interpreter treats them as strict.
    strict: bool,
    /// `await expr` is allowed here: an async function or arrow body, or
    /// module top level.
    await_op: bool,
    /// `await` is a reserved name here: module code, or anywhere inside an
    /// async function. Unlike the operator, it survives a nested plain
    /// function, so `async function f(){ function g(await){} }` is an error.
    await_reserved: bool,
    /// `await` may not be a name here because a class static block or a field
    /// initializer encloses it. Unlike `await_reserved`, the rule stops at the
    /// next function or arrow boundary.
    await_blocked: bool,
    /// `await` may not even be a reference here, because a static block or a
    /// field initializer encloses it. This one crosses function boundaries too.
    await_ref_blocked: bool,
    /// The enclosing code reserves `yield` as a keyword: a generator body.
    yield_ctx: bool,
    /// The enclosing code has a home object, so `super.x` is allowed: a method
    /// body, a field initializer or a static block.
    super_ctx: bool,
    /// `super(...)` is allowed: only a derived class constructor.
    super_call_ctx: bool,
    /// The whole source is a module: `await` is a reserved word at every depth
    /// there, a function expression's name included.
    module_code: bool,
}

/// The keyword context around a nested function body, saved so the caller can
/// put it back. `await`, `yield` and `super` mean something only in their own
/// function or method.
pub(crate) struct FnCtx {
    await_op: bool,
    await_reserved: bool,
    await_blocked: bool,
    await_ref_blocked: bool,
    yield_ctx: bool,
    super_ctx: bool,
    super_call_ctx: bool,
}

impl Parser {
    /// Start a function body: `await` and `yield` are keywords only in their
    /// own function, and `super` is not visible through a plain function.
    pub(crate) fn enter_function(&mut self, async_: bool, generator: bool) -> FnCtx {
        let saved = FnCtx {
            await_op: self.await_op,
            await_reserved: self.await_reserved,
            await_blocked: self.await_blocked,
            await_ref_blocked: self.await_ref_blocked,
            yield_ctx: self.yield_ctx,
            super_ctx: self.super_ctx,
            super_call_ctx: self.super_call_ctx,
        };
        self.await_op = async_;
        self.await_reserved = saved.await_reserved || async_;
        // A function body ends the static-block restriction on `await` used as
        // a name or a reference. An arrow body ends the name rule only.
        self.await_blocked = false;
        self.await_ref_blocked = false;
        self.yield_ctx = generator;
        self.super_ctx = false;
        self.super_call_ctx = false;
        saved
    }

    /// Start an arrow body. An arrow is not a method, but it inherits `super`:
    /// `(_ => super.x)()` inside a method keeps the method's home object.
    pub(crate) fn enter_arrow(&mut self, async_: bool) -> FnCtx {
        let saved = self.enter_function(async_, false);
        self.super_ctx = saved.super_ctx;
        self.super_call_ctx = saved.super_call_ctx;
        // An arrow is not a function boundary for the static-block reference
        // rule: `((x = await) => 0)` in a static block is a SyntaxError.
        self.await_ref_blocked = saved.await_ref_blocked;
        saved
    }

    /// A nested parse of `src` with this parser's flags: a template hole keeps
    /// the keyword context around it, so `` `${yield}` `` in a generator is a
    /// yield expression and not a name.
    pub(crate) fn nested(&self, src: &str) -> Result<Parser> {
        Ok(Parser {
            tokens: lex(src)?,
            pos: 0,
            strict: self.strict,
            await_op: self.await_op,
            await_reserved: self.await_reserved,
            await_blocked: self.await_blocked,
            await_ref_blocked: self.await_ref_blocked,
            yield_ctx: self.yield_ctx,
            super_ctx: self.super_ctx,
            super_call_ctx: self.super_call_ctx,
            module_code: self.module_code,
        })
    }

    /// A function expression's own name is a binding inside the function, not
    /// in the generator that contains it: `(function yield(){})` inside a
    /// generator is legal sloppy code, and an error only in strict code.
    pub(crate) fn check_function_expression_name(&self, name: &str) -> Result<()> {
        if name == "super" {
            return Err(syntax("'super' is not a valid function name"));
        }
        // Inside an async function a nested function expression may be named
        // `await`; in a module it may not.
        if name == "await" && self.module_code {
            return Err(syntax("'await' is not a valid function name in a module"));
        }
        if name == "yield" && self.strict {
            return Err(syntax("'yield' is not a valid function name in strict code"));
        }
        if self.strict && (name == "eval" || name == "arguments") {
            return Err(syntax(format!(
                "'{name}' is not a valid function name in strict code"
            )));
        }
        Ok(())
    }

    /// Put back the context `enter_function` saved.
    pub(crate) fn leave_function(&mut self, saved: FnCtx) {
        self.await_op = saved.await_op;
        self.await_reserved = saved.await_reserved;
        self.await_blocked = saved.await_blocked;
        self.await_ref_blocked = saved.await_ref_blocked;
        self.yield_ctx = saved.yield_ctx;
        self.super_ctx = saved.super_ctx;
        self.super_call_ctx = saved.super_call_ctx;
    }

    /// A name may not be bound where the context reserves it: `await` in async
    /// code, `yield` in a generator or in strict code, `super` anywhere.
    pub(crate) fn check_binding(&self, name: &str) -> Result<()> {
        if name == "super" {
            return Err(syntax("'super' is not a valid binding name"));
        }
        // A reserved word is never a name, plainly or through an escape
        // (`var break` and `var \u{62}reak` are the same SyntaxError).
        if crate::parser::desugar::is_reserved_word(name) {
            return Err(syntax(format!("'{name}' is a reserved word")));
        }
        if name == "await" && (self.await_reserved || self.await_blocked) {
            return Err(syntax("'await' is not a valid binding name here"));
        }
        if name == "yield" && (self.yield_ctx || self.strict) {
            return Err(syntax("'yield' is not a valid binding name here"));
        }
        // Strict code reserves these two as names outside a parameter list.
        if self.strict && (name == "eval" || name == "arguments") {
            return Err(syntax(format!(
                "'{name}' is not a valid binding name in strict code"
            )));
        }
        Ok(())
    }

    /// The text of a directive, when `stmt` (parsed from token `before`) is one
    /// bare string-literal statement. A string that used an escape is not a
    /// directive: `"use\x20strict"` must not switch the code to strict.
    fn directive_text(&self, before: usize, stmt: &Stmt) -> Option<String> {
        let consumed = self.pos - before;
        if consumed != 1 && consumed != 2 {
            return None;
        }
        if self.tokens.get(before).is_some_and(|t| t.escaped) {
            return None;
        }
        match stmt {
            Stmt::Expr(Expr::String(s)) => Some(s.clone()),
            _ => None,
        }
    }

    /// Reject a legacy octal literal or escape anywhere in a strict token
    /// range: `010`, `\1`, `\8` are SyntaxErrors there.
    pub(crate) fn reject_legacy_octal(&self, from: usize, to: usize) -> Result<()> {
        let to = to.min(self.tokens.len());
        if let Some(tok) = self.tokens.get(from..to).and_then(|t| t.iter().find(|t| t.legacy_octal)) {
            return Err(syntax(format!(
                "legacy octal syntax is not allowed in strict code at line {}",
                tok.line
            )));
        }
        Ok(())
    }
}

mod stmt;
mod class;
mod flow;
mod expr;
mod postfix;
mod declarators;
mod desugar;
mod target;

pub(crate) use class::{bound_names, has_duplicates, ParamInfo, ParamKind};
pub(crate) use desugar::*;
