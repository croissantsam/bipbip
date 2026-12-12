//! Which characters name an identifier.
//!
//! `char::is_alphabetic` and `char::is_alphanumeric` are not exactly the
//! JavaScript rule: `℘` (U+2118), `℮` (U+212E) and marks such as U+309B start
//! a name, and ZWNJ and ZWJ only continue one. No Unicode table is bundled, so
//! every non-ASCII code point is taken as an identifier character except those
//! two joiners. The lexer asks these two predicates instead.

/// A character that starts an identifier, `$` and `_` included.
pub(crate) fn is_ident_start(c: char) -> bool {
    c == '$'
        || c == '_'
        || c.is_alphabetic()
        || c == '\u{2118}'
        || c == '\u{212E}'
        || (!c.is_ascii() && !c.is_whitespace() && !c.is_control() && c != '\u{200C}' && c != '\u{200D}')
}

/// A character that continues an identifier.
pub(crate) fn is_ident_continue(c: char) -> bool {
    is_ident_start(c)
        || c.is_ascii_digit()
        || (!c.is_ascii() && !c.is_whitespace() && !c.is_control())
}
