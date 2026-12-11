//! A small, non-spec-complete HTML tokenizer.
//!
//! Emits a stream of [`Token`]s. Character references, rawtext elements
//! (script/style) and a few attributes edge cases are handled; full HTML5
//! tokenization states are out of scope for M1.

/// A lexical token.
#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    Doctype,
    StartTag {
        name: String,
        attributes: Vec<(String, String)>,
        self_closing: bool,
    },
    EndTag {
        name: String,
    },
    Comment(String),
    Text(String),
    Eof,
}

/// A token plus its source byte range (for diagnostics).
#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
}

/// Tokenize `input` into a vector of tokens ending with `Eof`.
pub fn tokenize(input: &str) -> Vec<Token> {
    Tokenizer {
        input,
        pos: 0,
        tokens: Vec::new(),
    }
    .run()
}

struct Tokenizer<'a> {
    input: &'a str,
    pos: usize,
    tokens: Vec<Token>,
}

impl<'a> Tokenizer<'a> {
    fn rest(&self) -> &'a str {
        &self.input[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }

    fn starts_with(&self, s: &str) -> bool {
        self.rest().starts_with(s)
    }

    /// Case-insensitive `starts_with` that does not allocate a copy of the
    /// remaining input (critical for large rawtext blocks).
    fn starts_with_ignore_ascii_case(&self, s: &str) -> bool {
        let rest = self.rest();
        rest.len() >= s.len() && rest.as_bytes()[..s.len()].eq_ignore_ascii_case(s.as_bytes())
    }

    fn run(mut self) -> Vec<Token> {
        while self.pos < self.input.len() {
            if self.starts_with("<!--") {
                self.consume_comment();
            } else if self.starts_with("<?") {
                // A bogus comment, as in the HTML spec: `<?` is not a tag, it
                // starts a comment whose data keeps the `?`. lit-html writes its
                // template markers as `<?lit$…$>`, which is exactly this form.
                self.consume_bogus_comment();
            } else if self.starts_with("<!") {
                self.consume_doctype();
            } else if self.starts_with("</") {
                self.consume_end_tag();
            } else if self.peek() == Some('<') {
                self.consume_start_tag();
            } else {
                self.consume_text();
            }
        }
        self.tokens.push(Token {
            kind: TokenKind::Eof,
        });
        self.tokens
    }

    fn consume_text(&mut self) {
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c == '<' {
                break;
            }
            self.bump();
        }
        if self.pos > start {
            let text = decode_entities(&self.input[start..self.pos]);
            self.tokens.push(Token {
                kind: TokenKind::Text(text),
            });
        } else {
            // Defensive: avoid an infinite loop on a stray '<'.
            self.bump();
        }
    }

    fn consume_comment(&mut self) {
        // Skip "<!--"
        self.pos += 4;
        let start = self.pos;
        while self.pos < self.input.len() && !self.starts_with("-->") {
            self.bump();
        }
        let body = self.input[start..self.pos].to_string();
        // Skip "-->"
        if self.starts_with("-->") {
            self.pos += 3;
        }
        self.tokens.push(Token {
            kind: TokenKind::Comment(body),
        });
    }

    /// `<?…>`: a comment whose data starts at the `?`, up to the closing `>`.
    fn consume_bogus_comment(&mut self) {
        self.pos += 1; // skip '<'
        let start = self.pos;
        while self.pos < self.input.len() && !self.starts_with(">") {
            self.bump();
        }
        let body = self.input[start..self.pos].to_string();
        if self.starts_with(">") {
            self.pos += 1;
        }
        self.tokens.push(Token {
            kind: TokenKind::Comment(body),
        });
    }

    fn consume_doctype(&mut self) {
        let start = self.pos;
        while let Some(c) = self.peek() {
            self.bump();
            if c == '>' {
                break;
            }
        }
        let raw = self.input[start..self.pos].to_string();
        self.tokens.push(Token {
            kind: TokenKind::Doctype,
        });
        // Keep raw available for diagnostics via a comment-free path; M1 ignores it.
        let _ = raw;
    }

    fn consume_end_tag(&mut self) {
        self.pos += 2; // "</"
        let name = self.read_tag_name();
        self.skip_to_tag_end();
        self.tokens.push(Token {
            kind: TokenKind::EndTag { name },
        });
    }

    fn consume_start_tag(&mut self) {
        self.pos += 1; // "<"
        let name = self.read_tag_name();
        let attributes = self.read_attributes();
        let self_closing = self.consume_tag_end();
        let rawtext = matches!(name.as_str(), "script" | "style");
        self.tokens.push(Token {
            kind: TokenKind::StartTag {
                name: name.clone(),
                attributes,
                self_closing,
            },
        });
        if rawtext {
            self.consume_rawtext(&name);
        }
    }

    /// For rawtext elements, everything up to the matching end tag is text.
    fn consume_rawtext(&mut self, name: &str) {
        let start = self.pos;
        let end_pat = format!("</{name}");
        while self.pos < self.input.len() && !self.starts_with_ignore_ascii_case(&end_pat) {
            self.bump();
        }
        if self.pos > start {
            self.tokens.push(Token {
                kind: TokenKind::Text(self.input[start..self.pos].to_string()),
            });
        }
        if self.starts_with("</") || self.starts_with_ignore_ascii_case(&end_pat) {
            self.consume_end_tag();
        }
    }

    fn read_tag_name(&mut self) -> String {
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c.is_ascii_whitespace() || c == '>' || c == '/' {
                break;
            }
            self.bump();
        }
        self.input[start..self.pos].to_ascii_lowercase()
    }

    fn read_attributes(&mut self) -> Vec<(String, String)> {
        let mut attrs = Vec::new();
        loop {
            self.skip_whitespace();
            match self.peek() {
                None => break,
                Some('>') => break,
                Some('/') => {
                    // A `/` that closes the tag belongs to the tag end: leave it
                    // for `consume_tag_end`, or `<rect/>` would be read as an
                    // open element and swallow its next sibling.
                    if self.at_self_closing_slash() {
                        break;
                    }
                    self.bump();
                    continue;
                }
                _ => {}
            }
            let name = self.read_attr_name();
            if name.is_empty() {
                // Avoid a stuck loop on unexpected characters.
                self.bump();
                continue;
            }
            self.skip_whitespace();
            let mut value = String::new();
            if self.peek() == Some('=') {
                self.bump();
                self.skip_whitespace();
                value = self.read_attr_value();
            }
            attrs.push((name, value));
        }
        attrs
    }

    fn read_attr_name(&mut self) -> String {
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c.is_ascii_whitespace() || c == '=' || c == '>' || c == '/' {
                break;
            }
            self.bump();
        }
        self.input[start..self.pos].to_ascii_lowercase()
    }

    fn read_attr_value(&mut self) -> String {
        match self.peek() {
            Some(q @ ('"' | '\'')) => {
                self.bump();
                let start = self.pos;
                while let Some(c) = self.peek() {
                    if c == q {
                        break;
                    }
                    self.bump();
                }
                let v = self.input[start..self.pos].to_string();
                if self.peek() == Some(q) {
                    self.bump();
                }
                decode_entities(&v)
            }
            _ => {
                let start = self.pos;
                while let Some(c) = self.peek() {
                    if c.is_ascii_whitespace() || c == '>' {
                        break;
                    }
                    self.bump();
                }
                decode_entities(&self.input[start..self.pos])
            }
        }
    }

    /// Whether the `/` at the cursor closes the tag (`<rect/>`, `<rect />`)
    /// rather than being a stray slash between attributes.
    fn at_self_closing_slash(&self) -> bool {
        let mut chars = self.rest().chars();
        if chars.next() != Some('/') {
            return false;
        }
        chars.find(|c| !c.is_ascii_whitespace()) == Some('>')
    }

    /// Consume up to and including '>'. Returns true if self-closing.
    fn consume_tag_end(&mut self) -> bool {
        let mut self_closing = false;
        while let Some(c) = self.peek() {
            self.bump();
            if c == '/' {
                self_closing = true;
            } else if c == '>' {
                break;
            }
        }
        self_closing
    }

    fn skip_to_tag_end(&mut self) {
        while let Some(c) = self.bump() {
            if c == '>' {
                break;
            }
        }
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek(), Some(c) if c.is_ascii_whitespace()) {
            self.bump();
        }
    }
}

/// Decode the character references in `s`, leaving an unknown `&` as it is.
fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp + 1..];
        match decode_reference(rest) {
            Some((text, consumed)) => {
                out.push_str(&text);
                rest = &rest[consumed..];
            }
            None => out.push('&'),
        }
    }
    out.push_str(rest);
    out
}

/// Decode the reference that follows an `&`: its replacement text and the
/// bytes it used. `None` leaves the `&` in place, as a browser does for a name
/// nothing declares.
fn decode_reference(rest: &str) -> Option<(String, usize)> {
    if let Some((c, consumed)) = decode_numeric(rest) {
        return Some((c.to_string(), consumed));
    }
    let (text, consumed) = decode_named(rest)?;
    Some((text.to_string(), consumed))
}

/// `#123` or `#x1F600`, with the `;` optional. Code points a document cannot
/// carry become U+FFFD, and a C1 value follows the standard's Windows-1252
/// table instead of a control character.
fn decode_numeric(rest: &str) -> Option<(char, usize)> {
    let (hex, digits_at) = if rest.starts_with("#x") || rest.starts_with("#X") {
        (true, 2)
    } else if rest.starts_with('#') {
        (false, 1)
    } else {
        return None;
    };
    let bytes = rest.as_bytes();
    let mut end = digits_at;
    while end < bytes.len()
        && (if hex {
            bytes[end].is_ascii_hexdigit()
        } else {
            bytes[end].is_ascii_digit()
        })
    {
        end += 1;
    }
    if end == digits_at {
        return None;
    }
    let raw = &rest[digits_at..end];
    let value = if hex {
        u32::from_str_radix(raw, 16).ok()?
    } else {
        raw.parse::<u32>().ok()?
    };
    let consumed = end + usize::from(bytes.get(end) == Some(&b';'));
    Some((numeric_char(value), consumed))
}

/// A numeric reference's value as a character, after the standard's
/// replacement rules.
fn numeric_char(value: u32) -> char {
    let mapped = match value {
        0x00 => 0xFFFD,
        // A numeric reference in the C1 range names the Windows-1252
        // character at that byte, not the control code.
        0x80 => 0x20AC,
        0x82 => 0x201A,
        0x83 => 0x0192,
        0x84 => 0x201E,
        0x85 => 0x2026,
        0x86 => 0x2020,
        0x87 => 0x2021,
        0x88 => 0x02C6,
        0x89 => 0x2030,
        0x8A => 0x0160,
        0x8B => 0x2039,
        0x8C => 0x0152,
        0x8E => 0x017D,
        0x91 => 0x2018,
        0x92 => 0x2019,
        0x93 => 0x201C,
        0x94 => 0x201D,
        0x95 => 0x2022,
        0x96 => 0x2013,
        0x97 => 0x2014,
        0x98 => 0x02DC,
        0x99 => 0x2122,
        0x9A => 0x0161,
        0x9B => 0x203A,
        0x9C => 0x0153,
        0x9E => 0x017E,
        0x9F => 0x0178,
        0xD800..=0xDFFF => 0xFFFD,
        _ => value,
    };
    char::from_u32(mapped).unwrap_or('\u{FFFD}')
}

/// The longest name the standard defines is 31 characters; a longer run is
/// not a reference.
const MAX_NAME: usize = 32;

/// A named reference, with or without its `;`. The longest name that matches
/// wins, so `&notin;` is one reference and `&notit;` is `&not` followed by
/// `it;`, as the standard's longest-match rule says.
fn decode_named(rest: &str) -> Option<(&'static str, usize)> {
    let bytes = rest.as_bytes();
    let mut end = 0;
    while end < bytes.len() && end < MAX_NAME && bytes[end].is_ascii_alphanumeric() {
        end += 1;
    }
    for len in (1..=end).rev() {
        let name = &rest[..len];
        if bytes.get(len) == Some(&b';') {
            if let Some(text) = crate::entities::named(name) {
                return Some((text, len + 1));
            }
        }
        if let Some(text) = crate::entities::legacy(name) {
            return Some((text, len));
        }
    }
    None
}
