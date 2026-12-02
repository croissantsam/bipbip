//! A recursive-descent / Pratt parser producing an AST.

use crate::ast::*;
use crate::error::{syntax, Result};
use crate::lexer::{lex, Token, TokenKind};

pub fn debug_parse(src: &str) {
    let tokens = crate::lexer::lex(src).unwrap();
    let mut parser = Parser { tokens, pos: 0 };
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
    let tokens = lex(src)?;
    let mut p = Parser { tokens, pos: 0 };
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
}

mod stmt;
mod class;
mod flow;
mod expr;
mod postfix;
mod desugar;

pub(crate) use desugar::*;
