//! UTF-16 text semantics and radix formatting behind JavaScript's string
//! built-ins (ADR 0075).
//!
//! It holds the pure half: a string's `length` in UTF-16 code units, the unit at
//! an index, a slice by units, the character index of a unit offset, the ASCII
//! cache that keeps those O(1) on the strings a page actually holds, and the
//! radix formatter.
//!
//! It reads no JavaScript `Value` and no interpreter, so `swiftforge-js` depends
//! on it and not the other way round. The surface is one list at the root; the
//! modules behind it are private.

mod radix;
mod utf16;

pub use self::radix::{fmt_number_pub, format_radix};
pub use self::utf16::{
    char_index_of_utf16, chars_slice, string_is_ascii, utf16_char_at, utf16_char_at_rc,
    utf16_code_point_at, utf16_code_point_at_rc, utf16_len, utf16_len_rc, utf16_offset,
    utf16_slice, utf16_slice_rc, utf16_to_byte, utf16_unit_at_rc,
};
