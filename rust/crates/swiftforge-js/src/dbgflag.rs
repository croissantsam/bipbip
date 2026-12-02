//! Cached environment debug/tuning flags.
//!
//! `std::env::var` takes the environment lock and allocates a `String` on every
//! call. Several of these flags used to be read on the interpreter's hottest
//! paths — inside every user function call and every caught throw — where the
//! lookup cost dominated the work being guarded. Each flag is now resolved once
//! per process into a `OnceLock`.

/// True when the environment variable `$name` is set to anything.
#[macro_export]
macro_rules! debug_flag {
    ($name:literal) => {{
        static FLAG: ::std::sync::OnceLock<bool> = ::std::sync::OnceLock::new();
        *FLAG.get_or_init(|| ::std::env::var($name).is_ok())
    }};
}

/// The environment variable `$name` as a `u64`, or `$default`.
#[macro_export]
macro_rules! debug_num {
    ($name:literal, $default:expr) => {{
        static VAL: ::std::sync::OnceLock<u64> = ::std::sync::OnceLock::new();
        *VAL.get_or_init(|| {
            ::std::env::var($name)
                .ok()
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or($default)
        })
    }};
}

/// The value of environment variable `$name`, if set (leaked once).
#[macro_export]
macro_rules! debug_str {
    ($name:literal) => {{
        static VAL: ::std::sync::OnceLock<Option<&'static str>> = ::std::sync::OnceLock::new();
        *VAL.get_or_init(|| {
            ::std::env::var($name)
                .ok()
                .map(|s| &*::std::boxed::Box::leak(s.into_boxed_str()))
        })
    }};
}
