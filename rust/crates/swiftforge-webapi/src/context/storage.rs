use std::collections::{BTreeMap, HashMap};

use super::*;
use swiftforge_js::Error;
use swiftforge_origin::Origin;

/// The two Web Storage areas. They never share a backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum StorageKind {
    Local,
    Session,
}

/// The budget of one storage area per origin: 5 MiB, the size browsers use.
///
/// Web Storage counts keys and values in UTF-16 code units, two bytes each, so
/// the budget is measured in bytes of that encoding.
pub const MAX_STORAGE_BYTES: usize = 5 * 1024 * 1024;

/// One `(area, origin)` bucket.
#[derive(Debug, Default)]
struct Area {
    entries: BTreeMap<String, String>,
    /// Running total in bytes (see [`MAX_STORAGE_BYTES`]). Maintained on every
    /// write: recomputing it per `setItem` would make a page that stores many
    /// small keys pay a full scan for each one, which is itself the denial of
    /// service the quota exists to prevent.
    bytes: usize,
}

impl Area {
    /// One entry as Web Storage counts it: key plus value in UTF-16 code units,
    /// two bytes each.
    fn entry_bytes(key: &str, value: &str) -> usize {
        2 * (key.encode_utf16().count() + value.encode_utf16().count())
    }

    /// Whether `value` under `key` fits. `setItem` only throws when the area
    /// cannot hold the item, so the size of the value being replaced is freed
    /// first: an overwrite of the same key with the same size always fits.
    fn fits(&self, key: &str, value: &str) -> bool {
        let freed = self
            .entries
            .get(key)
            .map(|old| Area::entry_bytes(key, old))
            .unwrap_or(0);
        self.bytes - freed + Area::entry_bytes(key, value) <= MAX_STORAGE_BYTES
    }

    fn get(&self, key: &str) -> Option<&String> {
        self.entries.get(key)
    }

    fn insert(&mut self, key: String, value: String) {
        let freed = self
            .entries
            .get(&key)
            .map(|old| Area::entry_bytes(&key, old))
            .unwrap_or(0);
        self.bytes = self.bytes - freed + Area::entry_bytes(&key, &value);
        self.entries.insert(key, value);
    }

    fn remove(&mut self, key: &str) {
        if let Some(old) = self.entries.remove(key) {
            self.bytes -= Area::entry_bytes(key, &old);
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }

    fn len(&self) -> usize {
        self.entries.len()
    }

    fn key(&self, index: usize) -> Option<String> {
        self.entries.keys().nth(index).cloned()
    }
}

type Store = Rc<RefCell<Area>>;
/// Holds the store of the current opaque origin, if any.
type OpaqueSlot = Rc<RefCell<Option<(String, Store)>>>;

thread_local! {
    /// Backing stores keyed by (area, serialized origin). Web Storage is
    /// per-origin, so two documents on the same origin see the same data and
    /// two different origins never do. Thread-local because the engine is
    /// thread-confined and the values are `Rc`s.
    static STORES: RefCell<HashMap<(StorageKind, String), Store>> =
        RefCell::new(HashMap::new());
}

/// The shared store for `(kind, origin)`.
fn shared_store(kind: StorageKind, origin: &Origin) -> Store {
    STORES.with(|stores| {
        stores
            .borrow_mut()
            .entry((kind, origin.key()))
            .or_insert_with(|| Rc::new(RefCell::new(Area::default())))
            .clone()
    })
}

/// Resolve the backing store for the current document at call time, so a
/// browsing context that navigates to another origin switches storage without
/// being recreated (and keeps `window.localStorage` identity stable).
///
/// Opaque origins (`file:`, `data:`, …) get a store that lives only for that
/// origin instance: the spec would throw a `SecurityError`, and this is the same
/// "not shared, not persisted across navigations" outcome without breaking
/// pages that merely probe for support. The slot holds at most one such store,
/// so repeatedly loading local files does not accumulate memory.
fn resolve(
    state: &Rc<WebState>,
    kind: StorageKind,
    fallback: &Store,
    opaque_slot: &OpaqueSlot,
) -> Store {
    match state.document_origin.borrow().clone() {
        // Tuple origins share one store per origin.
        Some(origin) if !origin.is_opaque() => shared_store(kind, &origin),
        // Opaque: one store per origin instance, replaced on navigation.
        Some(origin) => {
            let key = origin.key();
            let mut slot = opaque_slot.borrow_mut();
            match slot.as_ref() {
                Some((slot_key, store)) if *slot_key == key => store.clone(),
                _ => {
                    let store: Store = Rc::new(RefCell::new(Area::default()));
                    *slot = Some((key, store.clone()));
                    store
                }
            }
        }
        // No document yet: a store owned by this `Storage` object.
        None => fallback.clone(),
    }
}

/// Create a `Storage` object (`localStorage` / `sessionStorage`) bound to
/// `state`'s current document origin.
pub(crate) fn make_storage(state: Rc<WebState>, kind: StorageKind) -> Value {
    let fallback: Store = Rc::new(RefCell::new(Area::default()));
    let opaque_slot: OpaqueSlot = Rc::new(RefCell::new(None));
    let obj = Value::object();
    if let Value::Object(o) = &obj {
        let mut m = o.borrow_mut();

        let st = state.clone();
        let fb = fallback.clone();
        let slot = opaque_slot.clone();
        m.set(
            "getItem",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                let k = args.first().map(|v| v.to_string()).unwrap_or_default();
                let store = resolve(&st, kind, &fb, &slot);
                let value = store.borrow().get(&k).cloned();
                Ok(match value {
                    Some(v) => Value::string(v),
                    None => Value::Null,
                })
            })))),
        );

        let st = state.clone();
        let fb = fallback.clone();
        let slot = opaque_slot.clone();
        m.set(
            "setItem",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                let k = args.first().map(|v| v.to_string()).unwrap_or_default();
                let v = args.get(1).map(|v| v.to_string()).unwrap_or_default();
                let store = resolve(&st, kind, &fb, &slot);
                let mut area = store.borrow_mut();
                if !area.fits(&k, &v) {
                    // The store is left exactly as it was: a refused write
                    // stores nothing and does not evict anything.
                    return Err(Error::new(
                        "QuotaExceededError: the storage quota for this origin has been exceeded",
                    ));
                }
                area.insert(k, v);
                Ok(Value::Undefined)
            })))),
        );

        let st = state.clone();
        let fb = fallback.clone();
        let slot = opaque_slot.clone();
        m.set(
            "removeItem",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                let k = args.first().map(|v| v.to_string()).unwrap_or_default();
                resolve(&st, kind, &fb, &slot).borrow_mut().remove(&k);
                Ok(Value::Undefined)
            })))),
        );

        let st = state.clone();
        let fb = fallback.clone();
        let slot = opaque_slot.clone();
        m.set(
            "clear",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                resolve(&st, kind, &fb, &slot).borrow_mut().clear();
                Ok(Value::Undefined)
            })))),
        );

        let st = state.clone();
        let fb = fallback.clone();
        let slot = opaque_slot.clone();
        m.set(
            "key",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                let idx = args
                    .first()
                    .map(|v| v.to_number() as usize)
                    .unwrap_or(usize::MAX);
                let store = resolve(&st, kind, &fb, &slot);
                let key = store.borrow().key(idx);
                Ok(match key {
                    Some(k) => Value::string(k),
                    None => Value::Null,
                })
            })))),
        );

        // `length` reflects the current origin's store.
        let st = state.clone();
        let fb = fallback.clone();
        let slot = opaque_slot.clone();
        m.set(
            "__len",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                Ok(Value::Number(
                    resolve(&st, kind, &fb, &slot).borrow().len() as f64
                ))
            })))),
        );
    }
    obj
}

/// Convenience re-export.
#[allow(dead_code)]
pub fn unwrap_doc(v: &Value) -> Option<usize> {
    Some(unwrap_doc_key(v))
}
