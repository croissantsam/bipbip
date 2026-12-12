//! `navigator.storage`: the origin private file system (OPFS).
//!
//! Files are [`swiftforge_origin::storage::StorageManager`]'s, partitioned by
//! origin and bound by the same quota: a refused write leaves the previous
//! bytes in place. This module builds the handles; it keeps no path table of its
//! own, so a name that climbs out of the tree (`../x`) is refused by the one
//! place that owns the rule.
//!
//! The store is per thread, so a later document of the same origin in this
//! process reads back what an earlier one wrote. A host that wants the files to
//! survive a restart gives `StorageManager` a disk root
//! ([`StorageManager::open_in`]); the bindings do not choose a directory for it.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_js::{Function, NativeHost, Value};
use swiftforge_origin::storage::{
    origin_limit_from_environment, StorageError, StorageManager, MAX_TOTAL_BYTES,
};
use swiftforge_origin::Origin;

/// What this crate needs from the page that owns it: the origin a file belongs
/// to. The host owns that (`WebState` in `swiftforge-webapi`), so this crate
/// never names it (ADR 0052).
pub trait Host {
    /// The origin of the document making the call; `None` before a load.
    fn origin(&self) -> Option<Origin>;
}

/// A page's host, shared by every handle this crate builds for it.
pub type HostRef = Rc<dyn Host>;

thread_local! {
    /// The OPFS store of this thread. It is a separate manager from Cache
    /// Storage, so the two surfaces keep separate budgets.
    static FILES: RefCell<Option<StorageManager>> = RefCell::new(None);
}

fn with_store<R>(f: impl FnOnce(&mut StorageManager) -> R) -> R {
    FILES.with(|slot| {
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

fn require_origin(state: &HostRef) -> Result<Origin, String> {
    match state.origin() {
        Some(origin) if !origin.is_opaque() => Ok(origin),
        Some(_) => Err("SecurityError: an opaque origin has no files".to_string()),
        None => Err("SecurityError: no document origin".to_string()),
    }
}

/// What a refused file operation reads as in script.
fn message(error: &StorageError) -> String {
    match error {
        StorageError::OpaqueOrigin => "SecurityError: an opaque origin has no files".to_string(),
        StorageError::QuotaExceeded { .. } => format!("QuotaExceededError: {error}"),
        StorageError::InvalidPath(_) => format!("TypeError: {error}"),
        StorageError::NoSuchCache(_) | StorageError::Io(_) => format!("UnknownError: {error}"),
    }
}

fn reject(it: &mut dyn NativeHost, why: String) -> swiftforge_js::Result<Value> {
    let promise = it.new_promise();
    it.reject_promise(promise.clone(), Value::string(why))?;
    Ok(Value::Promise(promise))
}

fn resolve(it: &mut dyn NativeHost, value: Value) -> swiftforge_js::Result<Value> {
    let promise = it.new_promise();
    it.resolve_promise(promise.clone(), value)?;
    Ok(Value::Promise(promise))
}

/// The bytes a `write(data)` argument carries: a string is UTF-8, a typed
/// array's elements are the bytes.
fn write_bytes(data: &Value) -> Vec<u8> {
    match data {
        Value::String(s) => s.to_string().into_bytes(),
        Value::Object(o) => {
            let elements = o.borrow().elements.clone();
            if elements.is_empty() {
                data.to_string().into_bytes()
            } else {
                elements
                    .iter()
                    .map(|v| v.to_number() as u8)
                    .collect::<Vec<u8>>()
            }
        }
        other => other.to_string().into_bytes(),
    }
}

fn join(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_string()
    } else {
        format!("{prefix}/{name}")
    }
}

/// A `FileSystemFileHandle` for `path`.
fn make_file_handle(state: &HostRef, path: &str) -> Value {
    let handle = Value::object();
    let name = path.rsplit('/').next().unwrap_or(path).to_string();
    {
        let mut b = handle.as_object().borrow_mut();
        b.set("name", Value::string(name.clone()));
        b.set("kind", Value::string("file"));
    }

    // getFile() -> File
    let st = state.clone();
    let file_path = path.to_string();
    handle.as_object().borrow_mut().set(
        "getFile",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, _a| {
            let origin = match require_origin(&st) {
                Ok(origin) => origin,
                Err(why) => return reject(it, why),
            };
            let bytes = with_store(|store| store.read_file(&origin, &file_path).map(|b| b.to_vec()));
            let Some(bytes) = bytes else {
                return reject(it, "NotFoundError: no such file".to_string());
            };
            let file = Value::object();
            {
                let mut b = file.as_object().borrow_mut();
                b.set("name", Value::string(file_path.rsplit('/').next().unwrap_or(&file_path)));
                b.set("size", Value::Number(bytes.len() as f64));
                b.set("type", Value::string("application/octet-stream"));
            }
            let text = String::from_utf8_lossy(&bytes).to_string();
            let text_for_method = text.clone();
            file.as_object().borrow_mut().set(
                "text",
                Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, _a| {
                    resolve(it, Value::string(text_for_method.clone()))
                })))),
            );
            let bytes_for_method = bytes.clone();
            file.as_object().borrow_mut().set(
                "arrayBuffer",
                Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, _a| {
                    // The engine's binary value is a typed array: its elements
                    // are the bytes, in order.
                    let array = Value::array(
                        bytes_for_method
                            .iter()
                            .map(|byte| Value::Number(*byte as f64))
                            .collect(),
                    );
                    resolve(it, array)
                })))),
            );
            resolve(it, file)
        })))),
    );

    // createWritable() -> a writable that commits on close()
    let st = state.clone();
    let write_path = path.to_string();
    handle.as_object().borrow_mut().set(
        "createWritable",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, _a| {
            let buffer: Rc<RefCell<Vec<u8>>> = Rc::new(RefCell::new(Vec::new()));
            let writable = Value::object();
            let pending = buffer.clone();
            writable.as_object().borrow_mut().set(
                "write",
                Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
                    if let Some(data) = args.first() {
                        pending.borrow_mut().extend(write_bytes(data));
                    }
                    resolve(it, Value::Undefined)
                })))),
            );
            let st = st.clone();
            let close_path = write_path.clone();
            let to_write = buffer.clone();
            writable.as_object().borrow_mut().set(
                "close",
                Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, _a| {
                    let origin = match require_origin(&st) {
                        Ok(origin) => origin,
                        Err(why) => return reject(it, why),
                    };
                    let bytes = std::mem::take(&mut *to_write.borrow_mut());
                    match with_store(|store| store.write_file(&origin, &close_path, bytes)) {
                        Ok(()) => resolve(it, Value::Undefined),
                        Err(e) => reject(it, message(&e)),
                    }
                })))),
            );
            let pending = buffer.clone();
            writable.as_object().borrow_mut().set(
                "abort",
                Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, _a| {
                    // Nothing was written: `close` is what commits.
                    pending.borrow_mut().clear();
                    resolve(it, Value::Undefined)
                })))),
            );
            resolve(it, writable)
        })))),
    );

    handle
}

/// A `FileSystemDirectoryHandle` for one directory of the origin's tree.
fn make_directory_handle(state: &HostRef, prefix: &str) -> Value {
    let handle = Value::object();
    let name = prefix.rsplit('/').next().unwrap_or("").to_string();
    {
        let mut b = handle.as_object().borrow_mut();
        b.set("name", Value::string(name));
        b.set("kind", Value::string("directory"));
    }

    // getFileHandle(name, {create})
    let st = state.clone();
    let dir = prefix.to_string();
    handle.as_object().borrow_mut().set(
        "getFileHandle",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            let origin = match require_origin(&st) {
                Ok(origin) => origin,
                Err(why) => return reject(it, why),
            };
            let name = args.first().map(|v| v.to_string()).unwrap_or_default();
            let create = match args.get(1) {
                Some(Value::Object(o)) => {
                    o.borrow().get("create").map(|v| v.is_truthy()).unwrap_or(false)
                }
                _ => false,
            };
            let path = join(&dir, &name);
            let exists = with_store(|store| store.read_file(&origin, &path).is_some());
            if !exists && !create {
                return reject(it, "NotFoundError: no such file".to_string());
            }
            if !exists {
                // `create: true` makes an empty file, and a path outside the
                // tree is refused by the store rather than by a check here.
                let empty: Vec<u8> = Vec::new();
                if let Err(e) = with_store(|store| store.write_file(&origin, &path, empty)) {
                    return reject(it, message(&e));
                }
            }
            resolve(it, make_file_handle(&st, &path))
        })))),
    );

    // removeEntry(name)
    let st = state.clone();
    let dir = prefix.to_string();
    handle.as_object().borrow_mut().set(
        "removeEntry",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            let origin = match require_origin(&st) {
                Ok(origin) => origin,
                Err(why) => return reject(it, why),
            };
            let name = args.first().map(|v| v.to_string()).unwrap_or_default();
            match with_store(|store| store.delete_file(&origin, &join(&dir, &name))) {
                Ok(_) => resolve(it, Value::Undefined),
                Err(e) => reject(it, message(&e)),
            }
        })))),
    );

    handle
}

/// Install `navigator.storage`.
pub fn install(navigator: &Value, state: &HostRef) {
    let storage = Value::object();

    // getDirectory() -> the origin's root directory
    let st = state.clone();
    let root = make_directory_handle(state, "");
    storage.as_object().borrow_mut().set(
        "getDirectory",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, _a| {
            if let Err(why) = require_origin(&st) {
                return reject(it, why);
            }
            resolve(it, root.clone())
        })))),
    );

    // estimate() -> {quota, usage}
    let st = state.clone();
    storage.as_object().borrow_mut().set(
        "estimate",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, _a| {
            let origin = match require_origin(&st) {
                Ok(origin) => origin,
                Err(why) => return reject(it, why),
            };
            let (usage, quota) = with_store(|store| {
                (store.used_bytes(&origin), store.origin_limit())
            });
            let estimate = Value::object();
            {
                let mut b = estimate.as_object().borrow_mut();
                b.set("quota", Value::Number(quota as f64));
                b.set("usage", Value::Number(usage as f64));
            }
            resolve(it, estimate)
        })))),
    );

    navigator
        .as_object()
        .borrow_mut()
        .set("storage", storage);
}
