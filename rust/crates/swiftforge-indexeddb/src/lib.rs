//! `indexedDB`: databases of records, per origin, behind the shared quota.
//!
//! IndexedDB is the storage real applications use (the `idb` wrapper, Dexie, and
//! every offline-first app), and the engine had none. This crate builds the
//! objects a page calls; the host that owns the document reaches it through the
//! [`Host`] trait at the bottom of this file, not through its own state type
//! (ADR 0048). The records themselves live in
//! [`swiftforge_origin::storage::StorageManager`], which owns the origin
//! partition, the quota and the "a refused write changes nothing" rule — the
//! same place Cache Storage and OPFS go through, so one origin can never read
//! another's data.
//!
//! Traps, each one a decision:
//!
//! - A value is stored as JSON text, not as a reference: the page that reads it
//!   back gets a copy, in this document or a later one. A value JSON cannot
//!   carry faithfully (a `Date`, a `Map`, a typed array, a cyclic graph) is
//!   refused with a `DataError` rather than stored as something else.
//! - A key is encoded so that string order is key order (`keys.rs`): a cursor
//!   and `getAll` walk a store the way a browser does, numbers before strings.
//! - Every operation finishes in a later task (`request.rs`), so a handler
//!   assigned after the call still runs.
//! - Object stores and indexes are themselves records, in a database named
//!   `@meta` that a page cannot open: a store name survives into a later
//!   document without a second kind of storage.
//! - The transaction model is the practical one: an operation applies when it is
//!   called, and `complete` fires after the last request's event has run. There
//!   is no rollback of a transaction whose page threw (a browser aborts it), and
//!   that limit is stated rather than implied.

mod database;
mod keys;
mod request;
mod store;

/// The `indexedDB` object a host installs on its global.
pub use database::factory;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use swiftforge_js::{NativeHost, Value};
use swiftforge_origin::storage::{
    origin_limit_from_environment, StorageManager, MAX_TOTAL_BYTES,
};
use swiftforge_origin::Origin;

/// What this crate needs from the page that owns it: the origin a call belongs
/// to, and a way to run a task later. The host owns both (`WebState` in
/// `swiftforge-webapi`), so this crate never names `WebState` (ADR 0048).
pub trait Host {
    /// The origin of the document making the call; `None` before a load.
    fn origin(&self) -> Option<Origin>;
    /// Run `callback` as a later task, the task source `setTimeout(…, 0)` uses,
    /// so an IndexedDB event and a timer keep the order the page sees.
    fn schedule_task(&self, callback: Value);
}

/// A page's host, shared by every object this crate builds for it.
pub type HostRef = Rc<dyn Host>;

/// Where object-store and index metadata lives. A page never sees this name: the
/// factory refuses to open it, so `@meta` cannot be a page's database.
pub(crate) const META_DATABASE: &str = "@meta";

thread_local! {
    /// One store for the thread, partitioned by origin inside: a database a
    /// document created is there for the next document of the same origin, and
    /// no other origin's partition is reachable from it.
    static STORE: RefCell<Option<StorageManager>> = RefCell::new(None);
}

pub(crate) fn with_store<R>(f: impl FnOnce(&mut StorageManager) -> R) -> R {
    STORE.with(|slot| {
        let missing = slot.borrow().is_none();
        if missing {
            // The budget is the host's policy (`SF_STORAGE_QUOTA_BYTES`), not a
            // constant baked into the binding.
            let origin_limit = origin_limit_from_environment();
            *slot.borrow_mut() = Some(StorageManager::with_limits(
                origin_limit,
                MAX_TOTAL_BYTES.max(origin_limit),
            ));
        }
        let mut guard = slot.borrow_mut();
        f(guard.as_mut().expect("the store was just created"))
    })
}

/// A `TypeError` as a thrown JS error, the way the engine's own builtins make
/// one.
pub(crate) fn type_error(message: impl Into<String>) -> swiftforge_js::Error {
    swiftforge_js::Error::new(format!("TypeError: {}", message.into()))
}

/// The origin an IndexedDB call belongs to, or the message a page should see.
pub(crate) fn require_origin(state: &HostRef) -> Result<Origin, String> {
    match state.origin() {
        Some(origin) if !origin.is_opaque() => Ok(origin),
        Some(_) => Err("an opaque origin has no database".to_string()),
        None => Err("no document origin".to_string()),
    }
}

/// `JSON.stringify`/`JSON.parse` from the engine's own builtins: one
/// implementation of what a value is, not a second one here.
fn json_function(it: &dyn NativeHost, method: &str) -> Option<(Value, Value)> {
    let json = it.global().borrow().get("JSON")?;
    let function = match &json {
        Value::Object(o) => o.borrow().get(method).cloned(),
        _ => None,
    }?;
    Some((json, function))
}

/// The text a stored value is kept as.
pub(crate) fn stringify(it: &mut dyn NativeHost, value: &Value) -> Result<String, String> {
    let (json, function) =
        json_function(it, "stringify").ok_or_else(|| "DataError: no JSON".to_string())?;
    let out = it
        .invoke(json, function, vec![value.clone()])
        .map_err(|e| format!("DataError: {e}"))?;
    match out {
        Value::String(text) => Ok(text.to_string()),
        // `undefined`, a function and a symbol have no JSON form. Storing `null`
        // instead would hand the page a different value than it stored.
        _ => Err("DataError: this value cannot be stored".to_string()),
    }
}

/// The value a stored text stands for.
pub(crate) fn parse(it: &mut dyn NativeHost, text: &str) -> Result<Value, String> {
    let (json, function) =
        json_function(it, "parse").ok_or_else(|| "DataError: no JSON".to_string())?;
    it.invoke(json, function, vec![Value::string(text)])
        .map_err(|e| format!("DataError: {e}"))
}

/// Store one metadata value under `<database>/<key>`.
pub(crate) fn meta_put(
    it: &mut dyn NativeHost,
    state: &HostRef,
    database: &str,
    table: &str,
    key: &str,
    value: &Value,
) -> Result<(), String> {
    let origin = require_origin(state)?;
    let text = stringify(it, value)?;
    let slot = format!("{database}/{key}");
    with_store(|store| {
        store.idb_put(&origin, META_DATABASE, table, &slot, text.into_bytes(), false)
    })
    .map(|_| ())
    .map_err(|e| format!("UnknownError: {e}"))
}

/// Read one metadata value.
pub(crate) fn meta_get(
    it: &mut dyn NativeHost,
    state: &HostRef,
    database: &str,
    table: &str,
    key: &str,
) -> Option<Value> {
    let origin = require_origin(state).ok()?;
    let slot = format!("{database}/{key}");
    let bytes = with_store(|store| store.idb_get(&origin, META_DATABASE, table, &slot).map(|b| b.to_vec()))?;
    parse(it, &String::from_utf8_lossy(&bytes)).ok()
}

/// Forget one metadata value. A missing one is not an error: removing a store
/// that was already gone leaves the same state.
pub(crate) fn meta_delete(state: &HostRef, database: &str, table: &str, key: &str) {
    let Ok(origin) = require_origin(state) else {
        return;
    };
    let slot = format!("{database}/{key}");
    with_store(|store| store.idb_delete(&origin, META_DATABASE, table, &slot));
}

/// Every metadata value of one database, in key order.
pub(crate) fn meta_values(
    it: &mut dyn NativeHost,
    state: &HostRef,
    database: &str,
    table: &str,
) -> Vec<Value> {
    let Ok(origin) = require_origin(state) else {
        return Vec::new();
    };
    let prefix = format!("{database}/");
    with_store(|store| store.idb_entries(&origin, META_DATABASE, table))
        .into_iter()
        .filter(|(key, _)| key.starts_with(&prefix))
        .filter_map(|(_, bytes)| parse(it, &String::from_utf8_lossy(&bytes)).ok())
        .collect()
}

/// A transaction: what it is called, how many requests are still in flight, and
/// where `complete` goes when the last one has run.
pub(crate) struct Transaction {
    state: HostRef,
    target: RefCell<Option<Value>>,
    listeners: RefCell<Option<request::Listeners>>,
    pending: Cell<u32>,
}

impl Transaction {
    pub(crate) fn new(state: HostRef) -> Rc<Transaction> {
        Rc::new(Transaction {
            state,
            target: RefCell::new(None),
            listeners: RefCell::new(None),
            pending: Cell::new(0),
        })
    }

    pub(crate) fn bind(&self, target: Value, listeners: request::Listeners) {
        *self.target.borrow_mut() = Some(target);
        *self.listeners.borrow_mut() = Some(listeners);
    }

    pub(crate) fn target(&self) -> Option<Value> {
        self.target.borrow().clone()
    }

    /// A request has begun: answer the hook that marks it finished.
    ///
    /// `complete` fires once, after the last request's event handlers have
    /// returned — so a page that queues three puts sees its callback after all
    /// three, which is what code awaiting a transaction expects.
    pub(crate) fn started(this: &Rc<Transaction>) -> Rc<dyn Fn()> {
        this.pending.set(this.pending.get() + 1);
        let this = this.clone();
        Rc::new(move || {
            let left = this.pending.get().saturating_sub(1);
            this.pending.set(left);
            if left != 0 {
                return;
            }
            let target = this.target.borrow().clone();
            let listeners = this.listeners.borrow().clone();
            if let (Some(target), Some(listeners)) = (target, listeners) {
                request::fire_later(&this.state, &target, &listeners, "complete", Vec::new(), None);
            }
        })
    }
}
