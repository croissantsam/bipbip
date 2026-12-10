use super::*;

impl<'a> Interpreter<'a> {
    /// `Function` member access: prototype/bind/apply, symbol registry,
    /// statics shared by the built-in constructors, and Promise combinators.
    pub(crate) fn member_function(&mut self, o: &Value, key: &str) -> Result<Value> {
        match o {
            // `Function.prototype.length`/`name`: Underscore's `restArguments`
            // reads `func.length` to decide where the rest array starts, so a
            // missing length makes every rest-argument helper pass no arguments
            // (Backbone's `_.pick(options, viewOptions)` then loses `model`).
            Value::Function(f) if key == "length" => {
                let n = match &**f {
                    Function::User { params, .. } => params.len(),
                    Function::Bytecode { params, .. } => *params as usize,
                    Function::Native(_) => 0,
                    Function::Bound { target, args, .. } => {
                        let inner = match target {
                            Value::Function(t) => match &**t {
                                Function::User { params, .. } => params.len(),
                                _ => 0,
                            },
                            _ => 0,
                        };
                        inner.saturating_sub(args.len())
                    }
                };
                Ok(Value::Number(n as f64))
            }
            Value::Function(f) if key == "name" => {
                let name = match &**f {
                    Function::User { name, .. } => name.as_ref().map(|s| s.to_string()).unwrap_or_default(),
                    Function::Bytecode { name, .. } => {
                        name.as_ref().map(|s| s.to_string()).unwrap_or_default()
                    }
                    Function::Native(_) => String::new(),
                    Function::Bound { target, .. } => match target {
                        Value::Function(t) => match &**t {
                            Function::User { name, .. } => format!(
                                "bound {}",
                                name.as_ref().map(|s| s.to_string()).unwrap_or_default()
                            ),
                            _ => "bound ".to_string(),
                        },
                        _ => "bound ".to_string(),
                    },
                };
                Ok(Value::string(name))
            }
            Value::Function(f) if key == "prototype" => {
                Ok(fn_proto_get_or_create(&f))
            }
            Value::Function(_) if key == "from" => {
                // Array.from(iterable)
                Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
                    let src = a.first().cloned().unwrap_or(Value::Undefined);
                    if let Value::String(s) = &src {
                        return Ok(Value::array(
                            s.chars().map(|c| Value::string(c.to_string())).collect(),
                        ));
                    }
                    if let Value::Object(o) = &src {
                        let o = o.borrow();
                        if o.is_array { return Ok(Value::array(o.elements.clone())); }
                        if let Some(Value::String(st)) = o.boxed.clone() {
                            return Ok(Value::array(
                                st.chars().map(|c| Value::string(c.to_string())).collect(),
                            ));
                        }
                        if !o.elements.is_empty() { return Ok(Value::array(o.elements.clone())); }
                    }
                    Ok(Value::array(Vec::new()))
                })))))
            }
            Value::Function(f) if key == "bind" => {
                let f = f.clone();
                return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                    move |_it, _t, args| {
                        let bound_this = args.first().cloned().unwrap_or(Value::Undefined);
                        let bound_args: Vec<Value> = args.iter().skip(1).cloned().collect();
                        Ok(Value::Function(crate::runtime::gc::function(Function::Bound {
                            target: Value::Function(f.clone()),
                            this: bound_this,
                            args: bound_args,
                        })))
                    },
                )))));
            }
            Value::Function(_) if key == "fromCharCode" || key == "fromCodePoint" => {
                let point = key == "fromCodePoint";
                Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, _t, a| {
                    let s: String = a.iter().map(|v| {
                        let n = v.to_number() as u32;
                        char::from_u32(n).unwrap_or('\u{fffd}')
                    }).collect();
                    let _ = point;
                    Ok(Value::string(s))
                })))))
            }
            Value::Function(f) if key == "call" || key == "apply" => {
                let f = f.clone();
                let is_apply = key == "apply";
                Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                    move |it, _t, args| {
                        let this = args.first().cloned().unwrap_or(Value::Undefined);
                        let rest: Vec<Value> = if is_apply {
                            match args.get(1) {
                                Some(Value::Object(o)) if o.borrow().is_array => o.borrow().elements.clone(),
                                _ => Vec::new(),
                            }
                        } else {
                            args.iter().skip(1).cloned().collect()
                        };
                        it.invoke(this, Value::Function(f.clone()), rest)
                    },
                )))))
            }
            Value::Function(_) if key == "resolve" || key == "reject" => {
                // Promise.resolve / Promise.reject statics.
                let reject = key == "reject";
                Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                    move |it, _t, args| {
                        let p = it.new_promise();
                        let v = args.first().cloned().unwrap_or(Value::Undefined);
                        if reject {
                            it.reject_promise(p.clone(), v)?;
                        } else {
                            it.resolve_promise(p.clone(), v)?;
                        }
                        Ok(Value::Promise(p))
                    },
                )))))
            }
            Value::Function(_) if key == "getOwnPropertyNames" || key == "keys" || key == "values" || key == "getOwnPropertySymbols" => {
                let mode = key.to_string();
                Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                    move |_it, _t, args| {
                        let src = args.first().cloned().unwrap_or(Value::Undefined);
                        if mode == "values" {
                            Ok(Value::array(object_values(&src)))
                        } else if mode == "getOwnPropertySymbols" {
                            Ok(Value::array(object_symbols(&src)))
                        } else {
                            Ok(Value::array(object_keys(&src)))
                        }
                    },
                )))))
            }
            Value::Function(_) if key == "race" || key == "all" || key == "allSettled" || key == "any" => {
                // Promise.race / Promise.all / Promise.allSettled / Promise.any statics.
                let is_all = key == "all";
                let is_all_settled = key == "allSettled";
                let is_any = key == "any";
                Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                    move |it, _t, args| {
                        let p = it.new_promise();
                        let items: Vec<Value> = match args.first() {
                            Some(Value::Object(o)) if o.borrow().is_array => o.borrow().elements.clone(),
                            _ => Vec::new(),
                        };
                        if is_all {
                            let results = Rc::new(RefCell::new(vec![Value::Undefined; items.len()]));
                            let remaining = Rc::new(RefCell::new(items.len()));
                            if items.is_empty() {
                                it.resolve_promise(p.clone(), Value::array(Vec::new()))?;
                            }
                            for (i, v) in items.into_iter().enumerate() {
                                if let Value::Promise(inner) = v {
                                    let p_ok = p.clone();
                                    let r_ok = results.clone();
                                    let rem_ok = remaining.clone();
                                    let on_ok = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                                        move |it2, _t2, a2| {
                                            let v = a2.first().cloned().unwrap_or(Value::Undefined);
                                            r_ok.borrow_mut()[i] = v;
                                            let mut rem = rem_ok.borrow_mut();
                                            *rem -= 1;
                                            if *rem == 0 {
                                                it2.resolve_promise(p_ok.clone(), Value::array(r_ok.borrow().clone()))?;
                                            }
                                            Ok(Value::Undefined)
                                        },
                                    ))));
                                    let p_err = p.clone();
                                    let on_err = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                                        move |it2, _t2, a2| {
                                            let v = a2.first().cloned().unwrap_or(Value::Undefined);
                                            it2.reject_promise(p_err.clone(), v).map(|_| Value::Undefined)
                                        },
                                    ))));
                                    it.attach_reaction(inner, on_ok, on_err);
                                } else {
                                    results.borrow_mut()[i] = v;
                                    let mut rem = remaining.borrow_mut();
                                    *rem -= 1;
                                    if *rem == 0 {
                                        it.resolve_promise(p.clone(), Value::array(results.borrow().clone()))?;
                                    }
                                }
                            }
                        } else if is_all_settled {
                            let results = Rc::new(RefCell::new(vec![Value::Undefined; items.len()]));
                            let remaining = Rc::new(RefCell::new(items.len()));
                            if items.is_empty() {
                                it.resolve_promise(p.clone(), Value::array(Vec::new()))?;
                            }
                            for (i, v) in items.into_iter().enumerate() {
                                let idx = i;
                                if let Value::Promise(inner) = v {
                                    let p_ok = p.clone();
                                    let r_ok = results.clone();
                                    let rem_ok = remaining.clone();
                                    let on_ok = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                                        move |it2, _t2, a2| {
                                            let val = a2.first().cloned().unwrap_or(Value::Undefined);
                                            let obj = Value::object();
                                            if let Value::Object(o) = &obj {
                                                o.borrow_mut().set("status", Value::string("fulfilled"));
                                                o.borrow_mut().set("value", val);
                                            }
                                            r_ok.borrow_mut()[idx] = obj;
                                            let mut rem = rem_ok.borrow_mut();
                                            *rem -= 1;
                                            if *rem == 0 {
                                                it2.resolve_promise(p_ok.clone(), Value::array(r_ok.borrow().clone()))?;
                                            }
                                            Ok(Value::Undefined)
                                        },
                                    ))));
                                    let p_err = p.clone();
                                    let r_ok_err = results.clone();
                                    let rem_ok_err = remaining.clone();
                                    let p_ok_err = p.clone();
                                    let on_err = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                                        move |it2, _t2, a2| {
                                            let val = a2.first().cloned().unwrap_or(Value::Undefined);
                                            let obj = Value::object();
                                            if let Value::Object(o) = &obj {
                                                o.borrow_mut().set("status", Value::string("rejected"));
                                                o.borrow_mut().set("reason", val);
                                            }
                                            r_ok_err.borrow_mut()[idx] = obj;
                                            let mut rem = rem_ok_err.borrow_mut();
                                            *rem -= 1;
                                            if *rem == 0 {
                                                it2.resolve_promise(p_ok_err.clone(), Value::array(r_ok_err.borrow().clone()))?;
                                            }
                                            Ok(Value::Undefined)
                                        },
                                    ))));
                                    it.attach_reaction(inner, on_ok, on_err);
                                } else {
                                    let obj = Value::object();
                                    if let Value::Object(o) = &obj {
                                        o.borrow_mut().set("status", Value::string("fulfilled"));
                                        o.borrow_mut().set("value", v);
                                    }
                                    results.borrow_mut()[idx] = obj;
                                    let mut rem = remaining.borrow_mut();
                                    *rem -= 1;
                                    if *rem == 0 {
                                        it.resolve_promise(p.clone(), Value::array(results.borrow().clone()))?;
                                    }
                                }
                            }
                        } else if is_any {
                            let remaining = Rc::new(RefCell::new(items.len()));
                            let settled = Rc::new(RefCell::new(false));
                            let first_rejection = Rc::new(RefCell::new(Value::Undefined));
                            if items.is_empty() {
                                it.reject_promise(p.clone(), Value::string("All promises were rejected")).map(|_| ());
                            }
                            for v in items {
                                if let Value::Promise(inner) = v {
                                    let p_ok = p.clone();
                                    let rem_ok = remaining.clone();
                                    let set_ok = settled.clone();
                                    let first_rej = first_rejection.clone();
                                    let on_ok = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                                        move |it2, _t2, a2| {
                                            let mut s = set_ok.borrow_mut();
                                if !*s {
                                                *s = true;
                                                let val = a2.first().cloned().unwrap_or(Value::Undefined);
                                            let _ = it2.resolve_promise(p_ok.clone(), val);
                                            }
                                            Ok(Value::Undefined)
                                        },
                                    ))));
                                    let p_err = p.clone();
                                    let rem_err = remaining.clone();
                                    let set_err = settled.clone();
                                    let first_rej2 = first_rejection.clone();
                                    let on_err = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                                        move |it2, _t2, a2| {
                                            let val = a2.first().cloned().unwrap_or(Value::Undefined);
                                            let mut s = set_err.borrow_mut();
                                            if !*s {
                                                *first_rej2.borrow_mut() = val;
                                            }
                                            let mut rem = rem_err.borrow_mut();
                                            *rem -= 1;
                                            if *rem == 0 {
                                                let mut s2 = set_err.borrow_mut();
                                                if !*s2 {
                                                    let _ = it2.reject_promise(p_err.clone(), first_rej2.borrow().clone());
                                                }
                                            }
                                            Ok(Value::Undefined)
                                        },
                                    ))));
                                    it.attach_reaction(inner, on_ok, on_err);
                                } else {
                                    let mut s = settled.borrow_mut();
                                    if !*s {
                                        *s = true;
                                        let _ = it.resolve_promise(p.clone(), v);
                                    }
                                }
                            }
                        } else {
                            for v in items {
                                if let Value::Promise(inner) = v {
                                    let p_ok = p.clone();
                                    let on_ok = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                                        move |it2, _t2, a2| {
                                            let v = a2.first().cloned().unwrap_or(Value::Undefined);
                                            it2.resolve_promise(p_ok.clone(), v).map(|_| Value::Undefined)
                                        },
                                    ))));
                                    let p_err = p.clone();
                                    let on_err = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                                        move |it2, _t2, a2| {
                                            let v = a2.first().cloned().unwrap_or(Value::Undefined);
                                            it2.reject_promise(p_err.clone(), v).map(|_| Value::Undefined)
                                        },
                                    ))));
                                    it.attach_reaction(inner, on_ok, on_err);
                                } else {
                                    it.resolve_promise(p.clone(), v)?;
                                    break;
                                }
                            }
                        }
                        Ok(Value::Promise(p))
                    },
                )))))
            }
            _ => Ok(Value::Undefined),
        }
    }
}
