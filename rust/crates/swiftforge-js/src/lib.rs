//! A self-built JavaScript engine (M2 subset).
//!
//! Progression: lexer -> parser -> AST -> tree-walking evaluator with a value
//! model, environments/closures, objects, arrays, functions, control flow, and
//! a small set of built-ins. DOM bindings live in [`dom`] and depend on the
//! host wiring. This is not a complete ES implementation; gaps are documented
//! in docs/standards/js.md.

#[cfg(feature = "count-alloc")]
pub mod alloc_count;
pub mod ast;
pub mod dbgflag;
pub mod error;
pub mod lexer;
pub mod parser;
pub mod regex;
pub mod runtime;
pub mod url;
pub mod value;

pub use error::{Error, Result};
pub use parser::parse;
pub use runtime::{Context, Interpreter, ListenerSpec, Profile, notify_mutation, take_pending_mutation_callbacks, take_observer_records};
/// The container accounting and the cycle collector behind it (see
/// `docs/decisions/0042-garbage-collection.md`).
pub use runtime::gc::{collect as collect_garbage, stats as gc_stats, GcStats};
/// Allocation calls seen by the counting allocator (`--features count-alloc`).
#[cfg(feature = "count-alloc")]
pub fn allocation_calls() -> u64 {
    alloc_count::calls()
}
pub use value::{Function, Object, PropertyKey, Value};