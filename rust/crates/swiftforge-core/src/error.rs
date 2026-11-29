//! Error type shared across the engine and surfaced over the C ABI.

use std::fmt;

/// Engine-level error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// A handle was null, already destroyed, or otherwise invalid.
    InvalidHandle(&'static str),
    /// The requested operation is not implemented yet.
    Unimplemented(&'static str),
    /// A string was not valid UTF-8 when crossing the FFI boundary.
    InvalidUtf8,
    /// An internal invariant was violated.
    Internal(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::InvalidHandle(what) => write!(f, "invalid handle: {what}"),
            Error::Unimplemented(what) => write!(f, "unimplemented: {what}"),
            Error::InvalidUtf8 => write!(f, "invalid utf-8"),
            Error::Internal(what) => write!(f, "internal error: {what}"),
        }
    }
}

impl std::error::Error for Error {}

/// Convenience result alias.
pub type Result<T> = std::result::Result<T, Error>;