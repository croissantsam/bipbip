use super::*;

pub(crate) fn store_set_add(store: &Value, v: Value) {
    if let Value::Object(o) = store {
        let mut o = o.borrow_mut();
        if !o.elements.iter().any(|x| value_eq(x, &v)) { o.elements.push(v); }
    }
}
pub(crate) fn store_set_has(store: &Value, v: &Value) -> bool {
    if let Value::Object(o) = store { return o.borrow().elements.iter().any(|x| value_eq(x, v)); }
    false
}
/// Remove `v` from a Set's store; reports whether it was there, which is what
/// `Set.prototype.delete` returns.
pub(crate) fn store_set_delete(store: &Value, v: &Value) -> bool {
    if let Value::Object(o) = store {
        let mut o = o.borrow_mut();
        let before = o.elements.len();
        o.elements.retain(|x| !value_eq(x, v));
        return o.elements.len() != before;
    }
    false
}
pub(crate) fn store_set_size(store: &Value) -> usize {
    if let Value::Object(o) = store { return o.borrow().elements.len(); }
    0
}
/// A live `size` accessor: re-reads `len` on every access, so a collection's
/// `size` follows later `set`/`add`/`delete` calls instead of being a snapshot
/// taken by the constructor.
pub(crate) fn live_size(len: impl Fn() -> usize + 'static) -> Value {
    Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, _t, _a| {
        Ok(Value::Number(len() as f64))
    }))))
}
pub(crate) fn map_pos(keys: &Value, key: &Value) -> Option<usize> {
    if let Value::Object(o) = keys { return o.borrow().elements.iter().position(|x| value_eq(x, key)); }
    None
}
pub(crate) fn map_set(keys: &Value, vals: &Value, key: Value, val: Value) {
    match map_pos(keys, &key) {
        Some(i) => { if let Value::Object(o)=vals { let mut o=o.borrow_mut(); if i<o.elements.len() { o.elements[i]=val; } } }
        None => {
            if let Value::Object(k)=keys { k.borrow_mut().elements.push(key); }
            if let Value::Object(v)=vals { v.borrow_mut().elements.push(val); }
        }
    }
}
pub(crate) fn map_get(keys: &Value, vals: &Value, key: &Value) -> Option<Value> {
    map_pos(keys, key).and_then(|i| { if let Value::Object(o)=vals { return o.borrow().elements.get(i).cloned(); } None })
}
