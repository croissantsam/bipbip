//! JavaScript error type.

use std::fmt;

/// A runtime or syntax error.
#[derive(Debug, Clone)]
pub struct Error {
    pub message: String,
}

impl Error {
    pub fn new(msg: impl Into<String>) -> Self {
        let m: String = msg.into();
        Error { message: m }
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