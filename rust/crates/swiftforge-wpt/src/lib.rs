//! The Web Platform Tests reftest harness.
//!
//! A WPT reftest is two documents: the test and a reference it must match (or,
//! for `rel="mismatch"`, must not match). The harness loads both through the
//! engine's normal navigation and paint path, compares the two pictures, and
//! says what happened. It never inspects a stylesheet, and it never adjusts a
//! picture to make it match.
//!
//! One file is one verdict: a process runs one test, so a test that hangs or
//! aborts cannot take a run down with it. `scripts/run-wpt.sh` starts one
//! process per file and writes the dated score.
//!
//! Modules:
//!
//! - [`discover`] — which `rel` links a document declares, and which files of a
//!   checkout are reftests.
//! - [`fetch`] — a `Fetcher` that answers from a WPT checkout on disk, so the
//!   engine resolves relative URLs, `@font-face` sources and support files the
//!   way it does on the web.
//! - [`compare`] — the pixel comparison, with the tolerance a test declares in
//!   its own `<meta name="fuzzy">`.
//! - [`run`] — load, paint, compare, and answer one [`Verdict`].

pub mod compare;
pub mod discover;
pub mod fetch;
pub mod run;

pub use compare::{compare, fuzz_from_meta, matches, Diff, Frame, Fuzz};
pub use discover::{find_tests, links, Kind, Link};
pub use fetch::{DiskFetcher, ORIGIN};
pub use run::{reftest, viewport, Verdict, DEFAULT_HEIGHT, DEFAULT_WIDTH};
