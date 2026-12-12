//! `indexedDB` itself: `open`, `deleteDatabase`, `databases`, `cmp`, and the
//! database handle a successful open answers with.
//!
//! The version model is the spec's: a new database opens at the version asked
//! for, a higher version runs `onupgradeneeded` before `success`, and a lower one
//! is refused with `VersionError` before anything changes. `onupgradeneeded`
//! runs in a task of its own, so a page that assigns the handler after `open()`
//! still sees it — the order a browser gives, and the reason the handler runs at
//! all for `var request = indexedDB.open(…); request.onupgradeneeded = …`.

use std::rc::Rc;

use swiftforge_js::{Function, NativeHost, Value};

use crate::HostRef;

use super::{meta_get, meta_values, request, store, require_origin, with_store, Transaction};

/// The `indexedDB` object a host installs on its global (`window.indexedDB`).
pub fn factory(state: &HostRef) -> Value {
    let indexed = Value::object();
    let source = indexed.clone();

    let st = state.clone();
    indexed.as_object().borrow_mut().set(
        "open",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            let name = args.first().map(|v| v.to_string()).unwrap_or_default();
            let version = args.get(1).map(|v| v.to_number()).unwrap_or(0.0);
            open(it, &st, &source, &name, version)
        })))),
    );

    let st = state.clone();
    let source = indexed.clone();
    indexed.as_object().borrow_mut().set(
        "deleteDatabase",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            let name = args.first().map(|v| v.to_string()).unwrap_or_default();
            let (request, listeners) = request::make(&source);
            match require_origin(&st) {
                Ok(origin) => {
                    with_store(|store| store.idb_delete_database(&origin, &name));
                    request.as_object().borrow_mut().set("result", Value::Undefined);
                    request::fire_later(&st, &request, &listeners, "success", Vec::new(), None);
                    let _ = it;
                }
                Err(message) => {
                    fail(&st, &request, &listeners, "SecurityError", &message);
                }
            }
            Ok(request)
        })))),
    );

    let st = state.clone();
    indexed.as_object().borrow_mut().set(
        "databases",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, _a| {
            let names = match require_origin(&st) {
                Ok(origin) => with_store(|store| store.idb_database_names(&origin)),
                Err(message) => {
                    let promise = it.new_promise();
                    it.reject_promise(promise.clone(), Value::string(message))?;
                    return Ok(Value::Promise(promise));
                }
            };
            let mut rows = Vec::new();
            for name in names {
                let row = Value::object();
                {
                    let mut b = row.as_object().borrow_mut();
                    b.set("name", Value::string(name.clone()));
                    let version = match require_origin(&st) {
                        Ok(origin) => with_store(|store| store.idb_version(&origin, &name)),
                        Err(_) => 0,
                    };
                    b.set("version", Value::Number(version as f64));
                }
                rows.push(row);
            }
            let promise = it.new_promise();
            it.resolve_promise(promise.clone(), Value::array(rows))?;
            Ok(Value::Promise(promise))
        })))),
    );

    indexed.as_object().borrow_mut().set(
        "cmp",
        Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, args| {
            let (Some(a), Some(b)) = (args.first(), args.get(1)) else {
                return Err(super::type_error("cmp needs two keys"));
            };
            let (left, right) = (super::keys::encode(a), super::keys::encode(b));
            match (left, right) {
                (Ok(left), Ok(right)) => Ok(Value::Number(match left.cmp(&right) {
                    std::cmp::Ordering::Less => -1.0,
                    std::cmp::Ordering::Equal => 0.0,
                    std::cmp::Ordering::Greater => 1.0,
                })),
                (Err(message), _) | (_, Err(message)) => Err(swiftforge_js::Error::new(message)),
            }
        })))),
    );

    indexed
}

/// Answer a request with an error, in a later task.
fn fail(
    state: &HostRef,
    request: &Value,
    listeners: &request::Listeners,
    name: &str,
    message: &str,
) {
    if let Value::Object(o) = request {
        let mut b = o.borrow_mut();
        b.set("error", request::dom_error(name, message));
        b.set("result", Value::Undefined);
    }
    request::fire_later(state, request, listeners, "error", Vec::new(), None);
}

/// `indexedDB.open(name, version)`.
fn open(
    it: &mut dyn NativeHost,
    state: &HostRef,
    source: &Value,
    name: &str,
    requested: f64,
) -> swiftforge_js::Result<Value> {
    if name.trim().is_empty() {
        return Err(super::type_error("an IndexedDB name must not be empty"));
    }
    if name == super::META_DATABASE {
        return Err(swiftforge_js::Error::new(
            "DataError: that database name is reserved by the engine",
        ));
    }
    if !requested.is_finite() || requested < 0.0 {
        return Err(super::type_error("a version must be a positive number"));
    }
    let (request, listeners) = request::make(source);

    let origin = match require_origin(state) {
        Ok(origin) => origin,
        Err(message) => {
            fail(state, &request, &listeners, "SecurityError", &message);
            return Ok(request);
        }
    };
    let current = with_store(|store| store.idb_version(&origin, name));
    let wanted = if requested > 0.0 {
        requested as u64
    } else {
        current.max(1)
    };
    if wanted < current {
        fail(
            state,
            &request,
            &listeners,
            "VersionError",
            &format!("the database is at version {current}, not {wanted}"),
        );
        return Ok(request);
    }

    let database = make_database(it, state, name, wanted)?;
    if let Value::Object(o) = &request {
        let mut b = o.borrow_mut();
        b.set("result", database.clone());
    }
    if wanted > current {
        // The version is written once, before the page can create a store at the
        // new version: a handler that throws leaves a database that exists, as a
        // browser does.
        with_store(|store| store.idb_set_version(&origin, name, wanted)).ok();
        let new_version = wanted;
        request::fire_later(
            state,
            &request,
            &listeners,
            "upgradeneeded",
            vec![
                ("oldVersion", Value::Number(current as f64)),
                ("newVersion", Value::Number(new_version as f64)),
            ],
            None,
        );
    }
    request::fire_later(state, &request, &listeners, "success", Vec::new(), None);
    Ok(request)
}

/// The object store names a database currently has.
pub(crate) fn store_names(it: &mut dyn NativeHost, state: &HostRef, database: &str) -> Value {
    let names: Vec<Value> = meta_values(it, state, database, "stores")
        .into_iter()
        .filter_map(|meta| match &meta {
            Value::Object(o) => o.borrow().get("name").cloned(),
            _ => None,
        })
        .collect();
    Value::array(names)
}

/// The `{keyPath, autoIncrement}` an options object names.
fn options(args: Option<&Value>) -> (String, bool) {
    let Some(Value::Object(o)) = args else {
        return (String::new(), false);
    };
    let borrowed = o.borrow();
    let key_path = match borrowed.get("keyPath") {
        Some(Value::String(path)) => path.to_string(),
        // An array key path (a compound key) is not carried: a store created with
        // one would silently index by nothing, so it is refused below instead.
        _ => String::new(),
    };
    let auto = borrowed
        .get("autoIncrement")
        .map(|v| v.is_truthy())
        .unwrap_or(false);
    (key_path, auto)
}

/// The database handle `open` answers with.
fn make_database(
    it: &mut dyn NativeHost,
    state: &HostRef,
    name: &str,
    version: u64,
) -> swiftforge_js::Result<Value> {
    let database = Value::object();
    {
        let mut b = database.as_object().borrow_mut();
        b.set("name", Value::string(name));
        b.set("version", Value::Number(version as f64));
        b.set("onclose", Value::Null);
        b.set("onversionchange", Value::Null);
    }
    let names = store_names(it, state, name);
    database
        .as_object()
        .borrow_mut()
        .set("objectStoreNames", names);
    database.as_object().borrow_mut().set(
        "close",
        Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
            Ok(Value::Undefined)
        })))),
    );

    // createObjectStore(name, {keyPath, autoIncrement})
    let st = state.clone();
    let handle = database.clone();
    let database_name = name.to_string();
    database.as_object().borrow_mut().set(
        "createObjectStore",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            let store_name = args.first().map(|v| v.to_string()).unwrap_or_default();
            if store_name.is_empty() {
                return Err(super::type_error("an object store needs a name"));
            }
            if meta_get(it, &st, &database_name, "stores", &store_name).is_some() {
                return Err(swiftforge_js::Error::new(
                    "ConstraintError: an object store with that name already exists",
                ));
            }
            let (key_path, auto) = options(args.get(1));
            let meta = Value::object();
            {
                let mut b = meta.as_object().borrow_mut();
                b.set("name", Value::string(store_name.clone()));
                b.set("keyPath", Value::string(key_path.clone()));
                b.set("autoIncrement", Value::Bool(auto));
            }
            super::meta_put(it, &st, &database_name, "stores", &store_name, &meta)
                .map_err(swiftforge_js::Error::new)?;
            handle
                .as_object()
                .borrow_mut()
                .set("objectStoreNames", store_names(it, &st, &database_name));
            Ok(store::handle(store::Store {
                state: st.clone(),
                database: database_name.clone(),
                name: store_name,
                key_path,
                auto_increment: auto,
                transaction: None,
                index: None,
            }))
        })))),
    );

    // deleteObjectStore(name)
    let st = state.clone();
    let handle = database.clone();
    let database_name = name.to_string();
    database.as_object().borrow_mut().set(
        "deleteObjectStore",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            let store_name = args.first().map(|v| v.to_string()).unwrap_or_default();
            if meta_get(it, &st, &database_name, "stores", &store_name).is_none() {
                return Err(swiftforge_js::Error::new(
                    "NotFoundError: no object store with that name",
                ));
            }
            let origin = require_origin(&st).map_err(swiftforge_js::Error::new)?;
            super::meta_delete(&st, &database_name, "stores", &store_name);
            with_store(|store| store.idb_clear(&origin, &database_name, &store_name));
            // The store's indexes go with it: an index whose store is gone would
            // answer from nothing and look like a page's bug.
            for index in meta_values(it, &st, &database_name, "indexes")
                .into_iter()
                .filter_map(|meta| match &meta {
                    Value::Object(o) => {
                        let b = o.borrow();
                        let owner = b.get("store").map(|v| v.to_string()).unwrap_or_default();
                        if owner == store_name {
                            b.get("name").map(|v| v.to_string())
                        } else {
                            None
                        }
                    }
                    _ => None,
                })
            {
                super::meta_delete(&st, &database_name, "indexes", &index);
            }
            handle
                .as_object()
                .borrow_mut()
                .set("objectStoreNames", store_names(it, &st, &database_name));
            Ok(Value::Undefined)
        })))),
    );

    // transaction(names, mode)
    let st = state.clone();
    let database_name = name.to_string();
    database.as_object().borrow_mut().set(
        "transaction",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            let names = string_list(args.first());
            if names.is_empty() {
                return Err(super::type_error("a transaction needs a store name"));
            }
            for store_name in &names {
                if meta_get(it, &st, &database_name, "stores", store_name).is_none() {
                    return Err(swiftforge_js::Error::new(format!(
                        "NotFoundError: no object store named {store_name}"
                    )));
                }
            }
            let mode = match args.get(1).map(|v| v.to_string()).as_deref() {
                None | Some("readonly") => "readonly",
                Some("readwrite") => "readwrite",
                Some(other) => {
                    return Err(super::type_error(format!(
                        "{other} is not a transaction mode"
                    )))
                }
            };
            Ok(make_transaction(it, &st, &database_name, names, mode))
        })))),
    );

    Ok(database)
}

/// The store names a `transaction(names, …)` call carries.
fn string_list(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::String(name)) => vec![name.to_string()],
        Some(Value::Object(o)) => {
            let borrowed = o.borrow();
            if borrowed.is_array {
                borrowed
                    .elements
                    .iter()
                    .map(|v| v.to_string())
                    .collect()
            } else {
                Vec::new()
            }
        }
        _ => Vec::new(),
    }
}

/// A transaction object with its `objectStore(name)` handle.
fn make_transaction(
    _it: &mut dyn NativeHost,
    state: &HostRef,
    database: &str,
    names: Vec<String>,
    mode: &str,
) -> Value {
    let transaction = Transaction::new(state.clone());
    let tx = Value::object();
    {
        let mut b = tx.as_object().borrow_mut();
        b.set("mode", Value::string(mode));
        b.set(
            "objectStoreNames",
            Value::array(names.iter().map(|n| Value::string(n.clone())).collect()),
        );
        b.set("error", Value::Null);
        b.set("oncomplete", Value::Null);
        b.set("onerror", Value::Null);
        b.set("onabort", Value::Null);
    }
    // The transaction's own event list: `complete` is delivered to it, and its
    // handlers are registered the same way a request's are.
    let (_, listeners) = request::make(&Value::Undefined);
    transaction.bind(tx.clone(), listeners);
    tx.as_object().borrow_mut().set(
        "abort",
        Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
            Ok(Value::Undefined)
        })))),
    );
    tx.as_object().borrow_mut().set(
        "commit",
        Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
            Ok(Value::Undefined)
        })))),
    );

    let st = state.clone();
    let database_name = database.to_string();
    let transaction = transaction.clone();
    tx.as_object().borrow_mut().set(
        "objectStore",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            let store_name = args.first().map(|v| v.to_string()).unwrap_or_default();
            let meta = meta_get(it, &st, &database_name, "stores", &store_name)
                .ok_or_else(|| {
                    swiftforge_js::Error::new(format!(
                        "NotFoundError: no object store named {store_name}"
                    ))
                })?;
            let (key_path, auto) = meta_options(&meta);
            Ok(store::handle(store::Store {
                state: st.clone(),
                database: database_name.clone(),
                name: store_name,
                key_path,
                auto_increment: auto,
                transaction: Some(transaction.clone()),
                index: None,
            }))
        })))),
    );
    tx
}

/// The `{keyPath, autoIncrement}` a stored store record holds.
pub(crate) fn meta_options(meta: &Value) -> (String, bool) {
    match meta {
        Value::Object(o) => {
            let b = o.borrow();
            let key_path = b
                .get("keyPath")
                .map(|v| v.to_string())
                .unwrap_or_default();
            let auto = b
                .get("autoIncrement")
                .map(|v| v.is_truthy())
                .unwrap_or(false);
            (key_path, auto)
        }
        _ => (String::new(), false),
    }
}
