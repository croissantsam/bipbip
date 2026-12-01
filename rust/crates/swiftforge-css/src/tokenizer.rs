//! A minimal CSS tokenizer sufficient for M1 declarations and selectors.

/// A CSS token.
#[derive(Debug, Clone, PartialEq)]
pub enum CssToken {
    /// An identifier or keyword.
    Ident(String),
    /// A hash token like `#abc`.
    Hash(String),
    /// A number (possibly with unit) as raw text.
    Number(String),
    /// A dimension like `10px`.
    Dimension(String),
    /// A single punctuation character.
    Delim(char),
    /// A run of whitespace (collapsed).
    Whitespace,
    /// End of input.
    Eof,
}

/// Tokenize CSS text.
pub fn tokenize(input: &str) -> Vec<CssToken> {
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            // Collapse whitespace runs.
            if !matches!(out.last(), Some(CssToken::Whitespace) | None) {
                out.push(CssToken::Whitespace);
            }
            continue;
        }
        match c {
            '-' if chars.get(i + 1) == Some(&'-') => {
                // Custom property / identifier starting with --.
                let start = i;
                let mut j = i + 2;
                while j < chars.len()
                    && (chars[j].is_ascii_alphanumeric() || chars[j] == '_' || chars[j] == '-')
                {
                    j += 1;
                }
                out.push(CssToken::Ident(chars[start..j].iter().collect()));
                i = j;
            }
            '#' => {
                let start = i + 1;
                let mut j = start;
                while j < chars.len() && (chars[j].is_ascii_alphanumeric()) {
                    j += 1;
                }
                out.push(CssToken::Hash(chars[start..j].iter().collect()));
                i = j;
            }
            c if c.is_ascii_digit()
                || (c == '-' && matches!(chars.get(i + 1), Some(d) if d.is_ascii_digit() || d == &'.'))
                || (c == '.' && matches!(chars.get(i + 1), Some(d) if d.is_ascii_digit())) => {
                let start = i;
                let mut j = i;
                while j < chars.len()
                    && (chars[j].is_ascii_digit() || chars[j] == '.' || chars[j] == '-')
                {
                    j += 1;
                }
                // Unit letters immediately following.
                let num_end = j;
                while j < chars.len() && chars[j].is_ascii_alphabetic() {
                    j += 1;
                }
                let text: String = chars[start..j].iter().collect();
                if j > num_end {
                    out.push(CssToken::Dimension(text));
                } else {
                    out.push(CssToken::Number(text));
                }
                i = j;
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                let start = i;
                let mut j = i;
                while j < chars.len()
                    && (chars[j].is_ascii_alphanumeric() || chars[j] == '_' || chars[j] == '-')
                {
                    j += 1;
                }
                out.push(CssToken::Ident(chars[start..j].iter().collect()));
                i = j;
            }
            _ => {
                out.push(CssToken::Delim(c));
                i += 1;
            }
        }
    }
    out.push(CssToken::Eof);
    out
}