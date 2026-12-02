use super::*;

/// Create a minimal in-memory `Storage` instance (`localStorage` / `sessionStorage`).
pub(crate) fn make_storage() -> Value {
    let store: Rc<RefCell<std::collections::BTreeMap<String, String>>> =
        Rc::new(RefCell::new(std::collections::BTreeMap::new()));
    let obj = Value::object();
    if let Value::Object(o) = &obj {
        let mut m = o.borrow_mut();
        let s = store.clone();
        m.set("getItem", Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
            let k = args.first().map(|v| v.to_string()).unwrap_or_default();
            Ok(match s.borrow().get(&k) {
                Some(v) => Value::string(v.clone()),
                None => Value::Null,
            })
        })))));
        let s = store.clone();
        m.set("setItem", Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
            let k = args.first().map(|v| v.to_string()).unwrap_or_default();
            let v = args.get(1).map(|v| v.to_string()).unwrap_or_default();
            s.borrow_mut().insert(k, v);
            Ok(Value::Undefined)
        })))));
        let s = store.clone();
        m.set("removeItem", Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
            let k = args.first().map(|v| v.to_string()).unwrap_or_default();
            s.borrow_mut().remove(&k);
            Ok(Value::Undefined)
        })))));
        let s = store.clone();
        m.set("clear", Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
            s.borrow_mut().clear();
            Ok(Value::Undefined)
        })))));
        let s = store.clone();
        m.set("key", Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
            let idx = args.first().map(|v| v.to_number() as usize).unwrap_or(usize::MAX);
            Ok(match s.borrow().keys().nth(idx) {
                Some(k) => Value::string(k.clone()),
                None => Value::Null,
            })
        })))));
    }
    obj
}

/// Convenience re-export.
#[allow(dead_code)]
pub fn unwrap_doc(v: &Value) -> Option<usize> { Some(unwrap_doc_key(v)) }
