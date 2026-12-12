//! The JavaScript front end: the lexer, the AST and the recursive-descent
//! parser (ADR 0053).
//!
//! It reads source text and answers an [`ast::Program`]. It holds no value, no
//! environment and no host, which is what lets `swiftforge-js` depend on it and
//! not the other way round: the interpreter is the only caller.

pub mod ast;
pub mod error;
pub mod lexer;
mod lexer_char;
mod lexer_kind;
pub mod parser;
mod regex_literal;

pub use error::{Error, Result};
pub use parser::{parse, parse_module};
