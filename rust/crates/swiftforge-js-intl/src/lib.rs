//! The text, number and date formatting library behind JavaScript's built-ins
//! (ADR 0071).
//!
//! It holds the pure half: the civil calendar, the IANA zone table, percent
//! and base64 codecs, collation, and number and date formatting. It reads no
//! JavaScript `Value` and no interpreter, which is what lets `swiftforge-js`
//! depend on it and not the other way round.

pub mod codecs;
pub mod collate;
pub mod date_format;
pub mod dates;
pub mod number;
pub mod timezone;
