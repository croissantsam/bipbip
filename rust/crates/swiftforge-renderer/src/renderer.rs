//! What one renderer process does with the messages the browser sends it.
//!
//! The shared types stay at the crate root, because the binary and the tests
//! name `Renderer` there; these modules only add behaviour to them, one file per
//! step of a message's life (ADR 0010).

pub(crate) mod frame;
mod resource_ops;
mod serve;
mod session;

pub use serve::{serve, serve_stdio, serve_stdio_with, serve_with, ServeOptions};
