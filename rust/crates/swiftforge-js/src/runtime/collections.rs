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
pub(crate) fn store_set_delete(store: &Value, v: &Value) {
    if let Value::Object(o) = store { let mut o=o.borrow_mut(); o.elements.retain(|x| !value_eq(x, v)); }
}
pub(crate) fn store_set_size(store: &Value) -> usize {
    if let Value::Object(o) = store { return o.borrow().elements.len(); }
    0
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
