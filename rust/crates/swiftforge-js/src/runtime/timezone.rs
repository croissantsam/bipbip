//! The zone table lives in `swiftforge-js-intl` (ADR 0072). This shim keeps
//! the `crate::runtime::timezone::…` path `Intl.DateTimeFormat` already uses.

pub(crate) use swiftforge_js_intl::offset_minutes;
