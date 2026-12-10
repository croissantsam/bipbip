//! Global/builtin installation (Math, JSON, Date, Object, Set/Map, URLSearchParams).
//!
//! Split out of runtime.rs. These are `Interpreter` methods; `pub(crate)` so
//! `new()` in the parent module can call `install_builtins`. They access the
//! parent module's private free helpers and `Interpreter` fields directly.

use std::cell::RefCell;
use std::rc::Rc;

use crate::value::{Function, Value};
use crate::ast::Stmt;
use crate::error::Error;

thread_local! {
    /// Prototype objects for the Fetch `Headers`/`Response` globals, so
    /// `instanceof` (which walks the proto chain against
    /// `fn_proto_get_or_create(ctor)`) recognises constructed instances.
    static HEADERS_PROTO: RefCell<Option<Value>> = const { RefCell::new(None) };
    static RESPONSE_PROTO: RefCell<Option<Value>> = const { RefCell::new(None) };
}
use crate::runtime::{
    Env, Interpreter, Scope,
    MUTATION_OBSERVERS, PENDING_MUTATION_OBSERVERS,
    make_symbol, object_symbols, uri_encode, uri_decode, b64_encode, b64_decode,
    structured_clone_value, uuid_random_u64,
    store_set_add, store_set_has, store_set_delete, store_set_size,
    map_set, map_get, map_pos, live_size, percent_decode,
    json_stringify, json_parse, date_to_string, parse_date_string,
    ms_to_iso_string, ms_to_utc_string, utc_date_to_ms, local_date_to_ms,
    ms_to_utc_year, ms_to_utc_month, ms_to_utc_date, ms_to_utc_hours,
    ms_to_utc_minutes, ms_to_utc_seconds, ms_to_utc_milliseconds,
    ms_to_local_year, ms_to_local_month, ms_to_local_date, ms_to_local_hours,
    ms_to_local_minutes, ms_to_local_seconds, ms_to_local_milliseconds,
    ms_to_utc_day, ms_to_local_day,
    set_fn_prop, set_fn_getter, fn_getter, fn_proto_get_or_create, fn_proto_set, object_keys, object_values,
    array_ctor, wrapper_ctor, proto_array_method,
};

mod install;
mod sets;
mod collections;
mod math_json;
mod date;
mod object;
mod intl;
mod proxy;
mod typedarray;
pub(crate) mod shared_memory;
mod headers;

pub(crate) use headers::*;
pub(crate) use typedarray::coerce_typed_element;
