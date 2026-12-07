use super::*;

pub(crate) fn fn_proto_get(f: &Value) -> Option<Value> {
    if let Value::Function(rc) = f {
        let ptr = Rc::as_ptr(rc) as usize;
        return FN_PROTOS.with(|m| m.borrow().get(&ptr).cloned());
    }
    None
}

/// Set a static property on a function value (stored in `FN_PROPS`, which
/// `get_member` consults for functions).
pub(crate) fn set_fn_prop(f: &Rc<Function>, key: &str, v: Value) {
    let ptr = Rc::as_ptr(f) as usize;
    FN_PROPS.with(|m| {
        m.borrow_mut().entry(ptr).or_default().borrow_mut().insert(key.to_string(), v);
    });
}

/// Set an accessor on a function value (`static get x(){}` on a class).
pub(crate) fn set_fn_getter(f: &Rc<Function>, key: &str, getter: Value) {
    let ptr = Rc::as_ptr(f) as usize;
    FN_GETTERS.with(|m| {
        m.borrow_mut().entry(ptr).or_default().borrow_mut().insert(key.to_string(), getter);
    });
}

/// The accessor installed on a function value for `key`, if any.
pub(crate) fn fn_getter(f: &Rc<Function>, key: &str) -> Option<Value> {
    let ptr = Rc::as_ptr(f) as usize;
    FN_GETTERS.with(|m| m.borrow().get(&ptr).and_then(|g| g.borrow().get(key).cloned()))
}

/// Install `v` as `f`'s prototype object, replacing the empty one
/// `fn_proto_get_or_create` would create, so `f.prototype` is `v` and an instance
/// built with `v` as its prototype reports that same object.
pub(crate) fn fn_proto_set(f: &Rc<Function>, v: Value) {
    let ptr = Rc::as_ptr(f) as usize;
    FN_PROTOS.with(|m| {
        m.borrow_mut().insert(ptr, v);
    });
}

pub(crate) fn fn_proto_get_or_create(f: &Rc<Function>) -> Value {
    let ptr = Rc::as_ptr(f) as usize;
    FN_PROTOS.with(|m| {
        let mut m = m.borrow_mut();
        m.entry(ptr).or_insert_with(|| Value::object()).clone()
    })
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
