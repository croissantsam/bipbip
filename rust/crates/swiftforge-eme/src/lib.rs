//! Encrypted Media Extensions: the ClearKey key system.
//!
//! The page's path is the standard one: `navigator.requestMediaKeySystemAccess`
//! answers an access object, `createMediaKeys` builds a `MediaKeys`, and
//! `createSession` a `MediaKeySession`. `generateRequest` raises the session's
//! `message` with a ClearKey license request, `update` installs the keys the
//! license answers, and `keyStatuses` reports them. A refused key system, a
//! license that names no key and a closed session answer the errors the spec
//! names.
//!
//! ClearKey is the only key system: it needs no platform DRM service and no
//! certificate chain, so the engine can implement it completely (ADR 0079).
//! `org.w3.clearkey` is the only name `requestMediaKeySystemAccess` accepts.
//!
//! The keys a session installs are also the engine's: [`decrypt_sample`] is the
//! call a media path makes with a key id, an IV and a sample, and it answers the
//! AES-128-CTR plaintext only when that key id is usable on this thread. What
//! this slice does, and only this: the key-system objects, the license and its
//! keys, and sample decryption. A `<video>` does not read encrypted samples yet,
//! so no element consumes these keys; ADR 0079 records that as the next slice.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use swiftforge_js::{Function, NativeHost, Value};

mod aes;
mod clearkey;

pub use aes::decrypt_ctr;

/// The one key system the engine implements.
const KEY_SYSTEM: &str = "org.w3.clearkey";

/// One live session: the keys it installed and whether it is closed.
struct Session {
    keys: HashMap<[u8; 16], [u8; 16]>,
    closed: bool,
    /// The promise `session.closed` answers; resolved by `close()`.
    closed_promise: Value,
    /// The session object, for its `message` and `keystatuseschange` events.
    target: Value,
}

thread_local! {
    static SESSIONS: RefCell<HashMap<u64, Session>> = RefCell::new(HashMap::new());
    static LISTENERS: RefCell<Vec<(u64, String, Value)>> = RefCell::new(Vec::new());
    /// Every key any session installed on this thread: the store a decryptor
    /// reads. A key id is unique per origin by the license that carries it.
    static STORE: RefCell<HashMap<[u8; 16], [u8; 16]>> = RefCell::new(HashMap::new());
    static NEXT: Cell<u64> = const { Cell::new(1) };
}

/// Install `navigator.requestMediaKeySystemAccess`.
pub fn install(navigator: &Value) {
    navigator.as_object().borrow_mut().set(
        "requestMediaKeySystemAccess",
        native(move |it, _this, args| {
            let promise = it.new_promise();
            let system = args.first().map(|value| value.to_string()).unwrap_or_default();
            if system != KEY_SYSTEM {
                it.reject_promise(
                    promise.clone(),
                    exception(
                        "NotSupportedError",
                        &format!("{system} is not a key system this engine implements"),
                    ),
                )?;
                return Ok(Value::Promise(promise));
            }
            it.resolve_promise(promise.clone(), access_value(&system))?;
            Ok(Value::Promise(promise))
        }),
    );
}

/// The page's sample path: decrypt `data` with the key a session installed for
/// `kid`. `None` when no session made that key usable on this thread.
pub fn decrypt_sample(kid: &[u8; 16], iv: &[u8; 16], data: &[u8]) -> Option<Vec<u8>> {
    STORE.with(|store| {
        store
            .borrow()
            .get(kid)
            .map(|key| aes::decrypt_ctr(key, iv, data))
    })
}

/// `MediaKeySystemAccess`: the key system's name, its configuration and the
/// `createMediaKeys` a page calls next.
fn access_value(system: &str) -> Value {
    let access = Value::object();
    {
        let mut o = access.as_object().borrow_mut();
        o.class = "MediaKeySystemAccess".to_string();
        o.set("keySystem", Value::string(system));
    }
    access.as_object().borrow_mut().set(
        "getConfiguration",
        native(|_it, _this, _args| Ok(configuration())),
    );
    access.as_object().borrow_mut().set(
        "createMediaKeys",
        native(|it, _this, _args| {
            let promise = it.new_promise();
            it.resolve_promise(promise.clone(), media_keys_value())?;
            Ok(Value::Promise(promise))
        }),
    );
    access
}

fn configuration() -> Value {
    let config = Value::object();
    {
        let mut o = config.as_object().borrow_mut();
        o.class = "MediaKeySystemConfiguration".to_string();
        o.set(
            "initDataTypes",
            Value::array(vec![
                Value::string("keyids"),
                Value::string("cenc"),
            ]),
        );
        o.set("distinctiveIdentifier", Value::string("optional"));
        o.set("persistentState", Value::string("optional"));
        o.set(
            "sessionTypes",
            Value::array(vec![Value::string("temporary")]),
        );
    }
    config
}

fn media_keys_value() -> Value {
    let keys = Value::object();
    keys.as_object().borrow_mut().class = "MediaKeys".to_string();
    keys.as_object().borrow_mut().set(
        "createSession",
        native(|it, _this, _args| {
            let id = next_id();
            Ok(session_value(it, id))
        }),
    );
    keys.as_object().borrow_mut().set(
        "setServerCertificate",
        native(|it, _this, _args| {
            let promise = it.new_promise();
            it.reject_promise(
                promise.clone(),
                exception(
                    "NotSupportedError",
                    "ClearKey takes its keys in the license, not a server certificate",
                ),
            )?;
            Ok(Value::Promise(promise))
        }),
    );
    keys
}

fn session_value(it: &mut dyn NativeHost, id: u64) -> Value {
    let closed = it.new_promise();
    let session = Value::object();
    {
        let mut o = session.as_object().borrow_mut();
        o.class = "MediaKeySession".to_string();
        o.set("__sfEmeSession", Value::Number(id as f64));
        o.set("sessionId", Value::string(format!("session-{id}")));
        o.set("expiration", Value::Number(f64::NAN));
        o.set("onkeystatuseschange", Value::Null);
        o.set("onmessage", Value::Null);
    }
    event_target(&session, id);
    {
        let closed = Value::Promise(closed.clone());
        SESSIONS.with(|sessions| {
            sessions.borrow_mut().insert(
                id,
                Session {
                    keys: HashMap::new(),
                    closed: false,
                    closed_promise: closed,
                    target: session.clone(),
                },
            );
        });
    }
    {
        let promise = Value::Promise(closed);
        session
            .as_object()
            .borrow_mut()
            .set_accessor(
                "closed",
                native(move |_it, _this, _args| Ok(promise.clone())),
            );
    }
    session.as_object().borrow_mut().set_accessor(
        "keyStatuses",
        native(move |_it, _this, _args| Ok(key_statuses(id))),
    );
    session.as_object().borrow_mut().set(
        "generateRequest",
        native(move |it, _this, args| {
            let promise = it.new_promise();
            let data = args.get(1).map(bytes_of).unwrap_or_default();
            let kids = clearkey::kids_from_init_data(&data);
            if kids.is_empty() {
                it.reject_promise(
                    promise.clone(),
                    exception(
                        "NotSupportedError",
                        "the init data names no key id this engine can read",
                    ),
                )?;
                return Ok(Value::Promise(promise));
            }
            let request = clearkey::license_request(&kids);
            fire(
                it,
                id,
                "message",
                Some(("messageType", Value::string("license-request"))),
                Some(("message", bytes_value(request.as_bytes()))),
            );
            it.resolve_promise(promise.clone(), Value::Undefined)?;
            Ok(Value::Promise(promise))
        }),
    );
    session.as_object().borrow_mut().set(
        "update",
        native(move |it, _this, args| {
            let promise = it.new_promise();
            let data = args.first().map(bytes_of).unwrap_or_default();
            let text = String::from_utf8_lossy(&data).to_string();
            let keys = clearkey::license_keys(&text);
            if keys.is_empty() {
                it.reject_promise(
                    promise.clone(),
                    exception(
                        "InvalidAccessError",
                        "the license carries no ClearKey key this engine can read",
                    ),
                )?;
                return Ok(Value::Promise(promise));
            }
            SESSIONS.with(|sessions| {
                let mut all = sessions.borrow_mut();
                if let Some(session) = all.get_mut(&id) {
                    for (kid, key) in &keys {
                        session.keys.insert(*kid, *key);
                    }
                }
            });
            STORE.with(|store| {
                let mut store = store.borrow_mut();
                for (kid, key) in &keys {
                    store.insert(*kid, *key);
                }
            });
            fire(it, id, "keystatuseschange", None, None);
            it.resolve_promise(promise.clone(), Value::Undefined)?;
            Ok(Value::Promise(promise))
        }),
    );
    session.as_object().borrow_mut().set(
        "close",
        native(move |it, _this, _args| {
            let promise = it.new_promise();
            let closed_promise = SESSIONS.with(|sessions| {
                let mut all = sessions.borrow_mut();
                match all.get_mut(&id) {
                    Some(session) => {
                        session.closed = true;
                        Some(session.closed_promise.clone())
                    }
                    None => None,
                }
            });
            it.resolve_promise(promise.clone(), Value::Undefined)?;
            if let Some(Value::Promise(closed)) = closed_promise {
                it.resolve_promise(closed, Value::Undefined)?;
            }
            Ok(Value::Promise(promise))
        }),
    );
    session.as_object().borrow_mut().set(
        "remove",
        native(|it, _this, _args| {
            let promise = it.new_promise();
            it.reject_promise(
                promise.clone(),
                exception(
                    "NotSupportedError",
                    "a temporary ClearKey session holds no persisted key to remove",
                ),
            )?;
            Ok(Value::Promise(promise))
        }),
    );
    session
}

/// `session.keyStatuses`: a map of the key ids this session installed.
fn key_statuses(id: u64) -> Value {
    let map = Value::object();
    map.as_object().borrow_mut().class = "MediaKeyStatusMap".to_string();
    let size = SESSIONS.with(|sessions| {
        sessions
            .borrow()
            .get(&id)
            .map(|session| session.keys.len())
            .unwrap_or(0)
    });
    map.as_object()
        .borrow_mut()
        .set("size", Value::Number(size as f64));
    map.as_object().borrow_mut().set(
        "get",
        native(move |_it, _this, args| {
            let status = match args.first().and_then(key_of) {
                Some(kid) if has_key(id, &kid) => Value::string("usable"),
                _ => Value::Undefined,
            };
            Ok(status)
        }),
    );
    map.as_object().borrow_mut().set(
        "has",
        native(move |_it, _this, args| {
            Ok(Value::Bool(
                args.first()
                    .and_then(key_of)
                    .is_some_and(|kid| has_key(id, &kid)),
            ))
        }),
    );
    map
}

fn has_key(id: u64, kid: &[u8; 16]) -> bool {
    SESSIONS.with(|sessions| {
        sessions
            .borrow()
            .get(&id)
            .is_some_and(|session| !session.closed && session.keys.contains_key(kid))
    })
}

/// The event target methods a session has: `addEventListener`,
/// `removeEventListener` and its `on<type>` attributes.
fn event_target(session: &Value, id: u64) {
    session.as_object().borrow_mut().set(
        "addEventListener",
        native(move |_it, _this, args| {
            let kind = args.first().map(|value| value.to_string()).unwrap_or_default();
            let callback = args.get(1).cloned().unwrap_or(Value::Undefined);
            if matches!(callback, Value::Function(_)) {
                LISTENERS.with(|listeners| {
                    listeners.borrow_mut().push((id, kind, callback));
                });
            }
            Ok(Value::Undefined)
        }),
    );
    session.as_object().borrow_mut().set(
        "removeEventListener",
        native(move |_it, _this, args| {
            let kind = args.first().map(|value| value.to_string()).unwrap_or_default();
            let callback = args.get(1).cloned().unwrap_or(Value::Undefined);
            LISTENERS.with(|listeners| {
                listeners.borrow_mut().retain(|(target, name, cb)| {
                    !(*target == id && *name == kind && same(cb, &callback))
                });
            });
            Ok(Value::Undefined)
        }),
    );
}

/// Fire `kind` at a session: its `on<kind>` handler, then its listeners.
fn fire(
    it: &mut dyn NativeHost,
    id: u64,
    kind: &str,
    first: Option<(&str, Value)>,
    second: Option<(&str, Value)>,
) {
    let Some(target) =
        SESSIONS.with(|sessions| sessions.borrow().get(&id).map(|session| session.target.clone()))
    else {
        return;
    };
    let event = Value::object();
    {
        let mut e = event.as_object().borrow_mut();
        e.class = "MediaKeyMessageEvent".to_string();
        e.set("type", Value::string(kind));
        e.set("target", target.clone());
        if let Some((name, value)) = first {
            e.set(name, value);
        }
        if let Some((name, value)) = second {
            e.set(name, value);
        }
    }
    if let Some(callback @ Value::Function(_)) = target
        .as_object()
        .borrow()
        .get(&format!("on{kind}"))
    {
        let _ = it.invoke(target.clone(), callback.clone(), vec![event.clone()]);
    }
    let callbacks: Vec<Value> = LISTENERS.with(|listeners| {
        listeners
            .borrow()
            .iter()
            .filter(|(target, name, _)| *target == id && name == kind)
            .map(|(_, _, callback)| callback.clone())
            .collect()
    });
    for callback in callbacks {
        let _ = it.invoke(target.clone(), callback.clone(), vec![event.clone()]);
    }
}

fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Function(x), Value::Function(y)) => Rc::ptr_eq(x, y),
        _ => false,
    }
}

/// A `BufferSource` or a string as bytes. The engine's object model carries an
/// array's entries in `elements`, so a `Uint8Array` reads the same way.
fn bytes_of(value: &Value) -> Vec<u8> {
    match value {
        Value::String(text) => text.as_bytes().to_vec(),
        Value::Object(object) => object
            .borrow()
            .elements
            .iter()
            .map(|element| element.to_number() as u8)
            .collect(),
        _ => Vec::new(),
    }
}

/// A key id from a `BufferSource`, a plain array or its base64url text.
fn key_of(value: &Value) -> Option<[u8; 16]> {
    if let Value::String(text) = value {
        return clearkey::decode_b64url(text)?.try_into().ok();
    }
    let bytes = bytes_of(value);
    bytes.try_into().ok()
}

/// A `Uint8Array` holding `bytes`, the shape `message` takes.
fn bytes_value(bytes: &[u8]) -> Value {
    let array = Value::array(
        bytes
            .iter()
            .map(|byte| Value::Number(f64::from(*byte)))
            .collect(),
    );
    if let Value::Object(object) = &array {
        object.borrow_mut().class = "Uint8Array".to_string();
    }
    array
}

fn exception(name: &str, message: &str) -> Value {
    let error = Value::object();
    {
        let mut e = error.as_object().borrow_mut();
        e.class = "DOMException".to_string();
        e.set("name", Value::string(name));
        e.set("message", Value::string(message));
    }
    error
}

fn native<F>(f: F) -> Value
where
    F: Fn(&mut dyn NativeHost, Value, Vec<Value>) -> swiftforge_js::Result<Value> + 'static,
{
    Value::Function(Rc::new(Function::Native(Box::new(f))))
}

fn next_id() -> u64 {
    NEXT.with(|next| {
        let id = next.get();
        next.set(id + 1);
        id
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_a_session_did_not_install_does_not_decrypt() {
        let key = [0u8; 16];
        let iv = [0u8; 16];
        assert!(decrypt_sample(&key, &iv, &[0u8; 16]).is_none());
    }
}
