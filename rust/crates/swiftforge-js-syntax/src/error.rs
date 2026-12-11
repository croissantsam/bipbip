//! JavaScript error type.

use std::fmt;

/// A runtime or syntax error.
#[derive(Debug, Clone)]
pub struct Error {
    pub message: String,
    /// Set by a host that does not implement a member name, so the caller can
    /// fall back to the JS member of the same name instead of treating it as a
    /// real failure. An explicit flag, not a message match.
    pub missing_member: bool,
}

impl Error {
    pub fn new(msg: impl Into<String>) -> Self {
        let m: String = msg.into();
        Error { message: m, missing_member: false }
    }

    /// The host has no implementation for this member name.
    pub fn missing_member(msg: impl Into<String>) -> Self {
        let m: String = msg.into();
        Error { message: m, missing_member: true }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for Error {}

/// A JavaScript value thrown or returned as an error.
pub type Result<T> = std::result::Result<T, Error>;

/// Shorthand for a syntax error.
pub fn syntax(msg: impl Into<String>) -> Error {
    let m: String = msg.into();
    Error::new(format!("SyntaxError: {m}"))
}