//! Object stores, indexes and cursors as a page calls them.
//!
//! Every call applies at once and answers a request whose event fires in a later
//! task (`request.rs`). That is the honest shape for a synchronous engine: the
//! write is done before the handler runs, so a `get` in the *next* transaction
//! sees it, and a handler that reads `request.result` reads the value it asked
//! for. What a browser adds on top — aborting a transaction whose page threw —
//! is not here, and the module doc says so.
//!
//! Values are JSON text in the store; keys are the encoded form of `keys.rs`.
//! Storing a decoded copy means a page cannot reach another page's object graph
//! through a stored reference: the read is a fresh value.

use std::rc::Rc;

use swiftforge_js::{Function, Interpreter, Value};
use swiftforge_origin::Origin;

use crate::context::WebState;

use super::database::meta_options;
use super::request::{self, Listeners};
use super::{keys, meta_get, meta_put, require_origin, with_store, Transaction};

/// One object store handle, or an index over it.
pub(crate) struct Store {
    pub(crate) state: Rc<WebState>,
    pub(crate) database: String,
    pub(crate) name: String,
    pub(crate) key_path: String,
    pub(crate) auto_increment: bool,
    pub(crate) transaction: Option<Rc<Transaction>>,
    /// Set when this handle is an index: the key path it indexes by.
    pub(crate) index: Option<IndexInfo>,
}

/// What an index handle needs beyond its store.
#[derive(Clone)]
pub(crate) struct IndexInfo {
    pub(crate) name: String,
    pub(crate) key_path: String,
    pub(crate) unique: bool,
}

type Done = Option<Rc<dyn Fn()>>;

/// The object a page calls for this store.
pub(crate) fn handle(store: Store) -> Value {
    let store = Rc::new(store);
    // An index handle answers with its own name and the path it indexes by; a
    // store handle with its own.
    let (plain_name, plain_key_path) = match &store.index {
        Some(index) => (index.name.clone(), index.key_path.clone()),
        None => (store.name.clone(), store.key_path.clone()),
    };
    let object = Value::object();
    {
        let mut b = object.as_object().borrow_mut();
        b.set("name", Value::string(plain_name));
        b.set("keyPath", Value::string(plain_key_path));
        b.set("autoIncrement", Value::Bool(store.auto_increment));
        if let Some(index) = &store.index {
            b.set("unique", Value::Bool(index.unique));
        }
    }
    // put(value, key?) / add(value, key?)
    for (method, add_only) in [("put", false), ("add", true)] {
        let st = store.clone();
        let source = object.clone();
        object.as_object().borrow_mut().set(
            method,
            Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
                Ok(put(it, &st, &source, &args, add_only))
            })))),
        );
    }

    // get(key)
    let st = store.clone();
    let source = object.clone();
    object.as_object().borrow_mut().set(
        "get",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            Ok(get(it, &st, &source, args.first().cloned()))
        })))),
    );

    // getAll(query?, count?)
    let st = store.clone();
    let source = object.clone();
    object.as_object().borrow_mut().set(
        "getAll",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            Ok(get_all(it, &st, &source, args.first().cloned(), args.get(1).cloned()))
        })))),
    );

    // getAllKeys(query?, count?)
    let st = store.clone();
    let source = object.clone();
    object.as_object().borrow_mut().set(
        "getAllKeys",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            Ok(get_all_keys(it, &st, &source, args.first().cloned(), args.get(1).cloned()))
        })))),
    );

    // delete(key)
    let st = store.clone();
    let source = object.clone();
    object.as_object().borrow_mut().set(
        "delete",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            Ok(delete(it, &st, &source, args.first().cloned()))
        })))),
    );

    // clear()
    let st = store.clone();
    let source = object.clone();
    object.as_object().borrow_mut().set(
        "clear",
        Value::Function(Rc::new(Function::Native(Box::new(move |_it, _t, _a| {
            Ok(clear(&st, &source))
        })))),
    );

    // count(query?)
    let st = store.clone();
    let source = object.clone();
    object.as_object().borrow_mut().set(
        "count",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            Ok(count(it, &st, &source, args.first().cloned()))
        })))),
    );

    // openCursor(query?, direction?)
    let st = store.clone();
    let source = object.clone();
    object.as_object().borrow_mut().set(
        "openCursor",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            Ok(open_cursor(it, &st, &source, args.first().cloned()))
        })))),
    );

    // createIndex(name, keyPath, {unique}), index(name), indexNames, deleteIndex
    let st = store.clone();
    object.as_object().borrow_mut().set(
        "createIndex",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            create_index(it, &st, &args)
        })))),
    );
    let st = store.clone();
    object.as_object().borrow_mut().set(
        "index",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            let name = args.first().map(|v| v.to_string()).unwrap_or_default();
            let meta = meta_get(it, &st.state, &st.database, INDEX_TABLE, &index_key(&st.name, &name))
                .ok_or_else(|| {
                    swiftforge_js::Error::new(format!("NotFoundError: no index named {name}"))
                })?;
            let (key_path, unique) = index_options(&meta);
            Ok(handle(Store {
                state: st.state.clone(),
                database: st.database.clone(),
                name: st.name.clone(),
                key_path: st.key_path.clone(),
                auto_increment: st.auto_increment,
                transaction: st.transaction.clone(),
                index: Some(IndexInfo {
                    name,
                    key_path,
                    unique,
                }),
            }))
        })))),
    );
    let st = store.clone();
    let source = object.clone();
    object.as_object().borrow_mut().set(
        "deleteIndex",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            let name = args.first().map(|v| v.to_string()).unwrap_or_default();
            super::meta_delete(&st.state, &st.database, INDEX_TABLE, &index_key(&st.name, &name));
            let _ = &source;
            let _ = it;
            Ok(Value::Undefined)
        })))),
    );
    let st = store.clone();
    object.as_object().borrow_mut().set(
        "indexNames",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, _a| {
            Ok(Value::array(index_names(it, &st)))
        })))),
    );
    object
}

// ---- requests ---------------------------------------------------------

const INDEX_TABLE: &str = "indexes";

/// Where an index's metadata lives: `<store>/<index>`, so two stores can each
/// have an index of the same name.
fn index_key(store: &str, index: &str) -> String {
    format!("{store}/{index}")
}

/// Build a request bound to this store's transaction, plus the hook that marks
/// it finished.
fn begin(store: &Store, source: &Value) -> (Value, Listeners, Done) {
    let (request, listeners) = request::make(source);
    let done = store
        .transaction
        .as_ref()
        .map(|transaction| Transaction::started(transaction));
    if let Some(transaction) = &store.transaction {
        if let (Some(target), Value::Object(o)) = (transaction.target(), &request) {
            o.borrow_mut().set("transaction", target);
        }
    }
    (request, listeners, done)
}

fn succeed(
    state: &Rc<WebState>,
    request: &Value,
    listeners: &Listeners,
    done: Done,
    result: Value,
) {
    if let Value::Object(o) = request {
        o.borrow_mut().set("result", result);
    }
    request::fire_later(state, request, listeners, "success", Vec::new(), done);
}

fn fail(
    state: &Rc<WebState>,
    request: &Value,
    listeners: &Listeners,
    done: Done,
    name: &str,
    message: &str,
) {
    if let Value::Object(o) = request {
        let mut b = o.borrow_mut();
        b.set("error", request::dom_error(name, message));
        b.set("result", Value::Undefined);
    }
    request::fire_later(state, request, listeners, "error", Vec::new(), done);
}

/// Answer a request with a refusal, choosing the error name from the message the
/// store gave (`QuotaExceededError`, `DataError`, …).
fn refuse(
    state: &Rc<WebState>,
    request: &Value,
    listeners: &Listeners,
    done: Done,
    message: String,
) {
    let name = message.split(':').next().unwrap_or("UnknownError").to_string();
    let rest = message
        .split_once(':')
        .map(|(_, rest)| rest.trim().to_string())
        .unwrap_or_else(|| message.clone());
    fail(state, request, listeners, done, &name, &rest);
}

/// The origin this call belongs to, or the refusal a request should carry.
fn origin_or_refuse(
    state: &Rc<WebState>,
    request: &Value,
    listeners: &Listeners,
    done: &Done,
) -> Option<Origin> {
    match require_origin(state) {
        Ok(origin) => Some(origin),
        Err(message) => {
            fail(state, request, listeners, done.clone(), "SecurityError", &message);
            None
        }
    }
}

// ---- records ----------------------------------------------------------

/// The encoded key a `put`/`add` uses.
fn resolve_key(store: &Store, origin: &Origin, value: &Value, explicit: Option<Value>) -> Result<String, String> {
    if let Some(key) = explicit {
        return keys::encode(&key);
    }
    if !store.key_path.is_empty() {
        let named = keys::value_at_key_path(value, &store.key_path).ok_or_else(|| {
            format!(
                "DataError: the key path {} names nothing in this value",
                store.key_path
            )
        })?;
        return keys::encode(&named);
    }
    if store.auto_increment {
        let database = store.database.clone();
        let name = store.name.clone();
        let entries = with_store(|manager| manager.idb_entries(origin, &database, &name));
        let max = entries
            .iter()
            .filter_map(|(key, _)| match keys::decode(key) {
                Value::Number(n) => Some(n),
                _ => None,
            })
            .fold(0.0, f64::max);
        return keys::encode(&Value::Number(max + 1.0));
    }
    Err("DataError: this store needs an explicit key".to_string())
}

/// `put(value, key?)` and `add(value, key?)`.
fn put(
    it: &mut Interpreter,
    store: &Rc<Store>,
    source: &Value,
    args: &[Value],
    add_only: bool,
) -> Value {
    let (request, listeners, done) = begin(store, source);
    let value = args.first().cloned().unwrap_or(Value::Undefined);
    let Some(origin) = origin_or_refuse(&store.state, &request, &listeners, &done) else {
        return request;
    };
    let result = resolve_key(store, &origin, &value, args.get(1).cloned())
        .and_then(|key| super::stringify(it, &value).map(|text| (key, text)))
        .and_then(|(key, text)| {
            let stored = with_store(|manager| {
                manager.idb_put(
                    &origin,
                    &store.database,
                    &store.name,
                    &key,
                    text.into_bytes(),
                    add_only,
                )
            })
            .map_err(|e| format!("{e}"));
            match stored {
                Ok(true) => Ok((key, value.clone())),
                Ok(false) => Err("ConstraintError: that key already exists".to_string()),
                Err(message) => Err(quota_message(&message)),
            }
        });
    match result {
        Ok((key, _)) => succeed(
            &store.state,
            &request,
            &listeners,
            done,
            keys::decode(&key),
        ),
        Err(message) => refuse(&store.state, &request, &listeners, done, message),
    }
    request
}

/// A store error as the message a page reads.
fn quota_message(message: &str) -> String {
    if message.contains("quota") {
        format!("QuotaExceededError: {message}")
    } else {
        format!("UnknownError: {message}")
    }
}

/// The store's records, decoded: primary key and value, in key order.
fn entries(
    it: &mut Interpreter,
    store: &Store,
    origin: &Origin,
) -> Result<Vec<(String, Value)>, String> {
    let raw = with_store(|manager| manager.idb_entries(origin, &store.database, &store.name));
    let mut out = Vec::with_capacity(raw.len());
    for (key, bytes) in raw {
        let value = super::parse(it, &String::from_utf8_lossy(&bytes))?;
        out.push((key, value));
    }
    Ok(out)
}

/// Keep the records whose key encodes to `query`, when a query was given.
fn filter_by_key(
    entries: Vec<(String, Value)>,
    query: Option<Value>,
) -> Result<Vec<(String, Value)>, String> {
    match query {
        Some(query) if !matches!(query, Value::Undefined | Value::Null) => {
            let wanted = keys::encode(&query)?;
            Ok(entries
                .into_iter()
                .filter(|(key, _)| key == &wanted)
                .collect())
        }
        _ => Ok(entries),
    }
}

/// The records an index answers from: those whose indexed key path equals
/// `query`, when a query was given.
fn index_entries(
    it: &mut Interpreter,
    store: &Store,
    index: &IndexInfo,
    query: Option<Value>,
) -> Result<Vec<(String, Value)>, String> {
    let origin = match require_origin(&store.state) {
        Ok(origin) => origin,
        Err(message) => return Err(format!("SecurityError: {message}")),
    };
    let all = entries(it, &store, &origin)?;
    let wanted = match query {
        Some(query) if !matches!(query, Value::Undefined | Value::Null) => {
            Some(keys::encode(&query)?)
        }
        _ => None,
    };
    let mut out = Vec::new();
    for (primary, value) in all {
        let Some(named) = keys::value_at_key_path(&value, &index.key_path) else {
            continue;
        };
        let key = keys::encode(&named)?;
        if wanted.as_ref().map(|w| w == &key).unwrap_or(true) {
            out.push((primary, value));
        }
    }
    Ok(out)
}

/// `get(key)`.
fn get(it: &mut Interpreter, store: &Rc<Store>, source: &Value, key: Option<Value>) -> Value {
    let (request, listeners, done) = begin(store, source);
    if store.index.is_some() {
        let found = index_entries(it, store, store.index.as_ref().expect("an index"), key);
        match found {
            Ok(rows) => succeed(
                &store.state,
                &request,
                &listeners,
                done,
                rows.into_iter().next().map(|(_, v)| v).unwrap_or(Value::Undefined),
            ),
            Err(message) => refuse(&store.state, &request, &listeners, done, message),
        }
        return request;
    }
    let Some(origin) = origin_or_refuse(&store.state, &request, &listeners, &done) else {
        return request;
    };
    let encoded = match key {
        Some(key) => keys::encode(&key),
        None => Err("DataError: get needs a key".to_string()),
    };
    match encoded {
        Ok(key) => {
            let bytes = with_store(|manager| {
                manager
                    .idb_get(&origin, &store.database, &store.name, &key)
                    .map(|b| b.to_vec())
            });
            match bytes {
                Some(bytes) => match super::parse(it, &String::from_utf8_lossy(&bytes)) {
                    Ok(value) => succeed(&store.state, &request, &listeners, done, value),
                    Err(message) => refuse(&store.state, &request, &listeners, done, message),
                },
                None => succeed(&store.state, &request, &listeners, done, Value::Undefined),
            }
        }
        Err(message) => refuse(&store.state, &request, &listeners, done, message),
    }
    request
}

/// `getAll(query?, count?)`.
fn get_all(
    it: &mut Interpreter,
    store: &Rc<Store>,
    source: &Value,
    query: Option<Value>,
    limit: Option<Value>,
) -> Value {
    let (request, listeners, done) = begin(store, source);
    let rows = match &store.index {
        Some(index) => index_entries(it, store, index, query),
        None => {
            let Some(origin) = origin_or_refuse(&store.state, &request, &listeners, &done) else {
                return request;
            };
            filter_by_key(entries(it, store, &origin).unwrap_or_default(), query)
        }
    };
    match rows {
        Ok(rows) => {
            let rows = take(rows, limit);
            let values: Vec<Value> = rows.into_iter().map(|(_, value)| value).collect();
            succeed(&store.state, &request, &listeners, done, Value::array(values));
        }
        Err(message) => refuse(&store.state, &request, &listeners, done, message),
    }
    request
}

/// `getAllKeys(query?, count?)`.
fn get_all_keys(
    it: &mut Interpreter,
    store: &Rc<Store>,
    source: &Value,
    query: Option<Value>,
    limit: Option<Value>,
) -> Value {
    let (request, listeners, done) = begin(store, source);
    let rows = match &store.index {
        Some(index) => index_entries(it, store, index, query),
        None => {
            let Some(origin) = origin_or_refuse(&store.state, &request, &listeners, &done) else {
                return request;
            };
            filter_by_key(entries(it, store, &origin).unwrap_or_default(), query)
        }
    };
    match rows {
        Ok(rows) => {
            let rows = take(rows, limit);
            let keys_values: Vec<Value> = rows.into_iter().map(|(key, _)| keys::decode(&key)).collect();
            succeed(&store.state, &request, &listeners, done, Value::array(keys_values));
        }
        Err(message) => refuse(&store.state, &request, &listeners, done, message),
    }
    request
}

/// Apply a `count` argument: `count` records at most.
fn take(rows: Vec<(String, Value)>, limit: Option<Value>) -> Vec<(String, Value)> {
    match limit {
        Some(Value::Number(n)) if n.is_finite() && n >= 0.0 => rows.into_iter().take(n as usize).collect(),
        _ => rows,
    }
}

/// `delete(key)`.
fn delete(it: &mut Interpreter, store: &Rc<Store>, source: &Value, key: Option<Value>) -> Value {
    let (request, listeners, done) = begin(store, source);
    let _ = it;
    let Some(origin) = origin_or_refuse(&store.state, &request, &listeners, &done) else {
        return request;
    };
    match key.map(|k| keys::encode(&k)).unwrap_or_else(|| Err("DataError: delete needs a key".to_string())) {
        Ok(key) => {
            with_store(|manager| manager.idb_delete(&origin, &store.database, &store.name, &key));
            succeed(&store.state, &request, &listeners, done, Value::Undefined);
        }
        Err(message) => refuse(&store.state, &request, &listeners, done, message),
    }
    request
}

/// `clear()`.
fn clear(store: &Rc<Store>, source: &Value) -> Value {
    let (request, listeners, done) = begin(store, source);
    let Some(origin) = origin_or_refuse(&store.state, &request, &listeners, &done) else {
        return request;
    };
    with_store(|manager| manager.idb_clear(&origin, &store.database, &store.name));
    succeed(&store.state, &request, &listeners, done, Value::Undefined);
    request
}

/// `count(query?)`.
fn count(it: &mut Interpreter, store: &Rc<Store>, source: &Value, query: Option<Value>) -> Value {
    let (request, listeners, done) = begin(store, source);
    let rows = match &store.index {
        Some(index) => index_entries(it, store, index, query),
        None => {
            let Some(origin) = origin_or_refuse(&store.state, &request, &listeners, &done) else {
                return request;
            };
            filter_by_key(entries(it, store, &origin).unwrap_or_default(), query)
        }
    };
    match rows {
        Ok(rows) => succeed(
            &store.state,
            &request,
            &listeners,
            done,
            Value::Number(rows.len() as f64),
        ),
        Err(message) => refuse(&store.state, &request, &listeners, done, message),
    }
    request
}

// ---- cursors ----------------------------------------------------------

/// The cursor at `position` of `rows`, or `null` past the end.
fn cursor(
    state: &Rc<WebState>,
    source: &Value,
    request: &Value,
    listeners: &Listeners,
    rows: &Rc<Vec<(String, Value)>>,
    position: usize,
) -> Value {
    let Some((key, value)) = rows.get(position) else {
        return Value::Null;
    };
    let object = Value::object();
    {
        let mut b = object.as_object().borrow_mut();
        b.set("key", keys::decode(key));
        b.set("primaryKey", keys::decode(key));
        b.set("value", value.clone());
        b.set("request", request.clone());
        b.set("source", source.clone());
        b.set("done", Value::Bool(false));
    }
    for (method, step) in [("continue", 1usize), ("advance", 1usize)] {
        let st = state.clone();
        let req = request.clone();
        let ls = listeners.clone();
        let rows = rows.clone();
        let number = args_step(method, step);
        object.as_object().borrow_mut().set(
            method,
            Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
                let step = match args.first() {
                    Some(Value::Number(n)) if *n >= 1.0 => *n as usize,
                    _ => number,
                };
                // `continue()` from the last record answers `null`, and the
                // request's own success fires once more: that is what a `for
                // (let cursor = await store.openCursor())` loop ends on.
                fire_cursor(&st, &req, &ls, &rows, position + step, None);
                let _ = it;
                Ok(Value::Undefined)
            })))),
        );
    }
    object
}

/// `continue` steps once; `advance(n)` steps by its argument, defaulting to one.
fn args_step(_method: &str, step: usize) -> usize {
    step
}

/// Fire the cursor at `position` on `request`.
fn fire_cursor(
    state: &Rc<WebState>,
    request: &Value,
    listeners: &Listeners,
    rows: &Rc<Vec<(String, Value)>>,
    position: usize,
    done: Done,
) {
    let source = match request {
        Value::Object(o) => o.borrow().get("source").cloned().unwrap_or(Value::Undefined),
        _ => Value::Undefined,
    };
    let result = cursor(state, &source, request, listeners, rows, position);
    let finished = matches!(result, Value::Null);
    if let Value::Object(o) = request {
        o.borrow_mut().set("result", result);
    }
    request::fire_later(
        state,
        request,
        listeners,
        "success",
        vec![("done", Value::Bool(finished))],
        done,
    );
}

/// `openCursor(query?, direction?)`.
fn open_cursor(it: &mut Interpreter, store: &Rc<Store>, source: &Value, query: Option<Value>) -> Value {
    let (request, listeners, done) = begin(store, source);
    let rows = match &store.index {
        Some(index) => index_entries(it, store, index, query),
        None => {
            let Some(origin) = origin_or_refuse(&store.state, &request, &listeners, &done) else {
                return request;
            };
            filter_by_key(entries(it, store, &origin).unwrap_or_default(), query)
        }
    };
    match rows {
        Ok(rows) => {
            let rows = Rc::new(rows);
            fire_cursor(&store.state, &request, &listeners, &rows, 0, done);
        }
        Err(message) => refuse(&store.state, &request, &listeners, done, message),
    }
    request
}

// ---- indexes ----------------------------------------------------------

/// `createIndex(name, keyPath, {unique})`.
fn create_index(
    it: &mut Interpreter,
    store: &Rc<Store>,
    args: &[Value],
) -> swiftforge_js::Result<Value> {
    let name = args.first().map(|v| v.to_string()).unwrap_or_default();
    let key_path = args.get(1).map(|v| v.to_string()).unwrap_or_default();
    if name.is_empty() || key_path.is_empty() {
        return Err(super::type_error("an index needs a name and a key path"));
    }
    if key_path.starts_with('[') {
        return Err(swiftforge_js::Error::new(
            "DataError: a compound key path is not supported",
        ));
    }
    let unique = match args.get(2) {
        Some(Value::Object(o)) => o
            .borrow()
            .get("unique")
            .map(|v| v.is_truthy())
            .unwrap_or(false),
        _ => false,
    };
    let slot = index_key(&store.name, &name);
    if meta_get(it, &store.state, &store.database, INDEX_TABLE, &slot).is_some() {
        return Err(swiftforge_js::Error::new(
            "ConstraintError: an index with that name already exists",
        ));
    }
    let meta = Value::object();
    {
        let mut b = meta.as_object().borrow_mut();
        b.set("name", Value::string(name.clone()));
        b.set("store", Value::string(store.name.clone()));
        b.set("keyPath", Value::string(key_path.clone()));
        b.set("unique", Value::Bool(unique));
    }
    meta_put(it, &store.state, &store.database, INDEX_TABLE, &slot, &meta)
        .map_err(swiftforge_js::Error::new)?;
    Ok(handle(Store {
        state: store.state.clone(),
        database: store.database.clone(),
        name: store.name.clone(),
        key_path: store.key_path.clone(),
        auto_increment: store.auto_increment,
        transaction: store.transaction.clone(),
        index: Some(IndexInfo {
            name,
            key_path,
            unique,
        }),
    }))
}

/// The `{keyPath, unique}` a stored index record holds.
fn index_options(meta: &Value) -> (String, bool) {
    let (key_path, _) = meta_options(meta);
    let unique = match meta {
        Value::Object(o) => o
            .borrow()
            .get("unique")
            .map(|v| v.is_truthy())
            .unwrap_or(false),
        _ => false,
    };
    (key_path, unique)
}

/// The indexes one store has, in name order.
fn index_names(it: &mut Interpreter, store: &Rc<Store>) -> Vec<Value> {
    super::meta_values(it, &store.state, &store.database, INDEX_TABLE)
        .into_iter()
        .filter_map(|meta| match &meta {
            Value::Object(o) => {
                let b = o.borrow();
                let owner = b.get("store").map(|v| v.to_string()).unwrap_or_default();
                if owner == store.name {
                    b.get("name").cloned()
                } else {
                    None
                }
            }
            _ => None,
        })
        .collect()
}
