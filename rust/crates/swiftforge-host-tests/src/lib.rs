//! The page host's binding tests.
//!
//! Every file in `tests/` installs one family through `WebContext` and reads
//! back what a page sees: the DOM, events, timers, `fetch`, storage, canvas,
//! the worker, the service worker, the media element. They are the host's
//! acceptance suite, not a family's unit tests, so they live beside the host
//! instead of inside it: a crate's own `.rs` lines in `src/` and `tests/` count
//! against the crate cap, and these tests grow with every family the host
//! installs (ADR 0075).
//!
//! This crate has no code of its own. A test name is the contract, so moving a
//! file here never changes a name: run one with
//! `cargo test -p swiftforge-host-tests --test events`.
