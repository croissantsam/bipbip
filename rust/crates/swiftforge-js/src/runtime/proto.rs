use super::*;
use std::rc::Weak;

/// Whether the function an entry belongs to is still alive. The table holds a
/// `Weak`, so the allocation (and therefore the address used as the key) stays
/// reserved while the entry exists: a function created later can never land on
/// it and read a dead one's prototype, properties or accessors.
fn alive(f: &Weak<Function>) -> bool {
    f.strong_count() > 0
}

/// Drop every entry whose function has died. Each table runs this whenever it
/// grows, so a dead function's prototype, statics and accessors go away as the
/// table is used instead of lingering until the next interpreter.
fn prune_dead<B>(m: &mut HashMap<usize, (Weak<Function>, B)>) {
    m.retain(|_, (w, _)| alive(w));
}

pub(crate) fn fn_proto_get(f: &Value) -> Option<Value> {
    if let Value::Function(rc) = f {
        let ptr = Rc::as_ptr(rc) as usize;
        return FN_PROTOS.with(|m| match m.borrow().get(&ptr) {
            Some((w, v)) if alive(w) => Some(v.clone()),
            _ => None,
        });
    }
    None
}

/// The `FN_PROPS` bucket for `f`, created on first use and replaced when it
/// belongs to a function that is gone.
pub(crate) fn fn_props_bucket(f: &Rc<Function>) -> Rc<RefCell<HashMap<String, Value>>> {
    let ptr = Rc::as_ptr(f) as usize;
    FN_PROPS.with(|m| {
        let mut m = m.borrow_mut();
        if let Some((w, bucket)) = m.get(&ptr) {
            if alive(w) {
                return bucket.clone();
            }
            m.remove(&ptr);
        }
        prune_dead(&mut m);
        let bucket = Rc::new(RefCell::new(HashMap::new()));
        m.insert(ptr, (Rc::downgrade(f), bucket.clone()));
        bucket
    })
}

fn fn_getter_bucket(f: &Rc<Function>) -> Rc<RefCell<HashMap<String, Value>>> {
    let ptr = Rc::as_ptr(f) as usize;
    FN_GETTERS.with(|m| {
        let mut m = m.borrow_mut();
        if let Some((w, bucket)) = m.get(&ptr) {
            if alive(w) {
                return bucket.clone();
            }
            m.remove(&ptr);
        }
        prune_dead(&mut m);
        let bucket = Rc::new(RefCell::new(HashMap::new()));
        m.insert(ptr, (Rc::downgrade(f), bucket.clone()));
        bucket
    })
}

/// Set a static property on a function value (`Object.assign(fn, {...})`, the
/// statics of a class): `FN_PROPS`, which member access consults.
pub(crate) fn set_fn_prop(f: &Rc<Function>, key: &str, v: Value) {
    fn_props_bucket(f).borrow_mut().insert(key.to_string(), v);
}

/// The static property `key` of `f`, if the function is alive and has one.
pub(crate) fn fn_prop(f: &Rc<Function>, key: &str) -> Option<Value> {
    let ptr = Rc::as_ptr(f) as usize;
    FN_PROPS.with(|m| match m.borrow().get(&ptr) {
        Some((w, bucket)) if alive(w) => bucket.borrow().get(key).cloned(),
        _ => None,
    })
}

/// Set an accessor on a function value (`static get x(){}` on a class).
pub(crate) fn set_fn_getter(f: &Rc<Function>, key: &str, getter: Value) {
    fn_getter_bucket(f).borrow_mut().insert(key.to_string(), getter);
}

/// The accessor installed on a function value for `key`, if any.
pub(crate) fn fn_getter(f: &Rc<Function>, key: &str) -> Option<Value> {
    let ptr = Rc::as_ptr(f) as usize;
    FN_GETTERS.with(|m| match m.borrow().get(&ptr) {
        Some((w, bucket)) if alive(w) => bucket.borrow().get(key).cloned(),
        _ => None,
    })
}

/// Install `v` as `f`'s prototype object, replacing the empty one
/// `fn_proto_get_or_create` would create, so `f.prototype` is `v` and an instance
/// built with `v` as its prototype reports that same object.
pub(crate) fn fn_proto_set(f: &Rc<Function>, v: Value) {
    let ptr = Rc::as_ptr(f) as usize;
    FN_PROTOS.with(|m| {
        let mut m = m.borrow_mut();
        prune_dead(&mut m);
        m.insert(ptr, (Rc::downgrade(f), v));
    });
}

pub(crate) fn fn_proto_get_or_create(f: &Rc<Function>) -> Value {
    let ptr = Rc::as_ptr(f) as usize;
    FN_PROTOS.with(|m| {
        let mut m = m.borrow_mut();
        if let Some((w, v)) = m.get(&ptr) {
            if alive(w) {
                return v.clone();
            }
            m.remove(&ptr);
        }
        prune_dead(&mut m);
        let v = Value::object();
        m.insert(ptr, (Rc::downgrade(f), v.clone()));
        v
    })
}

/// Drop the entries of functions nothing can reach any more. Each entry's
/// `Weak` keeps its address reserved, so without a sweep a thread that keeps
/// building interpreters would accumulate dead ones; a new interpreter sweeps.
pub(crate) fn sweep_dead_function_tables() {
    FN_PROTOS.with(|m| m.borrow_mut().retain(|_, (w, _)| alive(w)));
    FN_PROPS.with(|m| m.borrow_mut().retain(|_, (w, _)| alive(w)));
    FN_GETTERS.with(|m| m.borrow_mut().retain(|_, (w, _)| alive(w)));
}

/// Walk an object's prototype chain looking for `key`.
pub(crate) fn walk_proto(o: &Object, key: &str) -> Option<Value> {
    let mut cur = o.proto.clone();
    while let Some(p) = cur {
        if let Value::Object(po) = &p {
            let po = po.borrow();
            if let Some(v) = po.get(key) {
                return Some(v.clone());
            }
            cur = po.proto.clone();
        } else {
            break;
        }
    }
    None
}

pub(crate) fn module_get(exports: &Value, name: &str) -> Value {
    if let Value::Object(o) = exports {
        if let Some(v) = o.borrow().get(name) {
            return v.clone();
        }
        // CJS interop: `import X from '...'` with no default -> the namespace.
        if name == "default" {
            return exports.clone();
        }
    }
    Value::Undefined
}

#[cfg(test)]
mod tests {
    use super::*;

    fn native() -> Rc<Function> {
        Rc::new(Function::Native(Box::new(|_, _, _| Ok(Value::Undefined))))
    }

    /// The tables a dead interpreter leaves behind are dropped when the next
    /// one starts, so the function that takes the address afterwards answers
    /// its own prototype and statics rather than the dead one's.
    #[test]
    fn a_new_interpreter_does_not_see_the_tables_of_a_dead_one() {
        let first = native();
        let proto = fn_proto_get_or_create(&first);
        proto.as_object().borrow_mut().set("marker", Value::Bool(true));
        set_fn_prop(&first, "staticMarker", Value::Bool(true));
        set_fn_getter(&first, "accessorMarker", Value::Bool(true));
        let addr = Rc::as_ptr(&first) as usize;
        drop(first);

        sweep_dead_function_tables();

        assert!(!FN_PROTOS.with(|m| m.borrow().contains_key(&addr)));
        assert!(!FN_PROPS.with(|m| m.borrow().contains_key(&addr)));
        assert!(!FN_GETTERS.with(|m| m.borrow().contains_key(&addr)));

        let second = native();
        let fresh = fn_proto_get_or_create(&second);
        assert!(fresh.as_object().borrow().get("marker").is_none());
        assert!(fn_prop(&second, "staticMarker").is_none());
        assert!(fn_getter(&second, "accessorMarker").is_none());
    }

    /// A new entry purges the table's dead ones as it grows, so they do not
    /// wait for the next interpreter.
    #[test]
    fn a_new_entry_drops_a_tables_dead_entries_eagerly() {
        let first = native();
        let _proto = fn_proto_get_or_create(&first);
        set_fn_prop(&first, "staticMarker", Value::Bool(true));
        let addr = Rc::as_ptr(&first) as usize;
        drop(first);

        let second = native();
        let _fresh = fn_proto_get_or_create(&second);
        set_fn_prop(&second, "staticMarker", Value::Bool(true));

        assert!(!FN_PROTOS.with(|m| m.borrow().contains_key(&addr)));
        assert!(!FN_PROPS.with(|m| m.borrow().contains_key(&addr)));
        assert_eq!(FN_PROTOS.with(|m| m.borrow().len()), 1);
        assert_eq!(FN_PROPS.with(|m| m.borrow().len()), 1);
    }

    /// Until a sweep, an entry keeps a weak reference to its function, which
    /// keeps that function's address reserved: the allocator cannot hand it to
    /// a new function, so no lookup can read the dead one's tables.
    #[test]
    fn an_entry_reserves_its_functions_address_until_a_sweep() {
        let first = native();
        let _proto = fn_proto_get_or_create(&first);
        let addr = Rc::as_ptr(&first) as usize;
        drop(first);

        assert!(FN_PROTOS.with(|m| m.borrow().contains_key(&addr)));
        sweep_dead_function_tables();
        assert!(!FN_PROTOS.with(|m| m.borrow().contains_key(&addr)));
    }
}
