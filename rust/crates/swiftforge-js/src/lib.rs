//! A self-built JavaScript engine (M2 subset).
//!
//! The front end — lexer, AST and parser — is `swiftforge-js-syntax`, and the
//! pattern engine is `swiftforge-js-regex` (ADR 0053). This crate is the
//! interpreter: the value model, environments and closures, objects, arrays,
//! functions, control flow, the bytecode tier and the built-ins. DOM bindings
//! live in `swiftforge-webapi` and depend on the host wiring. This is not a
//! complete ES implementation; gaps are documented in docs/standards/js.md.
//!
//! The modules below are re-exported at the same paths as before the move, so
//! `swiftforge_js::parse`, `swiftforge_js::ast::Program` and
//! `crate::error::Error` keep resolving.

#[cfg(feature = "count-alloc")]
mod alloc_count;
pub mod chunk;
pub mod dbgflag;
pub mod env;
pub mod host;
pub mod runtime;
pub mod url;
pub mod value;

/// The front end, re-exported so a caller reads source through the engine it
/// will run it in.
pub use swiftforge_js_syntax::{ast, error, lexer, parser};
/// The RegExp engine. `String.prototype.replace` and `RegExp.prototype.test`
/// reach it through this name.
pub use swiftforge_js_regex as regex;

pub use error::{Error, Result};
pub use parser::parse;
/// The bytecode tier's compiler (`bytecode::compile`) and chunk type.
pub use runtime::bytecode;
pub use host::NativeHost;
pub use runtime::{Context, Interpreter, ListenerSpec, Profile, clear_mutation_observers, notify_mutation, take_pending_mutation_callbacks, take_observer_records};
/// The container accounting and the cycle collector behind it (see
/// `docs/decisions/0042-garbage-collection.md`).
pub use runtime::gc::{collect as collect_garbage, function as gc_function, stats as gc_stats, GcStats};
pub use value::{Function, Object, PropertyKey, Value};
