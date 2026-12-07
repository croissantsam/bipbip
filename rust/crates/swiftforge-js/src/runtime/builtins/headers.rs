use super::*;

// ---- Fetch Headers/Response helpers ----

pub(crate) fn collect_header_pairs(arr: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Value::Object(items) = arr {
        let b = items.borrow();
        if !b.is_array {
            return out;
        }
        for pair in b.elements.iter() {
            if let Value::Object(kv) = pair {
                let kb = kv.borrow();
                if !kb.is_array {
                    continue;
                }
                let k = kb.elements.first().map(|v| v.to_string()).unwrap_or_default();
                let v = kb.elements.get(1).map(|v| v.to_string()).unwrap_or_default();
                out.push((k, v));
            }
        }
    }
    out
}

pub(crate) fn get_header_pairs(obj: &Value) -> Vec<(String, String)> {
    if let Value::Object(o) = obj {
        let b = o.borrow();
        if let Some(arr) = b.get("__headersPairs") {
            return collect_header_pairs(&arr);
        }
    }
    Vec::new()
}

pub(crate) fn set_header_pairs(obj: &Value, pairs: Vec<(String, String)>) {
    let arr = Value::array(
        pairs
            .into_iter()
            .map(|(k, v)| Value::array(vec![Value::string(k), Value::string(v)]))
            .collect(),
    );
    if let Value::Object(o) = obj {
        o.borrow_mut().set("__headersPairs", arr);
    }
}

pub(crate) fn define_header_methods(obj: &Value) {
    let o = obj.as_object();
    // get(name)
    let g = obj.clone();
    o.borrow_mut().set("get", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, _t, a| {
        let k = a.first().map(|v| v.to_string()).unwrap_or_default();
        for (name, val) in get_header_pairs(&g) {
            if name.eq_ignore_ascii_case(&k) {
                return Ok(Value::string(val));
            }
        }
        Ok(Value::Null)
    })))));
    // set(name, value)
    let s = obj.clone();
    o.borrow_mut().set("set", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, _t, a| {
        let k = a.first().map(|v| v.to_string()).unwrap_or_default();
        let v = a.get(1).map(|v| v.to_string()).unwrap_or_default();
        let mut pairs = get_header_pairs(&s);
        pairs.retain(|(n, _)| !n.eq_ignore_ascii_case(&k));
        pairs.push((k, v));
        set_header_pairs(&s, pairs);
        Ok(Value::Undefined)
    })))));
    // has(name)
    let h = obj.clone();
    o.borrow_mut().set("has", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, _t, a| {
        let k = a.first().map(|v| v.to_string()).unwrap_or_default();
        Ok(Value::Bool(get_header_pairs(&h).iter().any(|(n, _)| n.eq_ignore_ascii_case(&k))))
    })))));
    // append(name, value)
    let ap = obj.clone();
    o.borrow_mut().set("append", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, _t, a| {
        let k = a.first().map(|v| v.to_string()).unwrap_or_default();
        let v = a.get(1).map(|v| v.to_string()).unwrap_or_default();
        let mut pairs = get_header_pairs(&ap);
        pairs.push((k, v));
        set_header_pairs(&ap, pairs);
        Ok(Value::Undefined)
    })))));
    // delete(name)
    let d = obj.clone();
    o.borrow_mut().set("delete", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, _t, a| {
        let k = a.first().map(|v| v.to_string()).unwrap_or_default();
        let mut pairs = get_header_pairs(&d);
        pairs.retain(|(n, _)| !n.eq_ignore_ascii_case(&k));
        set_header_pairs(&d, pairs);
        Ok(Value::Undefined)
    })))));
    // entries() -> [[k, v], ...]
    let en = obj.clone();
    o.borrow_mut().set("entries", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, _t, _a| {
        let pairs = get_header_pairs(&en);
        Ok(Value::array(
            pairs.into_iter().map(|(k, v)| Value::array(vec![Value::string(k), Value::string(v)])).collect(),
        ))
    })))));
    // keys()
    let kn = obj.clone();
    o.borrow_mut().set("keys", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, _t, _a| {
        Ok(Value::array(get_header_pairs(&kn).into_iter().map(|(k, _)| Value::string(k)).collect()))
    })))));
    // values()
    let vl = obj.clone();
    o.borrow_mut().set("values", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, _t, _a| {
        Ok(Value::array(get_header_pairs(&vl).into_iter().map(|(_, v)| Value::string(v)).collect()))
    })))));
    // forEach(cb)
    let fe = obj.clone();
    o.borrow_mut().set("forEach", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |it, _t, a| {
        let cb = a.first().cloned().unwrap_or(Value::Undefined);
        let this = fe.clone();
        for (k, v) in get_header_pairs(&fe) {
            it.invoke(this.clone(), cb.clone(), vec![Value::string(v), Value::string(k), this.clone()])?;
        }
        Ok(Value::Undefined)
    })))));
}
