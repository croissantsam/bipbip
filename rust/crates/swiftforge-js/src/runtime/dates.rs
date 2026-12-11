//! The civil calendar lives in `swiftforge-js-intl` (ADR 0071). This shim
//! keeps the `crate::runtime::…` paths the interpreter already uses.

pub(crate) use swiftforge_js_intl::dates::*;
