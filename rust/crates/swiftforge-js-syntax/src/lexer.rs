//! Token definitions and lexer.

use crate::error::{syntax, Result};
use crate::lexer_char::{is_ident_continue, is_ident_start};
use crate::lexer_kind::ident_kind;

/// A token kind.
#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    // Literals
    Number(f64),
    /// A BigInt literal: its digits and radix prefix, without the `n` suffix
    /// (`123`, `0x1f`, `0b101`). The value is built at run time.
    BigInt(String),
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
    At,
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
    /// The number or string spells a legacy octal form (`010`, `\1`, `\8`).
    /// The parser rejects it when the token sits in strict code.
    pub legacy_octal: bool,
    /// The string literal used at least one `\` escape. A directive with an
    /// escape (`"use\x20strict"`) is not a Use Strict Directive.
    pub escaped: bool,
}

/// Lex source text into tokens.
pub fn lex(src: &str) -> Result<Vec<Token>> {
    Lexer::new(src, false).run()
}

/// Lex a module. A module has no Annex B HTML-like comments, so `<!--` is
/// three operators there instead of the start of a comment.
pub fn lex_module(src: &str) -> Result<Vec<Token>> {
    Lexer::new(src, true).run()
}

struct Lexer<'a> {
    chars: Vec<char>,
    pos: usize,
    line: u32,
    /// Module goal: drops the Annex B HTML-like comments.
    module: bool,
    /// Set while lexing the current token, copied onto it.
    legacy_octal: bool,
    escaped: bool,
    _src: &'a str,
}

impl<'a> Lexer<'a> {
    fn new(src: &'a str, module: bool) -> Self {
        Lexer {
            chars: src.chars().collect(),
            pos: 0,
            line: 1,
            module,
            legacy_octal: false,
            escaped: false,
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
        // A `#!` line is a comment only at the very start of the source; the
        // same two characters anywhere else stay a SyntaxError.
        if self.chars.starts_with(&['#', '!']) {
            while matches!(self.peek(), Some(c) if c != '\n') {
                self.bump();
            }
        }
        loop {
            self.skip_trivia();
            let line = self.line;
            let offset = self.pos;
            let Some(c) = self.peek() else {
                out.push(Token {
                    kind: TokenKind::Eof,
                    line,
                    offset,
                    legacy_octal: false,
                    escaped: false,
                });
                break;
            };
            self.legacy_octal = false;
            self.escaped = false;
            let kind = match c {
                c if c.is_ascii_digit() => self.lex_number()?,
                '.' if self.peek2().map(|c| c.is_ascii_digit()).unwrap_or(false) => self.lex_number()?,
                '"' | '\'' => self.lex_string(c)?,
                '`' => self.lex_template()?,
                '/' if self.regex_allowed(&out) => self.lex_regex()?,
                '#' if self
                    .peek2()
                    .map(|c| is_ident_start(c) || c == '\\')
                    .unwrap_or(false) =>
                {
                    self.lex_private_ident()?
                }
                c if is_ident_start(c) => self.lex_ident(),
                _ => self.lex_punct()?,
            };
            out.push(Token {
                kind,
                line,
                offset,
                legacy_octal: self.legacy_octal,
                escaped: self.escaped,
            });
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
                // Annex B HTML-like comments, for inline scripts: `<!--`
                // opens a line comment anywhere, `-->` only at the start of
                // a line. Without the second, `[23]\n-->[0]` reads as
                // `[23] -- > [0]`.
                Some('<') if !self.module && self.matches("<!--") => self.skip_to_line_end(),
                Some('-')
                    if !self.module && self.matches("-->") && self.at_line_start() =>
                {
                    self.skip_to_line_end()
                }
                _ => break,
            }
        }
    }

    /// True when `text` is what comes next in the source.
    fn matches(&self, text: &str) -> bool {
        text.chars()
            .enumerate()
            .all(|(i, c)| self.chars.get(self.pos + i) == Some(&c))
    }

    /// True when only spaces and tabs come before this position on its line.
    fn at_line_start(&self) -> bool {
        for i in (0..self.pos).rev() {
            match self.chars[i] {
                '\n' | '\r' => return true,
                ' ' | '\t' => continue,
                _ => return false,
            }
        }
        true
    }

    /// Consume the rest of a single-line comment, stopping before the break.
    fn skip_to_line_end(&mut self) {
        while let Some(c) = self.peek() {
            if c == '\n' {
                break;
            }
            self.bump();
        }
    }

    /// One run of digits in `radix`. A `_` is consumed only between two
    /// digits, as the NumericLiteralSeparator grammar says: `1_000` is one
    /// literal, while `1_` and `_1` are not.
    fn take_digits(&mut self, radix: u32) -> bool {
        let mut any = false;
        loop {
            match self.peek() {
                Some(c) if c.is_digit(radix) => {
                    self.bump();
                    any = true;
                }
                Some('_')
                    if any
                        && self
                            .chars
                            .get(self.pos + 1)
                            .map(|c| c.is_digit(radix))
                            .unwrap_or(false) =>
                {
                    self.bump();
                }
                _ => break,
            }
        }
        any
    }

    /// The literal's text from `start` to `end`, without its separators.
    fn number_text(&self, start: usize, end: usize) -> String {
        self.chars[start..end]
            .iter()
            .filter(|c| **c != '_')
            .collect()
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
                if !self.take_digits(radix) {
                    let text = self.number_text(start, self.pos);
                    return Err(syntax(format!("bad number: {text}")));
                }
                if self.peek() == Some('n') {
                    self.bump();
                    if matches!(self.peek(), Some(c) if c.is_alphanumeric() || c == '_') {
                        let text = self.number_text(start, self.pos);
                        return Err(syntax(format!("bad BigInt literal: {text}")));
                    }
                    return Ok(TokenKind::BigInt(self.number_text(start, self.pos - 1)));
                }
                if self.peek() == Some('_') {
                    return Err(syntax("a numeric separator must be between digits"));
                }
                if matches!(self.peek(), Some(c) if c.is_alphanumeric()) {
                    let text = self.number_text(start, self.pos);
                    return Err(syntax(format!("bad number: {text}")));
                }
                let text = self.number_text(start, self.pos);
                let digits = &text[2..];
                let value = u128::from_str_radix(digits, radix)
                    .map(|v| v as f64)
                    .unwrap_or(f64::NAN);
                return Ok(TokenKind::Number(value));
            }
        }
        self.take_digits(10);
        // Handle trailing decimal point (e.g., `1.` or `1..toString` where first `.` is decimal)
        // Consume `.` if present (but not if we already consumed a leading dot like `.5`)
        if !has_leading_dot && self.peek() == Some('.') {
            self.bump(); // consume the decimal point
            // If followed by digits, consume them too (normal float)
            self.take_digits(10);
        }
        let mut has_exponent = false;
        if matches!(self.peek(), Some('e') | Some('E')) {
            has_exponent = true;
            self.bump();
            if matches!(self.peek(), Some('+') | Some('-')) { self.bump(); }
            self.take_digits(10);
        }
        if self.peek() == Some('_') {
            return Err(syntax("a numeric separator must be between digits"));
        }
        if self.peek() == Some('n') {
            // `1n` is a BigInt; `1.5n` and `1e3n` are not a literal at all.
            if has_leading_dot || has_exponent || self.chars[start..self.pos].contains(&'.') {
                return Err(syntax("a BigInt literal cannot have a fraction or an exponent"));
            }
            self.bump();
            if matches!(self.peek(), Some(c) if c.is_alphanumeric() || c == '_') {
                let text = self.number_text(start, self.pos);
                return Err(syntax(format!("bad BigInt literal: {text}")));
            }
            let digits = self.number_text(start, self.pos - 1);
            if digits.is_empty() {
                return Err(syntax("bad BigInt literal"));
            }
            return Ok(TokenKind::BigInt(digits));
        }
        let s = self.number_text(start, self.pos);
        // `010`, `08`: the legacy forms strict code forbids. A `0` alone, a
        // fraction and an exponent are not legacy.
        if s.len() > 1 && s.starts_with('0') && s.as_bytes()[1].is_ascii_digit() {
            self.legacy_octal = true;
        }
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
                    self.escaped = true;
                    self.lex_escape(&mut s);
                }
                other => s.push(other),
            }
        }
        Err(syntax("unterminated string"))
    }

    /// Read `n` hex digits from the input, as `\xHH`/`\uHHHH` need.
    fn read_hex(&mut self, n: usize) -> Option<char> {
        let mut digits = String::with_capacity(n);
        for _ in 0..n {
            match self.peek() {
                Some(c) if c.is_ascii_hexdigit() => {
                    digits.push(c);
                    self.bump();
                }
                _ => return None,
            }
        }
        u32::from_str_radix(&digits, 16)
            .ok()
            .and_then(char::from_u32)
    }

    /// One `\` escape in a string or template literal. JS decodes the character
    /// escapes (`\n`, `\t`, `\b`, `\f`, `\v`, `\0`, `\xHH`, `\uHHHH`,
    /// `\u{H…}`) and a line continuation; anything else is the character after
    /// the backslash, which is how `\\`, `\'`, `\"` and the identity escapes
    /// (`'\d'` is `d`) keep their meaning. A lexer such as jison's builds its
    /// patterns out of these (`'\x00'`, `'\u2028'`), so a value left undecoded
    /// silently changes what the program asks for.
    fn lex_escape(&mut self, out: &mut String) {
        let e = match self.bump() {
            Some(e) => e,
            None => {
                out.push('\\');
                return;
            }
        };
        // A digit escape is legacy octal: `\1`-`\7`, `\8`, `\9`, and `\0`
        // followed by another digit. `\0` alone is the NUL escape.
        if e.is_ascii_digit()
            && (e != '0' || matches!(self.peek(), Some(c) if c.is_ascii_digit()))
        {
            self.legacy_octal = true;
        }
        match e {
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            'b' => out.push('\u{8}'),
            'f' => out.push('\u{c}'),
            'v' => out.push('\u{b}'),
            '0' => out.push('\u{0}'),
            'x' => match self.read_hex(2) {
                Some(c) => out.push(c),
                None => out.push('x'),
            },
            'u' => {
                if self.peek() == Some('{') {
                    self.bump();
                    let mut digits = String::new();
                    while let Some(c) = self.peek() {
                        if c == '}' {
                            self.bump();
                            break;
                        }
                        digits.push(c);
                        self.bump();
                    }
                    match u32::from_str_radix(&digits, 16)
                        .ok()
                        .and_then(char::from_u32)
                    {
                        Some(c) => out.push(c),
                        None => out.push('u'),
                    }
                } else {
                    match self.read_hex(4) {
                        Some(c) => out.push(c),
                        None => out.push('u'),
                    }
                }
            }
            // A backslash before a line terminator continues the line.
            '\n' => {}
            '\r' => {
                if self.peek() == Some('\n') {
                    self.bump();
                }
            }
            other => out.push(other),
        }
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
        // A literal the grammar rejects is a SyntaxError before it runs.
        crate::regex_literal::check_regex(&s, &flags)?;
        Ok(TokenKind::Regex(s, flags))
    }

    fn lex_template(&mut self) -> Result<TokenKind> {
        self.bump(); // opening backtick
        let mut s = String::new();
        while let Some(c) = self.bump() {
            match c {
                '`' => return Ok(TokenKind::Template(s)),
                '\\' => {
                    self.escaped = true;
                    self.lex_escape(&mut s);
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
        // A name can carry `\\uXXXX` escapes at its start (`\\u0275prov`, the
        // way minified bundles spell `ɵprov`) or inside it (`a\\u0062c`); the
        // escape is part of the same name, not a token of its own.
        let mut s = String::new();
        loop {
            while matches!(self.peek(), Some(c) if is_ident_continue(c)) {
                s.push(self.bump().unwrap());
            }
            if self.peek() == Some('\\') && self.peek2() == Some('u') {
                self.bump(); // backslash
                match self.ident_escape() {
                    Ok(c) => {
                        s.push(c);
                        continue;
                    }
                    Err(_) => break,
                }
            }
            break;
        }
        ident_kind(&s)
    }

    /// A private name: `#name`, where the name is an IdentifierName. It may
    /// hold `\uXXXX` and `\u{…}` escapes (`#\u{6F}` is `#o`), and the code
    /// points JavaScript allows beyond `char::is_alphanumeric` (`#℘`, `#ZW_\u200C_NJ`).
    fn lex_private_ident(&mut self) -> Result<TokenKind> {
        self.bump(); // '#'
        let mut name = String::new();
        loop {
            let next = match self.peek() {
                Some('\\') if self.peek2() == Some('u') => {
                    self.bump(); // the escape's backslash
                    Some(self.ident_escape()?)
                }
                Some(c) if is_ident_continue(c) => {
                    self.bump();
                    Some(c)
                }
                _ => None,
            };
            match next {
                Some(c) if name.is_empty() && !is_ident_start(c) => {
                    return Err(syntax("a private name starts with an identifier"));
                }
                Some(c) => name.push(c),
                None => break,
            }
        }
        if name.is_empty() {
            return Err(syntax("a private name needs a name after '#'"));
        }
        Ok(TokenKind::Identifier(format!("#{}", name)))
    }

    /// `uXXXX` or `u{…}` after the backslash: the code point an identifier
    /// escape spells.
    fn ident_escape(&mut self) -> Result<char> {
        self.bump(); // 'u'
        let mut hex = String::new();
        if self.peek() == Some('{') {
            self.bump();
            while let Some(c) = self.peek() {
                if c == '}' {
                    break;
                }
                hex.push(c);
                self.bump();
            }
            if self.peek() != Some('}') {
                return Err(syntax("bad \\u{} escape in an identifier"));
            }
            self.bump();
        } else {
            for _ in 0..4 {
                if let Some(c) = self.bump() {
                    hex.push(c);
                }
            }
        }
        u32::from_str_radix(&hex, 16)
            .ok()
            .and_then(char::from_u32)
            .filter(|c| !c.is_ascii() || is_ident_continue(*c))
            .ok_or_else(|| syntax("bad \\u escape in an identifier"))
    }

    /// Minified bundles use `\\uXXXX` escapes inside identifier names:
    /// `e.\\u0275prov` is the same name as `e.ɵprov`, and Angular looks its
    /// class metadata up by the plain name. The caller has already consumed
    /// the backslash, so this reads the `u` and its four hex digits. A shared
    /// prefix and further escapes continue the same name (`\\u0061bc`,
    /// `ab\\u0063`).
    fn lex_unicode_ident(&mut self) -> Result<TokenKind> {
        let mut name = String::new();
        loop {
            name.push(self.ident_escape()?);
            while matches!(self.peek(), Some(c) if is_ident_continue(c)) {
                name.push(self.bump().unwrap());
            }
            if self.peek() == Some('\\') && self.peek2() == Some('u') {
                self.bump(); // the next escape's backslash
                continue;
            }
            break;
        }
        // `\u{62}reak` spells the keyword, so it is the keyword. `async` stays
        // a plain name: an async arrow needs the word itself, so
        // `\u0061sync () => {}` is not one.
        if name == "async" {
            return Ok(TokenKind::Identifier(name));
        }
        Ok(ident_kind(&name))
    }

    fn lex_punct(&mut self) -> Result<TokenKind> {
        let c = self.bump().unwrap();
        let kind = match c {
            '@' => TokenKind::At,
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
            '+' => self.lex_plus(),
            '-' => self.lex_minus(),
            '*' => self.lex_star(),
            '/' => self.lex_slash(),
            '%' => self.lex_percent(),
            '=' => self.lex_assign(),
            '\\' if self.peek() == Some('u') => self.lex_unicode_ident()?,
            '~' => TokenKind::BitNot,
            '!' => self.lex_bang(),
            '<' => self.lex_lt(),
            '>' => self.lex_gt(),
            '&' => self.lex_amp(),
            '|' => self.lex_bar(),
            '^' => self.lex_xor(),
            other => {
                let snippet: String = self.chars[self.pos..].iter().take(40).collect();
                return Err(syntax(format!("unexpected char: {other} at line {} near {:?}", self.line, snippet)));
            }
        };
        Ok(kind)
    }
}

/// The operator lexers below split `lex_punct` by operator family. Each reads
/// one character at a time through `peek`/`bump` exactly as the single match
/// arm did, so the token and the width it consumed are unchanged.
impl<'a> Lexer<'a> {
    fn lex_plus(&mut self) -> TokenKind {
        match self.peek() {
            Some('+') => {
                self.bump();
                TokenKind::PlusPlus
            }
            Some('=') => {
                self.bump();
                TokenKind::PlusEq
            }
            _ => TokenKind::Plus,
        }
    }

    fn lex_minus(&mut self) -> TokenKind {
        match self.peek() {
            Some('-') => {
                self.bump();
                TokenKind::MinusMinus
            }
            Some('=') => {
                self.bump();
                TokenKind::MinusEq
            }
            _ => TokenKind::Minus,
        }
    }

    fn lex_star(&mut self) -> TokenKind {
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
    }

    fn lex_slash(&mut self) -> TokenKind {
        if self.peek() == Some('=') { self.bump(); TokenKind::SlashEq }
        else { TokenKind::Slash }
    }

    fn lex_percent(&mut self) -> TokenKind {
        if self.peek() == Some('=') { self.bump(); TokenKind::PercentEq }
        else { TokenKind::Percent }
    }

    fn lex_assign(&mut self) -> TokenKind {
        match self.peek() {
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
        }
    }

    fn lex_bang(&mut self) -> TokenKind {
        match self.peek() {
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
        }
    }

    fn lex_lt(&mut self) -> TokenKind {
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
    }

    fn lex_gt(&mut self) -> TokenKind {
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

    fn lex_amp(&mut self) -> TokenKind {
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

    fn lex_bar(&mut self) -> TokenKind {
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

    fn lex_xor(&mut self) -> TokenKind {
        if self.peek() == Some('=') {
            self.bump();
            TokenKind::CaretEq
        } else {
            TokenKind::BitXor
        }
    }
}