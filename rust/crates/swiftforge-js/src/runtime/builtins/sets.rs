use super::*;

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
    let store = Value::array(Vec::new());
    for v in elements { store_set_add(&store, v); }
    obj.as_object().borrow_mut().set("__store", store.clone());
    let s = store.clone();
    // `add` returns the set, so `s.add(1).add(2)` chains.
    let ret = obj.clone();
    obj.as_object().borrow_mut().set("add", Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
        if let Some(v)=a.first().cloned() { store_set_add(&s, v); }
        Ok(ret.clone())
    })))));
    let s = store.clone();
    obj.as_object().borrow_mut().set("has", Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
        let v = a.first().cloned().unwrap_or(Value::Undefined);
        Ok(Value::Bool(store_set_has(&s, &v)))
    })))));
    let s = store.clone();
    obj.as_object().borrow_mut().set("delete", Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
        let v = a.first().cloned().unwrap_or(Value::Undefined);
        Ok(Value::Bool(store_set_delete(&s, &v)))
    })))));
    let s = store.clone();
    obj.as_object().borrow_mut().set("values", Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,_a| {
        Ok(Value::array(s.as_object().borrow().elements.clone()))
    })))));
    let s = store.clone();
    obj.as_object().borrow_mut().set("keys", Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,_a| {
        Ok(Value::array(s.as_object().borrow().elements.clone()))
    })))));
    let s = store.clone();
    obj.as_object().borrow_mut().set("entries", Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,_a| {
        let out: Vec<Value> = s.as_object().borrow().elements.iter().map(|v| Value::array(vec![v.clone(), v.clone()])).collect();
        Ok(Value::array(out))
    })))));
    let s = store.clone();
    let obj_fe = obj.clone();
    obj.as_object().borrow_mut().set("forEach", Value::Function(Rc::new(Function::Native(Box::new(move |it,_t,a| {
        let cb = a.first().cloned().unwrap_or(Value::Undefined);
        let this_arg = a.get(1).cloned().unwrap_or(Value::Undefined);
        for v in s.as_object().borrow().elements.clone() {
            it.invoke(this_arg.clone(), cb.clone(), vec![v.clone(), v.clone(), obj_fe.clone()])?;
        }
        Ok(Value::Undefined)
    })))));
    // ES2024 set methods.
    let s = store.clone();
    obj.as_object().borrow_mut().set("union", Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
        let mut out = s.as_object().borrow().elements.clone();
        out.extend(Self::set_elements(a.first().unwrap_or(&Value::Undefined)));
        Ok(Self::set_new(out))
    })))));
    let s = store.clone();
    obj.as_object().borrow_mut().set("intersection", Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
        let other = Self::set_elements(a.first().unwrap_or(&Value::Undefined));
        let out: Vec<Value> = s.as_object().borrow().elements.iter().filter(|v| other.iter().any(|x| crate::runtime::value_eq(x, v))).cloned().collect();
        Ok(Self::set_new(out))
    })))));
    let s = store.clone();
    obj.as_object().borrow_mut().set("difference", Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
        let other = Self::set_elements(a.first().unwrap_or(&Value::Undefined));
        let out: Vec<Value> = s.as_object().borrow().elements.iter().filter(|v| !other.iter().any(|x| crate::runtime::value_eq(x, v))).cloned().collect();
        Ok(Self::set_new(out))
    })))));
    let s = store.clone();
    obj.as_object().borrow_mut().set("symmetricDifference", Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
        let other = Self::set_elements(a.first().unwrap_or(&Value::Undefined));
        let this = s.as_object().borrow().elements.clone();
        let mut out: Vec<Value> = this.iter().filter(|v| !other.iter().any(|x| crate::runtime::value_eq(x, v))).cloned().collect();
        out.extend(other.iter().filter(|v| !this.iter().any(|x| crate::runtime::value_eq(x, v))).cloned());
        Ok(Self::set_new(out))
    })))));
    let s = store.clone();
    obj.as_object().borrow_mut().set("isSubsetOf", Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
        let other = Self::set_elements(a.first().unwrap_or(&Value::Undefined));
        Ok(Value::Bool(s.as_object().borrow().elements.iter().all(|v| other.iter().any(|x| crate::runtime::value_eq(x, v)))))
    })))));
    let s = store.clone();
    obj.as_object().borrow_mut().set("isSupersetOf", Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
        let other = Self::set_elements(a.first().unwrap_or(&Value::Undefined));
        let this = s.as_object().borrow().elements.clone();
        Ok(Value::Bool(other.iter().all(|v| this.iter().any(|x| crate::runtime::value_eq(x, v)))))
    })))));
    let s = store.clone();
    obj.as_object().borrow_mut().set("isDisjointFrom", Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
        let other = Self::set_elements(a.first().unwrap_or(&Value::Undefined));
        Ok(Value::Bool(!s.as_object().borrow().elements.iter().any(|v| other.iter().any(|x| crate::runtime::value_eq(x, v)))))
    })))));
    let s = store.clone();
    obj.as_object().borrow_mut().set_accessor("size", live_size(move || store_set_size(&s)));
    obj
}
}
