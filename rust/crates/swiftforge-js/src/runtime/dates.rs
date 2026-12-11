//! The civil calendar lives in `swiftforge-js-intl` (ADR 0072). This shim keeps
//! the `crate::runtime::…` paths the interpreter already uses.

pub(crate) use swiftforge_js_intl::{
    date_to_string, local_date_to_ms, ms_to_iso_string, ms_to_local_date, ms_to_local_day,
    ms_to_local_hours, ms_to_local_milliseconds, ms_to_local_minutes, ms_to_local_month,
    ms_to_local_seconds, ms_to_local_year, ms_to_utc_date, ms_to_utc_day, ms_to_utc_hours,
    ms_to_utc_milliseconds, ms_to_utc_minutes, ms_to_utc_month, ms_to_utc_seconds,
    ms_to_utc_string, ms_to_utc_year, parse_date_string, utc_date_to_ms,
};
