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
        Value::BigInt(_) => "BigInt".to_string(),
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
    pub(crate) fn array_join(&mut self, arr: &Rc<RefCell<Object>>, sep: &Value) -> Result<Value> {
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
        // `__proto__` is the prototype accessor `Object.prototype` carries:
        // pages read `this.__proto__.constructor` to find their class.
        if key == "__proto__" {
            let own = obj.borrow().get(key).cloned();
            if let Some(v) = own {
                return Ok(v);
            }
            return Ok(self.prototype_of(obj));
        }
            let obj_ref = obj.borrow();
            if is_iterator_key(key) {
                // Arrays and boxed strings are iterable through the protocol, as
                // are Set/Map below in their own paths. core-js's `Array.from`
                // reads `obj[Symbol.iterator]`; without it a string became an
                // empty array.
                if obj_ref.is_array {
                    let items = obj_ref.elements.clone();
                    drop(obj_ref);
                    return Ok(iterator_method(items));
                }
                if let Some(Value::String(st)) = obj_ref.boxed.clone() {
                    let items: Vec<Value> = st.chars().map(|c| Value::string(c.to_string())).collect();
                    drop(obj_ref);
                    return Ok(iterator_method(items));
                }
            }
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
                        if matches!(target, Value::Object(_)) {
                            Ok(Value::Bool(it.own_property(&target, &k)?))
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
            // A view over a `SharedArrayBuffer` keeps no elements: `length`
            // and every index answer from the shared bytes, so a store made by
            // another view (or another interpreter) is visible at once.
            if obj_ref.shared.is_some() {
                if let Some(len) = crate::runtime::builtins::shared_memory::shared_length(&obj_ref) {
                    if key == "length" {
                        return Ok(Value::Number(len as f64));
                    }
                    if let Ok(idx) = key.parse::<usize>() {
                        if let Some(v) =
                            crate::runtime::builtins::shared_memory::shared_element(&obj_ref, idx)
                        {
                            return Ok(v);
                        }
                    }
                }
            }
            if obj_ref.is_array {
                if key == "length" {
                    return Ok(Value::Number(obj_ref.elements.len() as f64));
                }
                if let Ok(idx) = key.parse::<usize>() {
                    return Ok(obj_ref.elements.get(idx).cloned().unwrap_or(Value::Undefined));
                }
            }
            let is_window = obj_ref.get("__isWindow").map(|v| matches!(v, Value::Bool(true))).unwrap_or(false);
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
            if found.is_none() && is_window {
                // The global object and the interpreter's global scope are two
                // stores. A binding that lives only in the scope (a top-level
                // `var`, a host-installed global) still reads through
                // `window.name`, but an own property the page wrote — or one
                // `Object.defineProperty(window, …)` defined — wins. Reading the
                // scope first made `Object.defineProperty(globalThis, 'Set', …)`
                // invisible, so core-js kept calling the native Set.
                let scope = self
                    .ctx
                    .global_scope_for(o)
                    .unwrap_or_else(|| self.global.clone());
                found = scope.borrow().get(key);
            }
            drop(obj_ref);
            let val = found.unwrap_or(Value::Undefined);
            self.ic = Some((uid, key.to_string(), version, val.clone()));
            Ok(val)
    }
}
