//! A recursive-descent / Pratt parser producing an AST.

use crate::ast::*;
use crate::error::{syntax, Result};
use crate::lexer::{lex, Token, TokenKind};

pub fn debug_parse(src: &str) {
    let tokens = crate::lexer::lex(src).unwrap();
    let mut parser = Parser { tokens, pos: 0, strict: false };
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
    let tokens = lex(src)?;
    let mut p = Parser { tokens, pos: 0, strict };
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
    /// The code being parsed is strict (a module): function bodies get a
    /// `"use strict"` directive so the interpreter treats them as strict.
    strict: bool,
}

mod stmt;
mod class;
mod flow;
mod expr;
mod postfix;
mod declarators;
mod desugar;

pub(crate) use desugar::*;
