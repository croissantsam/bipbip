use super::*;
use crate::runtime::objects::{value_iterator, well_known_symbol};
use crate::value::to_property_key;

thread_local! {
    /// The engine's own `Set.prototype`, kept so instances keep it even after a
    /// bundle replaces the global `Set` (core-js does, and then its branded
    /// methods would run on engine sets and throw "Incompatible receiver").
    static SET_PROTO: std::cell::RefCell<Option<Value>> = const { std::cell::RefCell::new(None) };
}

/// A prototype method that forwards to the receiver's own method of the same
/// name. Every collection instance carries the real implementations; the
/// prototype has to answer too, because bundles feature-detect
/// `Set.prototype.forEach` and `Map.prototype.forEach` before they decide to
/// keep the engine's collection or replace it with their own.
fn forwarding_method(name: &'static str) -> Value {
    Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
        move |it, this, args| {
            let m = it.get_member(&this, name)?;
            it.invoke(this.clone(), m, args)
        },
    ))))
}

/// Give a collection constructor a real prototype object holding forwarding
/// methods, remember it for new instances, and answer it.
pub(crate) fn collection_proto(ctor: &Value, methods: &[&'static str], iterates: &'static str) -> Value {
    let Value::Function(f) = ctor else {
        return Value::Undefined;
    };
    let proto = crate::runtime::proto::fn_proto_get_or_create(f);
    if let Value::Object(p) = &proto {
        let mut p = p.borrow_mut();
        for name in methods {
            p.set(name, forwarding_method(name));
        }
        // `size` is an accessor, so it forwards through a getter.
        p.set_accessor(
            "size",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                |it, this, _a| it.get_member(&this, "size"),
            )))),
        );
        p.set(
            &to_property_key(&well_known_symbol("Symbol.iterator")),
            forwarding_method(iterates),
        );
    }
    proto
}

pub(crate) fn remember_set_proto(proto: Value) {
    SET_PROTO.with(|p| *p.borrow_mut() = Some(proto));
}

impl<'a> Interpreter<'a> {
/// Get the element list from a Set (its `__store`) or an array.
pub(crate) fn set_elements(v: &Value) -> Vec<Value> {
    if let Value::Object(o) = v {
        let o = o.borrow();
        if let Some(store) = o.get("__store") {
            return store.as_object().borrow().elements.clone();
        }
        if o.is_array {
            return o.elements.clone();
        }
    }
    Vec::new()
}

/// Build a Set object from an element list (deduped, insertion order).
pub(crate) fn set_new(elements: Vec<Value>) -> Value {
    let obj = Value::object();
    // Per-instance methods, constructor prototype for `instanceof` and
    // `Object.getPrototypeOf`.
    obj.as_object().borrow_mut().class = "Set".to_string();
    // Keep the engine's own prototype even if a bundle has replaced the global
    // `Set` with its own constructor and prototype.
    if let Some(proto) = SET_PROTO.with(|p| p.borrow().clone()) {
        obj.as_object().borrow_mut().proto = Some(proto);
    }
    let store = Value::array(Vec::new());
    for v in elements { store_set_add(&store, v); }
    obj.as_object().borrow_mut().set("__store", store.clone());
    let s = store.clone();
    // `add` returns the set, so `s.add(1).add(2)` chains.
    let ret = obj.clone();
    obj.as_object().borrow_mut().set("add", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| {
        if let Some(v)=a.first().cloned() { store_set_add(&s, v); }
        Ok(ret.clone())
    })))));
    let s = store.clone();
    obj.as_object().borrow_mut().set("has", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| {
        let v = a.first().cloned().unwrap_or(Value::Undefined);
        Ok(Value::Bool(store_set_has(&s, &v)))
    })))));
    let s = store.clone();
    obj.as_object().borrow_mut().set("delete", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| {
        let v = a.first().cloned().unwrap_or(Value::Undefined);
        Ok(Value::Bool(store_set_delete(&s, &v)))
    })))));
    let s = store.clone();
    // `Set.prototype.clear`: Svelte's scheduler calls it on its `seen_callbacks`
    // set at the end of every flush.
    obj.as_object().borrow_mut().set("clear", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,_a| {
        s.as_object().borrow_mut().elements.clear();
        Ok(Value::Undefined)
    })))));
    // `values`, `keys` and `[Symbol.iterator]` are one iterator method over the
    // elements, and `entries` yields `[value, value]` pairs — the iterator
    // protocol, not a plain array: `Array.from(set)` and `for (const x of set)`
    // read `next()` from it.
    let s = store.clone();
    let values_fn = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,_a| {
        Ok(value_iterator(s.as_object().borrow().elements.clone()))
    }))));
    obj.as_object().borrow_mut().set("values", values_fn.clone());
    obj.as_object().borrow_mut().set("keys", values_fn.clone());
    obj.as_object()
        .borrow_mut()
        .set(&to_property_key(&well_known_symbol("Symbol.iterator")), values_fn);
    let s = store.clone();
    obj.as_object().borrow_mut().set("entries", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,_a| {
        let out: Vec<Value> = s.as_object().borrow().elements.iter().map(|v| Value::array(vec![v.clone(), v.clone()])).collect();
        Ok(value_iterator(out))
    })))));
    let s = store.clone();
    let obj_fe = obj.clone();
    obj.as_object().borrow_mut().set("forEach", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |it,_t,a| {
        let cb = a.first().cloned().unwrap_or(Value::Undefined);
        let this_arg = a.get(1).cloned().unwrap_or(Value::Undefined);
        for v in s.as_object().borrow().elements.clone() {
            it.invoke(this_arg.clone(), cb.clone(), vec![v.clone(), v.clone(), obj_fe.clone()])?;
        }
        Ok(Value::Undefined)
    })))));
    // ES2024 set methods.
    let s = store.clone();
    obj.as_object().borrow_mut().set("union", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| {
        let mut out = s.as_object().borrow().elements.clone();
        out.extend(Self::set_elements(a.first().unwrap_or(&Value::Undefined)));
        Ok(Self::set_new(out))
    })))));
    let s = store.clone();
    obj.as_object().borrow_mut().set("intersection", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| {
        let other = Self::set_elements(a.first().unwrap_or(&Value::Undefined));
        let out: Vec<Value> = s.as_object().borrow().elements.iter().filter(|v| other.iter().any(|x| crate::runtime::value_eq(x, v))).cloned().collect();
        Ok(Self::set_new(out))
    })))));
    let s = store.clone();
    obj.as_object().borrow_mut().set("difference", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| {
        let other = Self::set_elements(a.first().unwrap_or(&Value::Undefined));
        let out: Vec<Value> = s.as_object().borrow().elements.iter().filter(|v| !other.iter().any(|x| crate::runtime::value_eq(x, v))).cloned().collect();
        Ok(Self::set_new(out))
    })))));
    let s = store.clone();
    obj.as_object().borrow_mut().set("symmetricDifference", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| {
        let other = Self::set_elements(a.first().unwrap_or(&Value::Undefined));
        let this = s.as_object().borrow().elements.clone();
        let mut out: Vec<Value> = this.iter().filter(|v| !other.iter().any(|x| crate::runtime::value_eq(x, v))).cloned().collect();
        out.extend(other.iter().filter(|v| !this.iter().any(|x| crate::runtime::value_eq(x, v))).cloned());
        Ok(Self::set_new(out))
    })))));
    let s = store.clone();
    obj.as_object().borrow_mut().set("isSubsetOf", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| {
        let other = Self::set_elements(a.first().unwrap_or(&Value::Undefined));
        Ok(Value::Bool(s.as_object().borrow().elements.iter().all(|v| other.iter().any(|x| crate::runtime::value_eq(x, v)))))
    })))));
    let s = store.clone();
    obj.as_object().borrow_mut().set("isSupersetOf", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| {
        let other = Self::set_elements(a.first().unwrap_or(&Value::Undefined));
        let this = s.as_object().borrow().elements.clone();
        Ok(Value::Bool(other.iter().all(|v| this.iter().any(|x| crate::runtime::value_eq(x, v)))))
    })))));
    let s = store.clone();
    obj.as_object().borrow_mut().set("isDisjointFrom", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| {
        let other = Self::set_elements(a.first().unwrap_or(&Value::Undefined));
        Ok(Value::Bool(!s.as_object().borrow().elements.iter().any(|v| other.iter().any(|x| crate::runtime::value_eq(x, v)))))
    })))));
    let s = store.clone();
    obj.as_object().borrow_mut().set_accessor("size", live_size(move || store_set_size(&s)));
    obj
}

/// A WeakMap: parallel key/value arrays looked up with `value_eq` (`===`), so
/// two structurally equal objects are different keys. Entries are held
/// strongly — there is no collector whose effect could be observed.
pub(crate) fn weak_map_new(entries: Vec<Value>) -> Value {
    let map = Value::object();
    let keys = Value::array(Vec::new());
    let vals = Value::array(Vec::new());
    for entry in entries {
        let Value::Object(e) = &entry else { continue };
        let e = e.borrow();
        let key = e.elements.first().cloned().unwrap_or(Value::Undefined);
        let val = e.elements.get(1).cloned().unwrap_or(Value::Undefined);
        map_set(&keys, &vals, key, val);
    }
    let mut map_obj = map.as_object().borrow_mut();
    map_obj.set("__keys", keys.clone());
    map_obj.set("__vals", vals.clone());
    let k = keys.clone();
    let v = vals.clone();
    // `set` returns its receiver, so `set(a, 1).set(b, 2)` chains.
    map_obj.set("set", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
        move |_i, this, a| {
            let key = a.first().cloned().unwrap_or(Value::Undefined);
            let val = a.get(1).cloned().unwrap_or(Value::Undefined);
            map_set(&k, &v, key, val);
            Ok(this)
        },
    )))));
    let k = keys.clone();
    let v = vals.clone();
    map_obj.set("get", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
        move |_i, _t, a| {
            let key = a.first().cloned().unwrap_or(Value::Undefined);
            Ok(map_get(&k, &v, &key).unwrap_or(Value::Undefined))
        },
    )))));
    let k = keys.clone();
    map_obj.set("has", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
        move |_i, _t, a| {
            let key = a.first().cloned().unwrap_or(Value::Undefined);
            Ok(Value::Bool(map_pos(&k, &key).is_some()))
        },
    )))));
    map_obj.set("delete", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
        move |_i, _t, a| {
            let key = a.first().cloned().unwrap_or(Value::Undefined);
            let Some(i) = map_pos(&keys, &key) else {
                return Ok(Value::Bool(false));
            };
            if let Value::Object(o) = &keys {
                o.borrow_mut().elements.remove(i);
            }
            if let Value::Object(o) = &vals {
                o.borrow_mut().elements.remove(i);
            }
            Ok(Value::Bool(true))
        },
    )))));
    drop(map_obj);
    map
}

/// A WeakSet: one array of members with identity comparisons.
pub(crate) fn weak_set_new(values: Vec<Value>) -> Value {
    let set = Value::object();
    let store = Value::array(Vec::new());
    for v in values {
        store_set_add(&store, v);
    }
    let mut set_obj = set.as_object().borrow_mut();
    set_obj.set("__store", store.clone());
    let s = store.clone();
    // `add` returns its receiver, so `add(a).add(b)` chains.
    set_obj.set("add", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
        move |_i, this, a| {
            if let Some(v) = a.first().cloned() {
                store_set_add(&s, v);
            }
            Ok(this)
        },
    )))));
    let s = store.clone();
    set_obj.set("has", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
        move |_i, _t, a| {
            let v = a.first().cloned().unwrap_or(Value::Undefined);
            Ok(Value::Bool(store_set_has(&s, &v)))
        },
    )))));
    set_obj.set("delete", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
        move |_i, _t, a| {
            let v = a.first().cloned().unwrap_or(Value::Undefined);
            Ok(Value::Bool(store_set_delete(&store, &v)))
        },
    )))));
    drop(set_obj);
    set
}

/// The `WeakMap`/`WeakSet` constructors: a fresh collection per call, seeded
/// from an array of entries (`[[k, v]]`) or of values.
fn weak_ctor(build: fn(Vec<Value>) -> Value) -> Value {
    Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, _t, a| {
        let seed = match a.first() {
            Some(Value::Object(o)) => o.borrow().elements.clone(),
            _ => Vec::new(),
        };
        Ok(build(seed))
    }))))
}

pub(crate) fn install_weak_collections(&mut self) {
    self.global
        .borrow_mut()
        .define("WeakMap".to_string(), Self::weak_ctor(Self::weak_map_new));
    self.global
        .borrow_mut()
        .define("WeakSet".to_string(), Self::weak_ctor(Self::weak_set_new));
}
}
