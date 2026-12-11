//! The text, number and date formatting library behind JavaScript's built-ins
//! (ADR 0072).
//!
//! It holds the pure half: the civil calendar, the IANA zone table, percent
//! and base64 codecs, collation, and number and date formatting. It reads no
//! JavaScript `Value` and no interpreter, which is what lets `swiftforge-js`
//! depend on it and not the other way round.
//!
//! The surface is one list of functions and option types at the root. The
//! modules behind them are private, so a caller cannot reach a helper that is
//! not part of the contract: `swiftforge-js` is the only caller, and it reads
//! the same names through the `runtime/dates.rs`, `runtime/timezone.rs` and
//! `runtime/codecs.rs` shims it already had.

mod codecs;
mod collate;
mod date_format;
mod dates;
mod number;
mod timezone;

pub use self::codecs::{b64_decode, b64_encode, uri_decode, uri_encode};
pub use self::collate::collate;
pub use self::date_format::{format_parts, DateSpec, Lang};
pub use self::dates::{
    date_to_string, local_date_to_ms, ms_to_iso_string, ms_to_local_date, ms_to_local_day,
    ms_to_local_hours, ms_to_local_milliseconds, ms_to_local_minutes, ms_to_local_month,
    ms_to_local_seconds, ms_to_local_year, ms_to_utc_date, ms_to_utc_day, ms_to_utc_hours,
    ms_to_utc_milliseconds, ms_to_utc_minutes, ms_to_utc_month, ms_to_utc_seconds,
    ms_to_utc_string, ms_to_utc_year, parse_date_string, utc_date_to_ms,
};
pub use self::number::{format_number, NumberSpec};
pub use self::timezone::offset_minutes;
