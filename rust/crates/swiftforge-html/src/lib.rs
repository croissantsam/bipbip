//! HTML tokenizer and tree builder.
//!
//! This is an incremental, spec-shaped subset — not a complete HTML5 parser.
//! It handles the document/element/text/comment/doctype/attribute cases needed
//! for static documents in M1, with basic error recovery. Unsupported
//! constructs are documented in docs/standards/html.md.

mod entities;
mod parser;
mod tokenizer;

pub use parser::{parse, parse_fragment, parse_fragment_in_context};
pub use tokenizer::{tokenize, Token, TokenKind};