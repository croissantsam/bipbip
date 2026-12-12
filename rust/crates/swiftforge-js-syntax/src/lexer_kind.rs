//! The token an identifier name spells.
//!
//! `break` is a keyword, but `br\u{65}ak` is not: both spell the same name, so
//! the escape is decoded before this lookup and the escaped spelling of a
//! keyword is the keyword itself. A name that spells no keyword is an
//! [`TokenKind::Identifier`].

use crate::lexer::TokenKind;

/// The token for an identifier name, escapes already decoded.
pub(crate) fn ident_kind(s: &str) -> TokenKind {
    match s {
        "let" => TokenKind::Let,
        "const" => TokenKind::Const,
        "var" => TokenKind::Var,
        "function" => TokenKind::Function,
        "return" => TokenKind::Return,
        "if" => TokenKind::If,
        "else" => TokenKind::Else,
        "while" => TokenKind::While,
        "do" => TokenKind::Do,
        "for" => TokenKind::For,
        "break" => TokenKind::Break,
        "continue" => TokenKind::Continue,
        "switch" => TokenKind::Switch,
        "case" => TokenKind::Case,
        "default" => TokenKind::Default,
        "true" => TokenKind::True,
        "false" => TokenKind::False,
        "null" => TokenKind::NullKw,
        "this" => TokenKind::This,
        "new" => TokenKind::New,
        "throw" => TokenKind::Throw,
        "async" => TokenKind::Async,
        "typeof" => TokenKind::Typeof,
        "void" => TokenKind::Void,
        "delete" => TokenKind::Delete,
        "yield" => TokenKind::Yield,
        "await" => TokenKind::Await,
        "import" => TokenKind::Import,
        "export" => TokenKind::Export,
        "from" => TokenKind::From,
        "undefined" => TokenKind::Undefined,
        _ => TokenKind::Identifier(s.to_string()),
    }
}
