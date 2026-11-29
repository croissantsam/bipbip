//! SwiftForge core: browser, page, frame and navigation primitives.
//!
//! This crate contains no engine implementations of web standards yet. It owns
//! the lifecycle state machine and the public handles that the FFI layer wraps.

mod browser;
mod error;
mod page;

pub use browser::{Browser, BrowserConfig};
pub use error::{Error, Result};
pub use page::{Page, PageId, PageState};