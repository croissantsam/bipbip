//! Old path of the host contract (ADR 0076).
//!
//! `NativeHost` now lives in `crate::host`, beside the value model. This
//! re-export keeps `crate::runtime::native::NativeHost` resolving.

pub use crate::host::NativeHost;
