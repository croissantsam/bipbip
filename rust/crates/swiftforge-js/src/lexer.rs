//! Token definitions and lexer.

use crate::error::{syntax, Result};

/// A token kind.
#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    // Literals
    Number(f64),
    String(String),
    Template(String),
    Regex(String, String),
    Bool(bool),
    Null,
    Undefined,
    Identifier(String),
    // Keywords
    Let,
    Const,
    Var,
    Function,
    Return,
    If,
    Else,
    While,
    Do,
    For,
    Break,
    Continue,
    Switch,
    Case,
    Default,
    True,
    False,
    NullKw,
    This,
    New,
    Throw,
    Async,
    Await,
    Typeof,
    Void,
    Delete,
    Yield,
    Import,
    Export,
    From,
    // Punctuators / operators
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Semicolon,
    Comma,
    Dot,
    Colon,
    Question,
    QuestionDot,
    Coalesce,
    // Operators
    Assign,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    EqEq,
    EqEqEq,
    NotEq,
    NotEqEq,
    Lt,
    Gt,
    LtEq,
    GtEq,
    GtGt,
    GtGtGt,
    LtLt,
    And,
    Or,
    BitAnd,
    BitOr,
    BitXor,
    BitNot,
    PipeEq,
    AmpEq,
    ShlEq,
    ShrEq,
    UShrEq,
    CoalesceEq,
    OrEq,
    AndEq,
    StarStar,
    StarStarEq,
    Not,
    PlusPlus,
    MinusMinus,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    PercentEq,
    CaretEq,
    Arrow,
    Spread,
    Eof,
}

/// A token with its source line.
#[derive(Debug, Clone)]
pub struct Token {
    pub kind: TokenKind,
    pub line: u32,
    /// Character offset in the source (for diagnostics).
    pub offset: usize,
}

/// Lex source text into tokens.
pub fn lex(src: &str) -> Result<Vec<Token>> {
    Lexer::new(src).run()
}

struct Lexer<'a> {
    chars: Vec<char>,
    pos: usize,
    line: u32,
    _src: &'a str,
}

impl<'a> Lexer<'a> {
    fn new(src: &'a str) -> Self {
        Lexer {
            chars: src.chars().collect(),
            pos: 0,
            line: 1,
            _src: src,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek2(&self) -> Option<char> {
        self.chars.get(self.pos + 1).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += 1;
        if c == '\n' {
            self.line += 1;
        }
        Some(c)
    }

    fn run(mut self) -> Result<Vec<Token>> {
        let mut out = Vec::new();
        loop {
            self.skip_trivia();
            let line = self.line;
            let offset = self.pos;
            let Some(c) = self.peek() else {
                out.push(Token {
                    kind: TokenKind::Eof,
                    line,
                    offset,
                });
                break;
            };
            let kind = match c {
                c if c.is_ascii_digit() => self.lex_number()?,
                '.' if self.peek2().map(|c| c.is_ascii_digit()).unwrap_or(false) => self.lex_number()?,
                '"' | '\'' => self.lex_string(c)?,
                '`' => self.lex_template()?,
                '/' if self.regex_allowed(&out) => self.lex_regex()?,
                '#' if self.peek2().map(|c| c.is_alphabetic() || c == '_' || c == '$').unwrap_or(false) => self.lex_private_ident(),
                c if c.is_alphabetic() || c == '_' || c == '$' => self.lex_ident(),
                _ => self.lex_punct()?,
            };
            out.push(Token { kind, line, offset });
        }
        Ok(out)
    }

    fn skip_trivia(&mut self) {
        loop {
            match self.peek() {
                Some(c) if c.is_whitespace() => {
                    self.bump();
                }
                Some('/') if self.peek2() == Some('/') => {
                    while let Some(c) = self.peek() {
                        if c == '\n' {
                            break;
                        }
                        self.bump();
                    }
                }
                Some('/') if self.peek2() == Some('*') => {
                    self.bump();
                    self.bump();
                    while let Some(c) = self.bump() {
                        if c == '*' && self.peek() == Some('/') {
                            self.bump();
                            break;
                        }
                    }
                }
                _ => break,
            }
        }
    }

    fn lex_number(&mut self) -> Result<TokenKind> {
        let start = self.pos;
        let mut has_leading_dot = false;
        if self.peek() == Some('.') {
            self.bump();
            has_leading_dot = true;
        }
        // Radix-prefixed literals: 0x / 0X, 0o / 0O, 0b / 0B (not after a
        // leading-dot float like `.5`).
        if !has_leading_dot && self.peek() == Some('0') {
            let radix = match self.chars.get(self.pos + 1) {
                Some('x') | Some('X') => Some(16u32),
                Some('o') | Some('O') => Some(8u32),
                Some('b') | Some('B') => Some(2u32),
                _ => None,
            };
            if let Some(radix) = radix {
                self.bump(); // '0'
                self.bump(); // prefix char
                let digits_start = self.pos;
                while matches!(self.peek(), Some(c) if c.is_digit(radix)) {
                    self.bump();
                }
                let digits: String = self.chars[digits_start..self.pos].iter().collect();
                let value = u128::from_str_radix(&digits, radix)
                    .map(|v| v as f64)
                    .unwrap_or(f64::NAN);
                return Ok(TokenKind::Number(value));
            }
        }
        while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
            self.bump();
        }
        // Handle trailing decimal point (e.g., `1.` or `1..toString` where first `.` is decimal)
        // Consume `.` if present (but not if we already consumed a leading dot like `.5`)
        if !has_leading_dot && self.peek() == Some('.') {
            self.bump(); // consume the decimal point
            // If followed by digits, consume them too (normal float)
            while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
                self.bump();
            }
        }
        if matches!(self.peek(), Some('e') | Some('E')) {
            self.bump();
            if matches!(self.peek(), Some('+') | Some('-')) { self.bump(); }
            while matches!(self.peek(), Some(c) if c.is_ascii_digit()) { self.bump(); }
        }
        let s: String = self.chars[start..self.pos].iter().collect();
        s.parse::<f64>()
            .map(TokenKind::Number)
            .map_err(|_| syntax(format!("bad number: {s}")))
    }

    fn lex_string(&mut self, quote: char) -> Result<TokenKind> {
        self.bump(); // opening quote
        let mut s = String::new();
        while let Some(c) = self.bump() {
            match c {
                c if c == quote => return Ok(TokenKind::String(s)),
                '\\' => {
                    let e = self.bump().unwrap_or('\\');
                    s.push(match e {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        other => other,
                    });
                }
                other => s.push(other),
            }
        }
        Err(syntax("unterminated string"))
    }

    /// Heuristic: a '/' starts a regex if the previous significant token is an
    /// operator, '(', ',', '=', return, or start of input.
    fn regex_allowed(&self, out: &[Token]) -> bool {
        match out.last() {
            None => true,
            Some(t) => match t.kind {
                // After `)` a `/` is usually division, but if the `)` closes a
                // control-flow header (`for(...)/re/`, `if(...)/re/`, …) the
                // body is a statement, so a `/` there starts a regex.
                TokenKind::RParen => self.paren_is_control_header(out),
                TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace
                | TokenKind::Comma | TokenKind::Semicolon | TokenKind::Assign | TokenKind::Colon
                | TokenKind::Return | TokenKind::Plus | TokenKind::Minus
                | TokenKind::Star | TokenKind::Slash | TokenKind::EqEq
                | TokenKind::EqEqEq | TokenKind::NotEq | TokenKind::NotEqEq
                | TokenKind::And | TokenKind::Or
                | TokenKind::Question | TokenKind::Arrow
                | TokenKind::Typeof | TokenKind::Void | TokenKind::Delete
                | TokenKind::Case | TokenKind::Throw | TokenKind::Not
                | TokenKind::BitNot => true,
                _ => false,
            },
        }
    }

    /// True if the trailing `)` in `out` closes a control-flow header.
    fn paren_is_control_header(&self, out: &[Token]) -> bool {
        let mut depth = 0i32;
        let mut i = out.len();
        while i > 0 {
            i -= 1;
            match out[i].kind {
                TokenKind::RParen => depth += 1,
                TokenKind::LParen => {
                    depth -= 1;
                    if depth == 0 {
                        return i > 0 && matches!(out[i - 1].kind,
                            TokenKind::For | TokenKind::If | TokenKind::While
                            | TokenKind::Switch);
                    }
                }
                _ => {}
            }
        }
        false
    }

    fn lex_regex(&mut self) -> Result<TokenKind> {
        self.bump(); // opening '/'
        let mut s = String::new();
        let mut in_class = false;
        while let Some(c) = self.bump() {
            match c {
                '\\' => { s.push('\\'); if let Some(e)=self.bump(){ s.push(e); } }
                '[' => { in_class = true; s.push(c); }
                ']' => { in_class = false; s.push(c); }
                '/' if !in_class => break,
                '\n' => return Err(syntax("unterminated regex")),
                c => s.push(c),
            }
        }
        // flags
        let mut flags = String::new();
        while matches!(self.peek(), Some(c) if c.is_ascii_alphabetic()) {
            flags.push(self.bump().unwrap());
        }
        Ok(TokenKind::Regex(s, flags))
    }

    fn lex_template(&mut self) -> Result<TokenKind> {
        self.bump(); // opening backtick
        let mut s = String::new();
        while let Some(c) = self.bump() {
            match c {
                '`' => return Ok(TokenKind::Template(s)),
                '\\' => {
                    let e = self.bump().unwrap_or('\\');
                    s.push(match e {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        other => other,
                    });
                }
                '$' if self.peek() == Some('{') => {
                    // Capture ${ ... } verbatim (balanced braces).
                    self.bump(); // consume '{'
                    s.push_str("${");
                    let mut depth = 1;
                    while let Some(ch) = self.bump() {
                        s.push(ch);
                        match ch {
                            '{' => depth += 1,
                            '}' => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                other => s.push(other),
            }
        }
        Err(syntax("unterminated template literal"))
    }

    fn lex_ident(&mut self) -> TokenKind {
        let start = self.pos;
        while matches!(self.peek(), Some(c) if c.is_alphanumeric() || c == '_' || c == '$') {
            self.bump();
        }
        let s: String = self.chars[start..self.pos].iter().collect();
        match s.as_str() {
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
            _ => TokenKind::Identifier(s),
        }
    }

    fn lex_private_ident(&mut self) -> TokenKind {
        // Consume leading '#'.
        self.bump();
        let start = self.pos;
        while matches!(self.peek(), Some(c) if c.is_alphanumeric() || c == '_' || c == '$') {
            self.bump();
        }
        let name: String = self.chars[start..self.pos].iter().collect();
        TokenKind::Identifier(format!("#{}", name))
    }

    /// Minified bundles use `\\uXXXX` escapes inside identifier names.
    fn lex_unicode_ident(&mut self) -> Result<TokenKind> {
        self.bump(); // backslash
        self.bump(); // 'u'
        let mut name = String::new();
        loop {
            let mut hex = String::new();
            for _ in 0..4 {
                if let Some(c) = self.bump() { hex.push(c); }
            }
            if let Ok(v) = u32::from_str_radix(&hex, 16) {
                if let Some(c) = char::from_u32(v) { name.push(c); }
            }
            while matches!(self.peek(), Some(c) if c.is_alphanumeric() || c == '_' || c == '$') {
                name.push(self.bump().unwrap());
            }
            if self.peek() == Some('\\') && self.peek2() == Some('u') {
                self.bump();
                self.bump();
                continue;
            }
            break;
        }
        Ok(TokenKind::Identifier(name))
    }

    fn lex_punct(&mut self) -> Result<TokenKind> {
        let c = self.bump().unwrap();
        let kind = match c {
            '(' => TokenKind::LParen,
            ')' => TokenKind::RParen,
            '{' => TokenKind::LBrace,
            '}' => TokenKind::RBrace,
            '[' => TokenKind::LBracket,
            ']' => TokenKind::RBracket,
            ';' => TokenKind::Semicolon,
            ',' => TokenKind::Comma,
            '.' if self.peek() == Some('.') && self.peek2() == Some('.') => {
                self.bump(); self.bump();
                TokenKind::Spread
            }
            '.' => TokenKind::Dot,
            '?' if self.peek() == Some('.') && !matches!(self.peek2(), Some(c) if c.is_ascii_digit()) => {
                self.bump();
                TokenKind::QuestionDot
            }
            '?' if self.peek() == Some('?') => {
                self.bump();
                if self.peek() == Some('=') { self.bump(); TokenKind::CoalesceEq }
                else { TokenKind::Coalesce }
            }
            '?' => TokenKind::Question,
            ':' => TokenKind::Colon,
            '+' => match self.peek() {
                Some('+') => {
                    self.bump();
                    TokenKind::PlusPlus
                }
                Some('=') => {
                    self.bump();
                    TokenKind::PlusEq
                }
                _ => TokenKind::Plus,
            },
            '-' => match self.peek() {
                Some('-') => {
                    self.bump();
                    TokenKind::MinusMinus
                }
                Some('=') => {
                    self.bump();
                    TokenKind::MinusEq
                }
                _ => TokenKind::Minus,
            },
            '*' => {
                if self.peek() == Some('*') {
                    self.bump();
                    if self.peek() == Some('=') { self.bump(); TokenKind::StarStarEq }
                    else { TokenKind::StarStar }
                } else if self.peek() == Some('=') {
                    self.bump();
                    TokenKind::StarEq
                } else {
                    TokenKind::Star
                }
            },
            '/' => {
                if self.peek() == Some('=') { self.bump(); TokenKind::SlashEq }
                else { TokenKind::Slash }
            }
            '%' => {
                if self.peek() == Some('=') { self.bump(); TokenKind::PercentEq }
                else { TokenKind::Percent }
            }
            '=' => match self.peek() {
                Some('=') => {
                    self.bump();
                    if self.peek() == Some('=') {
                        self.bump();
                        TokenKind::EqEqEq
                    } else {
                        TokenKind::EqEq
                    }
                }
                Some('>') => {
                    self.bump();
                    TokenKind::Arrow
                }
                _ => TokenKind::Assign,
            },
            '\\' if self.peek() == Some('u') => self.lex_unicode_ident()?,
            '~' => TokenKind::BitNot,
            '!' => match self.peek() {
                Some('=') => {
                    self.bump();
                    if self.peek() == Some('=') {
                        self.bump();
                        TokenKind::NotEqEq
                    } else {
                        TokenKind::NotEq
                    }
                }
                _ => TokenKind::Not,
            },
            '<' => {
                if self.peek() == Some('<') {
                    self.bump();
                    if self.peek() == Some('=') { self.bump(); TokenKind::ShlEq }
                    else { TokenKind::LtLt }
                } else if self.peek() == Some('=') {
                    self.bump();
                    TokenKind::LtEq
                } else {
                    TokenKind::Lt
                }
            },
            '>' => {
                if self.peek() == Some('>') {
                    self.bump();
                    if self.peek() == Some('>') {
                        self.bump();
                        if self.peek() == Some('=') { self.bump(); TokenKind::UShrEq }
                        else { TokenKind::GtGtGt }
                    } else if self.peek() == Some('=') { self.bump(); TokenKind::ShrEq }
                    else {
                        TokenKind::GtGt
                    }
                } else if self.peek() == Some('=') {
                    self.bump();
                    TokenKind::GtEq
                } else {
                    TokenKind::Gt
                }
            }
            '&' => {
                if self.peek() == Some('&') {
                    self.bump();
                    if self.peek() == Some('=') { self.bump(); TokenKind::AndEq }
                    else { TokenKind::And }
                } else if self.peek() == Some('=') {
                    self.bump();
                    TokenKind::AmpEq
                } else {
                    TokenKind::BitAnd
                }
            }
            '|' => {
                if self.peek() == Some('|') {
                    self.bump();
                    if self.peek() == Some('=') { self.bump(); TokenKind::OrEq }
                    else { TokenKind::Or }
                } else if self.peek() == Some('=') {
                    self.bump();
                    TokenKind::PipeEq
                } else {
                    TokenKind::BitOr
                }
            }
            '^' => {
                if self.peek() == Some('=') {
                    self.bump();
                    TokenKind::CaretEq
                } else {
                    TokenKind::BitXor
                }
            },
            other => {
                let snippet: String = self.chars[self.pos..].iter().take(40).collect();
                return Err(syntax(format!("unexpected char: {other} at line {} near {:?}", self.line, snippet)));
            }
        };
        Ok(kind)
    }
}