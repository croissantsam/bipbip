//! The zone table lives in `swiftforge-js-intl` (ADR 0071). This shim keeps
//! the `crate::runtime::timezone::…` path `Intl.DateTimeFormat` already uses.

pub(crate) use swiftforge_js_intl::timezone::*;
