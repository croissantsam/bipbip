//! `window.caches`: Cache Storage as a page sees it.
//!
//! The store is [`swiftforge_origin::storage::StorageManager`], not a table of
//! this module's own: that is where the origin partition, the quota and the
//! "a refused write changes nothing" rule live, and a second store here could
//! answer a request with another origin's entry. Storage belongs to the browser
//! process (ADR 0010); this module only builds the handles a page calls.
//!
//! Every request is resolved against the document URL before it becomes a
//! [`CacheKey`], so `put('/a')` and `match('/a')` name one entry and a relative
//! URL never depends on when it was written.

use std::rc::Rc;

use swiftforge_js::value::PromiseState;
use swiftforge_js::{Function, Interpreter, Value};
use swiftforge_origin::storage::{
    origin_limit_from_environment, CacheKey, StorageError, StorageManager, StoredResponse,
    MAX_TOTAL_BYTES,
};
use swiftforge_origin::Origin;

/// What this crate needs from the page that owns it: the origin an entry belongs
/// to, and the document URL a relative request is resolved against. The host
/// owns both (`WebState` in `swiftforge-webapi`), so this crate never names it
/// (ADR 0052).
pub trait Host {
    /// The origin of the document making the call; `None` before a load.
    fn origin(&self) -> Option<Origin>;
    /// The URL of the document making the call, empty before a load.
    fn document_url(&self) -> String;
    /// `url` resolved against [`Self::document_url`], so `put('/a')` and
    /// `match('/a')` name one entry whatever the document URL is.
    fn resolve(&self, url: &str) -> String;
}

/// A page's host, shared by every object this crate builds for it.
pub type HostRef = Rc<dyn Host>;

/// Where a cache call runs. The browser owns Cache Storage (ADR 0010), so a
/// page and the worker that answers for it may live in different processes:
/// this is how each side reaches the one store. Errors are the message a page
/// should see, already formed.
pub trait Backend {
    fn open(&self, origin: &Origin, name: &str) -> Result<(), String>;
    fn put(
        &self,
        origin: &Origin,
        name: &str,
        key: CacheKey,
        response: StoredResponse,
    ) -> Result<(), String>;
    fn get(&self, origin: &Origin, name: &str, key: &CacheKey) -> Option<StoredResponse>;
    fn delete(&self, origin: &Origin, name: &str, key: &CacheKey) -> Result<bool, String>;
    fn delete_cache(&self, origin: &Origin, name: &str) -> Result<bool, String>;
    fn cache_names(&self, origin: &Origin) -> Vec<String>;
    fn keys(&self, origin: &Origin, name: &str) -> Result<Vec<CacheKey>, String>;
}

/// A backend this process answers itself, for a page and a worker that share
/// one process: the store is the process's.
struct InProcess;

impl Backend for InProcess {
    fn open(&self, origin: &Origin, name: &str) -> Result<(), String> {
        with_store(|manager| manager.open(origin, name)).map_err(|e| message(&e))
    }
    fn put(
        &self,
        origin: &Origin,
        name: &str,
        key: CacheKey,
        response: StoredResponse,
    ) -> Result<(), String> {
        with_store(|manager| manager.put(origin, name, key, response)).map_err(|e| message(&e))
    }
    fn get(&self, origin: &Origin, name: &str, key: &CacheKey) -> Option<StoredResponse> {
        with_store(|manager| manager.get(origin, name, key).cloned())
    }
    fn delete(&self, origin: &Origin, name: &str, key: &CacheKey) -> Result<bool, String> {
        with_store(|manager| manager.delete(origin, name, key)).map_err(|e| message(&e))
    }
    fn delete_cache(&self, origin: &Origin, name: &str) -> Result<bool, String> {
        with_store(|manager| manager.delete_cache(origin, name)).map_err(|e| message(&e))
    }
    fn cache_names(&self, origin: &Origin) -> Vec<String> {
        with_store(|manager| manager.cache_names(origin))
    }
    fn keys(&self, origin: &Origin, name: &str) -> Result<Vec<CacheKey>, String> {
        with_store(|manager| manager.keys(origin, name)).map_err(|e| message(&e))
    }
}

thread_local! {
    /// The backend this thread's page uses, when it is not this process's store:
    /// a renderer asks the browser over its pipe.
    static THREAD_BACKEND: std::cell::RefCell<Option<Rc<dyn Backend>>> =
        const { std::cell::RefCell::new(None) };
}

static SHARED_BACKEND: std::sync::Mutex<Option<std::sync::Arc<dyn Backend + Send + Sync>>> =
    std::sync::Mutex::new(None);
static STORE: std::sync::Mutex<Option<StorageManager>> = std::sync::Mutex::new(None);

/// Run `f` against the backend this thread must use: a shared one when this
/// process was given one (a worker host), otherwise the thread's, otherwise
/// this process's own store.
fn with_backend<R>(f: impl FnOnce(&dyn Backend) -> R) -> R {
    let shared = SHARED_BACKEND
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    if let Some(shared) = shared {
        return f(shared.as_ref());
    }
    let thread = THREAD_BACKEND.with(|slot| slot.borrow().clone());
    match thread {
        Some(thread) => f(thread.as_ref()),
        None => f(&InProcess),
    }
}

/// Use `backend` for every cache call on this thread. A renderer calls this
/// once for its page, before any script runs.
pub fn use_backend(backend: Rc<dyn Backend>) {
    THREAD_BACKEND.with(|slot| *slot.borrow_mut() = Some(backend));
}

/// Use `backend` for every cache call in this process. A worker host calls
/// this before it starts the realm: every thread in that process asks the
/// browser.
pub fn use_shared_backend(backend: std::sync::Arc<dyn Backend + Send + Sync>) {
    *SHARED_BACKEND.lock().unwrap_or_else(|e| e.into_inner()) = Some(backend);
}

/// Run `f` against the process's store.
///
/// The store is the process's, not the thread's: a page and the service worker
/// that answers for it run on different threads, and `caches` must show both the
/// entries the other wrote (a page caches its shell, the worker answers from it).
/// A manager per thread would hand each one its own copy.
fn with_store<R>(f: impl FnOnce(&mut StorageManager) -> R) -> R {
    let mut guard = STORE.lock().unwrap_or_else(|e| e.into_inner());
    let store = guard.get_or_insert_with(|| {
        // The budget is the host's policy (`SF_STORAGE_QUOTA_BYTES`), not a
        // constant baked into the binding.
        let origin_limit = origin_limit_from_environment();
        StorageManager::with_limits(origin_limit, MAX_TOTAL_BYTES.max(origin_limit))
    });
    f(store)
}

/// The origin a storage call belongs to, or the message a page should see.
fn require_origin(state: &HostRef) -> Result<Origin, String> {
    match state.origin() {
        Some(origin) if !origin.is_opaque() => Ok(origin),
        Some(_) => Err("SecurityError: an opaque origin has no Cache Storage".to_string()),
        None => Err("SecurityError: no document origin".to_string()),
    }
}

/// What a refused storage operation reads as in script.
fn message(error: &StorageError) -> String {
    match error {
        StorageError::OpaqueOrigin => {
            "SecurityError: an opaque origin has no Cache Storage".to_string()
        }
        StorageError::QuotaExceeded { .. } => format!("QuotaExceededError: {error}"),
        StorageError::Io(_) => format!("UnknownError: {error}"),
        // A cache that was never opened, and a path outside the tree, are the
        // page's mistake: both are a `TypeError` in the spec.
        StorageError::NoSuchCache(_) | StorageError::InvalidPath(_) => format!("TypeError: {error}"),
    }
}

/// The key a request argument names: a string, or an object with `url` and
/// `method`. Resolved against the document URL so both spellings meet.
fn request_key(state: &HostRef, arg: Option<&Value>) -> CacheKey {
    let page = state.document_url();
    match arg {
        Some(Value::Object(o)) => {
            let (url, method) = {
                let b = o.borrow();
                (
                    b.get("url").map(|v| v.to_string()).unwrap_or_default(),
                    b.get("method").map(|v| v.to_string()).unwrap_or_else(|| "GET".to_string()),
                )
            };
            CacheKey::new(&method, &state.resolve(&url))
        }
        Some(v) => CacheKey::get(&state.resolve(&v.to_string())),
        None => CacheKey::get(&page),
    }
}

/// The bytes a response value carries.
///
/// `fetch` answers a response whose body is behind `text()`, and that method
/// settles its promise at once (the engine has the bytes already), so the body
/// is read here rather than stored on a private property the page could see.
/// A plain `{ body: '…' }` object is accepted too, which is what a test or a
/// worker writes by hand.
fn body_bytes(it: &mut dyn swiftforge_js::runtime::native::NativeHost, response: &Value) -> Result<Vec<u8>, String> {
    let Value::Object(o) = response else {
        return Err("TypeError: the response is not an object".to_string());
    };
        let (body, text_fn) = {
        let b = o.borrow();
        (b.get("body").cloned(), b.get("text").cloned())
    };
    if let Some(Value::String(s)) = body {
        return Ok(s.to_string().into_bytes());
    }
    if let Some(text_fn) = text_fn {
        let produced = it.invoke(response.clone(), text_fn, Vec::new())
            .map_err(|e| format!("TypeError: the response body could not be read ({e})"))?;
        if let Value::Promise(promise) = produced {
            let settled = promise.borrow();
            if settled.state == PromiseState::Fulfilled {
                return Ok(settled.value.to_string().into_bytes());
            }
        }
    }
    Err("TypeError: the response has no readable body".to_string())
}

/// A response value of the same shape `fetch` answers with: `ok`, `status`,
/// `statusText`, `url`, `headers.get()`, `text()` and `json()`.
fn make_response(url: &str, stored: &StoredResponse) -> Value {
    let response = Value::object();
    let status = stored.status;
    {
        let mut b = response.as_object().borrow_mut();
        b.set("ok", Value::Bool((200..300).contains(&status)));
        b.set("status", Value::Number(status as f64));
        b.set("statusText", Value::string(if status == 200 { "OK" } else { "" }));
        b.set("url", Value::string(url.to_string()));
        b.set("type", Value::string("basic"));
    }
    let headers = Rc::new(stored.headers.clone());
    let headers_obj = Value::object();
    let by_name = headers.clone();
    headers_obj.as_object().borrow_mut().set(
        "get",
        Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
            let name = args.first().map(|v| v.to_string()).unwrap_or_default();
            Ok(match by_name
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(&name))
                .map(|(_, v)| v.clone())
            {
                Some(v) => Value::string(v),
                None => Value::Null,
            })
        })))),
    );
    response
        .as_object()
        .borrow_mut()
        .set("headers", headers_obj);
    let body = Rc::new(String::from_utf8_lossy(&stored.body).to_string());
    for method in ["text", "json"] {
        let body = body.clone();
        response.as_object().borrow_mut().set(
            method,
            Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, _a| {
                let promise = it.new_promise();
                it.resolve_promise(promise.clone(), Value::string((*body).clone()))?;
                Ok(Value::Promise(promise))
            })))),
        );
    }
    response
}

/// A rejected promise, the way a blocked `fetch` answers.
fn reject(it: &mut dyn swiftforge_js::runtime::native::NativeHost, why: String) -> swiftforge_js::Result<Value> {
    let promise = it.new_promise();
    it.reject_promise(promise.clone(), Value::string(why))?;
    Ok(Value::Promise(promise))
}

fn resolve(it: &mut dyn swiftforge_js::runtime::native::NativeHost, value: Value) -> swiftforge_js::Result<Value> {
    let promise = it.new_promise();
    it.resolve_promise(promise.clone(), value)?;
    Ok(Value::Promise(promise))
}

/// A `Cache` handle for `name`, bound to the calling document's origin.
fn make_cache(state: &HostRef, name: &str) -> Value {
    let cache = Value::object();
    let name = name.to_string();

    // put(request, response)
    let st = state.clone();
    let cache_name = name.clone();
    cache.as_object().borrow_mut().set(
        "put",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            let origin = match require_origin(&st) {
                Ok(origin) => origin,
                Err(why) => return reject(it, why),
            };
            let key = request_key(&st, args.first());
            let Some(response) = args.get(1) else {
                return reject(it, "TypeError: put needs a response".to_string());
            };
            let status = match response {
                Value::Object(o) => o
                    .borrow()
                    .get("status")
                    .map(|v| v.to_number() as u16)
                    .unwrap_or(200),
                _ => 200,
            };
            let body = match body_bytes(it, response) {
                Ok(body) => body,
                Err(why) => return reject(it, why),
            };
            let stored = StoredResponse::new(status, "text/plain", body);
            match with_backend(|backend| backend.put(&origin, &cache_name, key, stored)) {
                Ok(()) => resolve(it, Value::Undefined),
                Err(why) => reject(it, why),
            }
        })))),
    );

    // match(request) -> response or undefined
    let st = state.clone();
    let cache_name = name.clone();
    cache.as_object().borrow_mut().set(
        "match",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            let origin = match require_origin(&st) {
                Ok(origin) => origin,
                Err(why) => return reject(it, why),
            };
            let key = request_key(&st, args.first());
            let found = with_backend(|backend| backend.get(&origin, &cache_name, &key));
            match found {
                Some(stored) => {
                    let url = key.url.clone();
                    resolve(it, make_response(&url, &stored))
                }
                None => resolve(it, Value::Undefined),
            }
        })))),
    );

    // delete(request) -> bool
    let st = state.clone();
    let cache_name = name.clone();
    cache.as_object().borrow_mut().set(
        "delete",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            let origin = match require_origin(&st) {
                Ok(origin) => origin,
                Err(why) => return reject(it, why),
            };
            let key = request_key(&st, args.first());
            match with_backend(|backend| backend.delete(&origin, &cache_name, &key)) {
                Ok(removed) => resolve(it, Value::Bool(removed)),
                Err(why) => reject(it, why),
            }
        })))),
    );

    // keys() -> the request URLs the cache holds, in order.
    let st = state.clone();
    let cache_name = name.clone();
    cache.as_object().borrow_mut().set(
        "keys",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, _a| {
            let origin = match require_origin(&st) {
                Ok(origin) => origin,
                Err(why) => return reject(it, why),
            };
            match with_backend(|backend| backend.keys(&origin, &cache_name)) {
                Ok(keys) => {
                    let requests = keys
                        .into_iter()
                        .map(|key| {
                            let request = Value::object();
                            request
                                .as_object()
                                .borrow_mut()
                                .set("url", Value::string(key.url));
                            request
                        })
                        .collect();
                    resolve(it, Value::array(requests))
                }
                Err(why) => reject(it, why),
            }
        })))),
    );

    cache
}

/// `CacheStorage`: `open`, `has`, `delete`, `keys` and `match`.
fn make_cache_storage(state: &HostRef) -> Value {
    let caches = Value::object();

    // open(name) -> Cache
    let st = state.clone();
    caches.as_object().borrow_mut().set(
        "open",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            let name = args.first().map(|v| v.to_string()).unwrap_or_default();
            let origin = match require_origin(&st) {
                Ok(origin) => origin,
                Err(why) => return reject(it, why),
            };
            match with_backend(|backend| backend.open(&origin, &name)) {
                Ok(()) => resolve(it, make_cache(&st, &name)),
                Err(why) => reject(it, why),
            }
        })))),
    );

    // has(name) -> bool
    let st = state.clone();
    caches.as_object().borrow_mut().set(
        "has",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            let name = args.first().map(|v| v.to_string()).unwrap_or_default();
            let origin = match require_origin(&st) {
                Ok(origin) => origin,
                Err(why) => return reject(it, why),
            };
            let found = with_backend(|backend| backend.cache_names(&origin).contains(&name));
            resolve(it, Value::Bool(found))
        })))),
    );

    // delete(name) -> bool
    let st = state.clone();
    caches.as_object().borrow_mut().set(
        "delete",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            let name = args.first().map(|v| v.to_string()).unwrap_or_default();
            let origin = match require_origin(&st) {
                Ok(origin) => origin,
                Err(why) => return reject(it, why),
            };
            match with_backend(|backend| backend.delete_cache(&origin, &name)) {
                Ok(removed) => resolve(it, Value::Bool(removed)),
                Err(why) => reject(it, why),
            }
        })))),
    );

    // keys() -> the cache names the origin opened.
    let st = state.clone();
    caches.as_object().borrow_mut().set(
        "keys",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, _a| {
            let origin = match require_origin(&st) {
                Ok(origin) => origin,
                Err(why) => return reject(it, why),
            };
            let names = with_backend(|backend| backend.cache_names(&origin));
            let names = names
                .into_iter()
                .map(Value::string)
                .collect::<Vec<Value>>();
            resolve(it, Value::array(names))
        })))),
    );

    // match(request) across every cache of the origin, in name order.
    let st = state.clone();
    caches.as_object().borrow_mut().set(
        "match",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            let origin = match require_origin(&st) {
                Ok(origin) => origin,
                Err(why) => return reject(it, why),
            };
            let key = request_key(&st, args.first());
            let found = with_backend(|backend| {
                backend.cache_names(&origin).into_iter().find_map(|name| {
                    backend.get(&origin, &name, &key).map(|stored| (name, stored))
                })
            });
            match found {
                Some((_, stored)) => resolve(it, make_response(&key.url, &stored)),
                None => resolve(it, Value::Undefined),
            }
        })))),
    );

    caches
}

/// Install `window.caches` and answer the object for the bare `caches` global.
///
/// Both names are the one object: a page reads `caches` without `window.`, and
/// identity holds (`caches === window.caches`). The caller defines the global so
/// the module does not need the interpreter's scope type.
pub fn install(window: &Value, state: &HostRef) -> Value {
    let caches = make_cache_storage(state);
    window
        .as_object()
        .borrow_mut()
        .set("caches", caches.clone());
    caches
}
