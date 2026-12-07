use super::*;

/// `Object.prototype.toString`'s tag, read from the receiver rather than from
/// the object the method was looked up on: `Object.prototype.toString.call(x)`
/// is `[object Number]` for a wrapper, `[object Array]`, `[object Date]`, or
/// the primitive's kind when `this` was not boxed.
fn object_tag(this: &Value) -> String {
    let class = match this {
        Value::Object(o) => o.borrow().class.clone(),
        Value::Undefined => "Undefined".to_string(),
        Value::Null => "Null".to_string(),
        Value::Bool(_) => "Boolean".to_string(),
        Value::Number(_) => "Number".to_string(),
        Value::String(_) => "String".to_string(),
        Value::Symbol(..) => "Symbol".to_string(),
        Value::Function(_) => "Function".to_string(),
        Value::Promise(_) => "Promise".to_string(),
    };
    format!("[object {class}]")
}

impl<'a> Interpreter<'a> {
    /// `Array.prototype.join` (and `toString`, which the spec defines as
    /// `join()`): every element goes through `ToString`, so an element object
    /// answers with its own `toString` (`[new Date(0)].join()` is the date
    /// string, not `[object Object]`). The elements are copied out first: user
    /// code in a `toString` may mutate the array.
    fn array_join(&mut self, arr: &Rc<RefCell<Object>>, sep: &Value) -> Result<Value> {
        // JS defaults a missing *or* `undefined` separator to a comma.
        let sep = match sep {
            Value::Undefined => ",".to_string(),
            other => self.to_primitive(other, true)?.to_string(),
        };
        let elems = arr.borrow().elements.clone();
        let mut parts = Vec::with_capacity(elems.len());
        for v in elems {
            match v {
                Value::Undefined | Value::Null => parts.push(String::new()),
                other => parts.push(self.to_primitive(&other, true)?.to_string()),
            }
        }
        Ok(Value::string(parts.join(&sep)))
    }

    /// `Object` member access: arrays, DOM wrappers, promise/map/set helpers,
    /// own and inherited properties, accessors and the inline cache.
    pub(crate) fn member_object(&mut self, o: &Value, key: &str) -> Result<Value> {
        let Value::Object(obj) = o else { return Ok(Value::Undefined) };
            let obj_ref = obj.borrow();
            if key == "forEach" && obj_ref.get(key).is_none() && obj_ref.get("__nodeId").is_none() {
                let src = obj.clone();
                drop(obj_ref);
                return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                    move |it, _t, a| {
                        let cb = a.first().cloned().unwrap_or(Value::Undefined);
                        // An array keeps its items in `elements`; an array-like
                        // (a DOM collection) exposes them as indexed properties.
                        // Copy them out before calling user code, which may
                        // mutate the collection.
                        let items: Vec<Value> = {
                            let s = src.borrow();
                            if s.is_array {
                                s.elements.clone()
                            } else {
                                let n = s.get("length").map(|v| v.to_number() as usize).unwrap_or(0);
                                (0..n).map(|i| s.get(&i.to_string()).cloned().unwrap_or(Value::Undefined)).collect()
                            }
                        };
                        let receiver = Value::Object(src.clone());
                        for (i, v) in items.into_iter().enumerate() {
                            it.invoke(Value::Undefined, cb.clone(), vec![v, Value::Number(i as f64), receiver.clone()])?;
                        }
                        Ok(Value::Undefined)
                    },
                )))));
            }
            if key == "toString" && obj_ref.get(key).is_none() {
                // Arrays and regex literals carry no own method: serve the
                // JS `Array.prototype.toString` / `RegExp.prototype.toString`.
                if obj_ref.is_array {
                    let src = obj.clone();
                    drop(obj_ref);
                    return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                        move |it, _t, _a| it.array_join(&src, &Value::string(",")),
                    )))));
                }
                if matches!(obj_ref.get("__isRegExp"), Some(Value::Bool(true))) {
                    let src = obj.clone();
                    drop(obj_ref);
                    return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                        move |_i, _t, _a| {
                            let o = src.borrow();
                            let source = o.get("source").map(|v| v.to_string()).unwrap_or_default();
                            let flags = o.get("flags").map(|v| v.to_string()).unwrap_or_default();
                            Ok(Value::string(format!("/{source}/{flags}")))
                        },
                    )))));
                }
                // `Date.prototype` defines a real `toString`; the generic
                // `[object Class]` answer must not shadow it.
                if !self.chain_defines(obj, "toString") {
                    drop(obj_ref);
                    return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                        |_i, this, _a| Ok(Value::string(object_tag(&this))),
                    )))));
                }
            }
            if key == "hasOwnProperty" && obj_ref.get(key).is_none() && obj_ref.get_accessor(key).is_none() {
                let src = obj.clone();
                drop(obj_ref);
                return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                    move |it, this, a| {
                        let first = a.first().cloned().unwrap_or(Value::Undefined);
                        let k = it.property_key(&first)?;
                        // hasOwnProperty uses its `this` (so
                        // Object.prototype.hasOwnProperty.call(o, k) checks o,
                        // not Object.prototype); fall back to the receiver it
                        // was accessed on when this isn't an object.
                        let target = if matches!(this, Value::Object(_)) { this } else { Value::Object(src.clone()) };
                        if let Value::Object(o) = &target {
                            let b = o.borrow();
                            Ok(Value::Bool(b.get(&k).is_some() || b.get_accessor(&k).is_some()))
                        } else {
                            Ok(Value::Bool(false))
                        }
                    },
                )))));
            }
            if key == "propertyIsEnumerable" && obj_ref.get(key).is_none() && obj_ref.get_accessor(key).is_none() {
                let src = obj.clone();
                drop(obj_ref);
                return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                    move |it, this, a| {
                        let first = a.first().cloned().unwrap_or(Value::Undefined);
                        let k = it.property_key(&first)?;
                        let target = if matches!(this, Value::Object(_)) { this } else { Value::Object(src.clone()) };
                        if let Value::Object(o) = &target {
                            let b = o.borrow();
                            Ok(Value::Bool(b.get(&k).is_some() || b.get_accessor(&k).is_some()))
                        } else {
                            Ok(Value::Bool(false))
                        }
                    },
                )))));
            }
            // End the first borrow before re-borrowing: the getter
            // invocation below drops `obj_ref` and calls user code, which
            // may re-enter and `borrow_mut` this same object (e.g.
            // `Object.defineProperty` inside a getter). Holding the first
            // borrow across that call would panic.
            drop(obj_ref);
            let obj_ref = obj.borrow();
            let is_regexp = matches!(obj_ref.get("__isRegExp"), Some(Value::Bool(true)));
            if is_regexp && key == "test" {
                let src = obj_ref.get("source").map(|v| v.to_string()).unwrap_or_default();
                drop(obj_ref);
                return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                    move |_i, _t, a| {
                        let text = a.first().map(|v| v.to_string()).unwrap_or_default();
                        Ok(Value::Bool(crate::regex::test(&src, &text)))
                    },
                )))));
            }
            if obj_ref.is_array {
                if key == "length" {
                    return Ok(Value::Number(obj_ref.elements.len() as f64));
                }
                if let Ok(idx) = key.parse::<usize>() {
                    return Ok(obj_ref.elements.get(idx).cloned().unwrap_or(Value::Undefined));
                }
                let arr = obj.clone();
                match key {
                    "push" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |_it, _t, args| {
                                let mut a = arr.borrow_mut();
                                for v in args {
                                    a.elements.push(v);
                                }
                                Ok(Value::Number(a.elements.len() as f64))
                            },
                        )))));
                    }
                    "join" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |it, _t, args| {
                                let sep = args.first().cloned().unwrap_or(Value::string(","));
                                it.array_join(&arr, &sep)
                            },
                        )))));
                    }
                    "pop" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |_it, _t, _args| {
                                let mut a = arr.borrow_mut();
                                Ok(a.elements.pop().unwrap_or(Value::Undefined))
                            },
                        )))));
                    }
                    "shift" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |_it, _t, _args| {
                                let mut a = arr.borrow_mut();
                                if a.elements.is_empty() {
                                    Ok(Value::Undefined)
                                } else {
                                    Ok(a.elements.remove(0))
                                }
                            },
                        )))));
                    }
                    "indexOf" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |_it, _t, args| {
                                let needle = args.first().cloned().unwrap_or(Value::Undefined);
                                let a = arr.borrow();
                                let idx = a.elements.iter().position(|v| v.strict_eq(&needle));
                                Ok(Value::Number(idx.map(|i| i as f64).unwrap_or(-1.0)))
                            },
                        )))));
                    }
                    "forEach" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |it, _t, args| {
                                let cb = args.first().cloned().unwrap_or(Value::Undefined);
                                let items = arr.borrow().elements.clone();
                                for (i, v) in items.into_iter().enumerate() {
                                    let _ = it.invoke(Value::Undefined, cb.clone(), vec![v, Value::Number(i as f64), Value::Object(arr.clone())]);
                                }
                                Ok(Value::Undefined)
                            },
                        )))));
                    }
                    "map" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |it, _t, args| {
                                let cb = args.first().cloned().unwrap_or(Value::Undefined);
                                let items = arr.borrow().elements.clone();
                                let mut out = Vec::new();
                                for (i, v) in items.into_iter().enumerate() {
                                    out.push(it.invoke(Value::Undefined, cb.clone(), vec![v, Value::Number(i as f64), Value::Object(arr.clone())])?);
                                }
                                Ok(Value::array(out))
                            },
                        )))));
                    }
                    "fill" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |_it, _t, args| {
                                let mut a = arr.borrow_mut();
                                let v = args.first().cloned().unwrap_or(Value::Undefined);
                                let len = a.elements.len() as i64;
                                let mut start = args.get(1).map(|v| v.to_number() as i64).unwrap_or(0);
                                if start < 0 { start = (len + start).max(0); } else { start = start.min(len); }
                                let mut end = args.get(2).map(|v| v.to_number() as i64).unwrap_or(len);
                                if end < 0 { end = (len + end).max(0); } else { end = end.min(len); }
                                for i in start..end {
                                    if let Some(el) = a.elements.get_mut(i as usize) { *el = v.clone(); }
                                }
                                Ok(Value::Object(arr.clone()))
                            },
                        )))));
                    }
                    "filter" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |it, _t, args| {
                                let cb = args.first().cloned().unwrap_or(Value::Undefined);
                                let items = arr.borrow().elements.clone();
                                let mut out = Vec::new();
                                for (i, v) in items.into_iter().enumerate() {
                                    let keep = it.invoke(Value::Undefined, cb.clone(), vec![v.clone(), Value::Number(i as f64), Value::Object(arr.clone())])?;
                                    if keep.is_truthy() { out.push(v); }
                                }
                                Ok(Value::array(out))
                            },
                        )))));
                    }
                    "slice" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |_it, _t, args| {
                                let a = arr.borrow();
                                let len = a.elements.len() as i64;
                                let start = args.first().map(|v| v.to_number() as i64).unwrap_or(0).max(0);
                                let end = args.get(1).map(|v| v.to_number() as i64).unwrap_or(len).min(len);
                                let s = (start as usize).min(a.elements.len());
                                let e = (end as usize).min(a.elements.len());
                                Ok(Value::array(a.elements[s..e].to_vec()))
                            },
                        )))));
                    }
                    "unshift" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |_it, _t, args| {
                                let mut a = arr.borrow_mut();
                                let mut new = args.clone();
                                new.extend(a.elements.iter().cloned());
                                a.elements = new;
                                Ok(Value::Number(a.elements.len() as f64))
                            },
                        )))));
                    }
                    "reverse" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |_it, _t, _args| {
                                let mut a = arr.borrow_mut();
                                a.elements.reverse();
                                Ok(Value::Object(arr.clone()))
                            },
                        )))));
                    }
                    "sort" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |it, _t, args| {
                                let cmp = args.first().cloned().unwrap_or(Value::Undefined);
                                let mut items = { arr.borrow().elements.clone() };
                                for i in 0..items.len() {
                                    for j in (i + 1)..items.len() {
                                        let ord = if matches!(cmp, Value::Undefined) {
                                            // The default comparator compares `ToString` of
                                            // the elements, not the engine's generic string.
                                            let a = it.to_primitive(&items[i], true)?.to_string();
                                            let b = it.to_primitive(&items[j], true)?.to_string();
                                            a.cmp(&b) as i8
                                        } else {
                                            let r = it.invoke(Value::Undefined, cmp.clone(), vec![items[i].clone(), items[j].clone()])?;
                                            if r.to_number() > 0.0 { 1 } else if r.to_number() < 0.0 { -1 } else { 0 }
                                        };
                                        if ord > 0 { items.swap(i, j); }
                                    }
                                }
                                arr.borrow_mut().elements = items;
                                Ok(Value::Object(arr.clone()))
                            },
                        )))));
                    }
                    "splice" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |_it, _t, args| {
                                let mut a = arr.borrow_mut();
                                let len = a.elements.len() as i64;
                                let mut start = args.first().map(|v| v.to_number() as i64).unwrap_or(0);
                                if start < 0 { start = (len + start).max(0); } else { start = start.min(len); }
                                let del = args.get(1).map(|v| v.to_number() as i64).unwrap_or(len - start).max(0);
                                let end = (start + del).min(len) as usize;
                                let removed: Vec<Value> = a.elements[start as usize..end].to_vec();
                                let insert = if args.len() > 2 { args[2..].to_vec() } else { Vec::new() };
                                a.elements.splice(start as usize..end, insert);
                                Ok(Value::array(removed))
                            },
                        )))));
                    }
                    "flat" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |it, _t, args| {
                                let depth = args.first().map(|v| v.to_number() as usize).unwrap_or(1);
                                let items = arr.borrow().elements.clone();
                                let mut out = Vec::new();
                                flat_helper(&items, depth, &mut out);
                                Ok(Value::array(out))
                            },
                        )))));
                    }
                    "flatMap" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |it, _t, args| {
                                let cb = args.first().cloned().unwrap_or(Value::Undefined);
                                let items = arr.borrow().elements.clone();
                                let mut out = Vec::new();
                                for (i, v) in items.into_iter().enumerate() {
                                    let r = it.invoke(Value::Undefined, cb.clone(), vec![v, Value::Number(i as f64), Value::Object(arr.clone())])?;
                                    if let Value::Object(o) = &r { if o.borrow().is_array { out.extend(o.borrow().elements.clone()); continue; } }
                                    out.push(r);
                                }
                                Ok(Value::array(out))
                            },
                        )))));
                    }
                    "find" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |it, _t, args| {
                                let cb = args.first().cloned().unwrap_or(Value::Undefined);
                                let items = arr.borrow().elements.clone();
                                for (i, v) in items.into_iter().enumerate() {
                                    if it.invoke(Value::Undefined, cb.clone(), vec![v.clone(), Value::Number(i as f64), Value::Object(arr.clone())])?.is_truthy() { return Ok(v); }
                                }
                                Ok(Value::Undefined)
                            },
                        )))));
                    }
                    "findIndex" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |it, _t, args| {
                                let cb = args.first().cloned().unwrap_or(Value::Undefined);
                                let items = arr.borrow().elements.clone();
                                for (i, v) in items.into_iter().enumerate() {
                                    if it.invoke(Value::Undefined, cb.clone(), vec![v.clone(), Value::Number(i as f64), Value::Object(arr.clone())])?.is_truthy() { return Ok(Value::Number(i as f64)); }
                                }
                                Ok(Value::Number(-1.0))
                            },
                        )))));
                    }
                    "at" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |_it, _t, args| {
                                let idx = args.first().map(|v| v.to_number() as i64).unwrap_or(0);
                                let items = arr.borrow().elements.clone();
                                let len = items.len() as i64;
                                let i = if idx < 0 { len + idx } else { idx };
                                if i < 0 || i >= len {
                                    return Ok(Value::Undefined);
                                }
                                Ok(items[i as usize].clone())
                            },
                        )))));
                    }
                    "findLast" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |it, _t, args| {
                                let cb = args.first().cloned().unwrap_or(Value::Undefined);
                                let items = arr.borrow().elements.clone();
                                for (i, v) in items.into_iter().enumerate().rev() {
                                    if it.invoke(Value::Undefined, cb.clone(), vec![v.clone(), Value::Number(i as f64), Value::Object(arr.clone())])?.is_truthy() { return Ok(v); }
                                }
                                Ok(Value::Undefined)
                            },
                        )))));
                    }
                    "findLastIndex" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |it, _t, args| {
                                let cb = args.first().cloned().unwrap_or(Value::Undefined);
                                let items = arr.borrow().elements.clone();
                                for (i, v) in items.into_iter().enumerate().rev() {
                                    if it.invoke(Value::Undefined, cb.clone(), vec![v, Value::Number(i as f64), Value::Object(arr.clone())])?.is_truthy() { return Ok(Value::Number(i as f64)); }
                                }
                                Ok(Value::Number(-1.0))
                            },
                        )))));
                    }
                    "toReversed" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |_it, _t, _args| {
                                let mut out = arr.borrow().elements.clone();
                                out.reverse();
                                Ok(Value::array(out))
                            },
                        )))));
                    }
                    "with" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |_it, _t, args| {
                                let idx = args.first().map(|v| v.to_number() as i64).unwrap_or(0);
                                let value = args.get(1).cloned().unwrap_or(Value::Undefined);
                                let mut out = arr.borrow().elements.clone();
                                let len = out.len() as i64;
                                let i = if idx < 0 { len + idx } else { idx };
                                if i < 0 || i >= len {
                                    return Err(Error::new("RangeError: invalid index"));
                                }
                                out[i as usize] = value;
                                Ok(Value::array(out))
                            },
                        )))));
                    }
                    "toSorted" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |it, _t, args| {
                                let mut out = arr.borrow().elements.clone();
                                let cmp = args.first().cloned();
                                out.sort_by(|a, b| {
                                    if let Some(Value::Function(f)) = &cmp {
                                        // call comparator
                                        // can't easily call here without interp; fallback to default
                                        let _ = f;
                                    }
                                    // default comparison
                                    let na = a.to_number();
                                    let nb = b.to_number();
                                    if a.to_string() == b.to_string() && (na.is_nan() || nb.is_nan()) {
                                        // fallback string
                                        a.to_string().cmp(&b.to_string())
                                    } else if na < nb {
                                        std::cmp::Ordering::Less
                                    } else if na > nb {
                                        std::cmp::Ordering::Greater
                                    } else {
                                        a.to_string().cmp(&b.to_string())
                                    }
                                });
                                Ok(Value::array(out))
                            },
                        )))));
                    }
                    "some" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |it, _t, args| {
                                let cb = args.first().cloned().unwrap_or(Value::Undefined);
                                let items = arr.borrow().elements.clone();
                                for (i, v) in items.into_iter().enumerate() {
                                    if it.invoke(Value::Undefined, cb.clone(), vec![v, Value::Number(i as f64), Value::Object(arr.clone())])?.is_truthy() { return Ok(Value::Bool(true)); }
                                }
                                Ok(Value::Bool(false))
                            },
                        )))));
                    }
                    "every" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |it, _t, args| {
                                let cb = args.first().cloned().unwrap_or(Value::Undefined);
                                let items = arr.borrow().elements.clone();
                                for (i, v) in items.into_iter().enumerate() {
                                    if !it.invoke(Value::Undefined, cb.clone(), vec![v, Value::Number(i as f64), Value::Object(arr.clone())])?.is_truthy() { return Ok(Value::Bool(false)); }
                                }
                                Ok(Value::Bool(true))
                            },
                        )))));
                    }
                    "sort" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |_it, _t, _args| {
                                let mut items = arr.borrow().elements.clone();
                                items.sort_by(|a, b| {
                                    let an = a.to_number(); let bn = b.to_number();
                                    if an.is_nan() && bn.is_nan() { return std::cmp::Ordering::Equal; }
                                    an.partial_cmp(&bn).unwrap_or(std::cmp::Ordering::Equal)
                                });
                                arr.borrow_mut().elements = items;
                                Ok(Value::Object(arr.clone()))
                            },
                        )))));
                    }
                    "reduce" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |it, _t, args| {
                                let cb = args.first().cloned().unwrap_or(Value::Undefined);
                                let items = arr.borrow().elements.clone();
                                let mut acc = args.get(1).cloned().unwrap_or(Value::Undefined);
                                let mut start = 0;
                                if args.get(1).is_none() && !items.is_empty() { acc = items[0].clone(); start = 1; }
                                for (i, v) in items.into_iter().enumerate().skip(start) {
                                    acc = it.invoke(Value::Undefined, cb.clone(), vec![acc, v, Value::Number(i as f64), Value::Object(arr.clone())])?;
                                }
                                Ok(acc)
                            },
                        )))));
                    }
                    "concat" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |_it, _t, args| {
                                let mut out = arr.borrow().elements.clone();
                                for a in &args {
                                    if let Value::Object(o) = a { if o.borrow().is_array { out.extend(o.borrow().elements.clone()); continue; } }
                                    out.push(a.clone());
                                }
                                Ok(Value::array(out))
                            },
                        )))));
                    }
                    "includes" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |_it, _t, args| {
                                let needle = args.first().cloned().unwrap_or(Value::Undefined);
                                let a = arr.borrow();
                                Ok(Value::Bool(a.elements.iter().any(|v| v.strict_eq(&needle))))
                            },
                        )))));
                    }
                    _ => {}
                }
            }
            let is_window = obj_ref.get("__isWindow").map(|v| matches!(v, Value::Bool(true))).unwrap_or(false);
            if is_window {
                if let Some(v) = self.global.borrow().get(key) {
                    drop(obj_ref);
                    return Ok(v);
                }
            }
            let uid = obj_ref.uid;
            let version = obj_ref.version;
            // Fast path: monomorphic inline cache hit. The uid identifies the
            // object (a recycled address would alias a dead one); the version
            // guards host writes, which mutate the object without going through
            // `set_member`.
            if let Some((p, k, ver, v)) = &self.ic {
                if *p == uid && *ver == version && k == key {
                    self.profile.ic_hits += 1;
                    return Ok(v.clone());
                }
            }
            self.profile.ic_misses += 1;
            // Own accessor (getter) property.
            if let Some(g) = obj_ref.get_accessor(key).cloned() {
                drop(obj_ref);
                return self.invoke_getter(o.clone(), g, key);
            }
            let own = obj_ref.get(key).cloned();
            // Walk the prototype chain for a data property, else an accessor.
            let mut found: Option<Value> = own;
            let mut getter: Option<Value> = None;
            if found.is_none() {
                // The chain starts at the object's own prototype, or — when it
                // has none — at the prototype its class carries, the same answer
                // `prototype_of` gives `Object.getPrototypeOf` and `instanceof`,
                // so `new Date().getTime` resolves through `Date.prototype` and
                // an explicit null still stops the walk.
                // The same chain `Object.getPrototypeOf` reports and the `in`
                // operator walks.
                let mut cur = self.chain_start(obj);
                while let Some(pv) = cur {
                    if let Value::Object(po) = &pv {
                        let pb = po.borrow();
                        if let Some(v) = pb.get(key).cloned() {
                            found = Some(v);
                            break;
                        }
                        if let Some(g) = pb.get_accessor(key).cloned() {
                            getter = Some(g);
                            break;
                        }
                        cur = pb.proto.clone();
                    } else {
                        break;
                    }
                }
            }
            if let Some(g) = getter {
                drop(obj_ref);
                return self.invoke_getter(o.clone(), g, key);
            }
            drop(obj_ref);
            let val = found.unwrap_or(Value::Undefined);
            self.ic = Some((uid, key.to_string(), version, val.clone()));
            Ok(val)
    }
}
