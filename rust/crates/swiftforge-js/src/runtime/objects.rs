use super::*;

impl<'a> Interpreter<'a> {
    /// The prototype a constructor value contributes: a function's canonical
    /// prototype object, or the `prototype` property of a constructor held as a
    /// plain object — the `Object` global is one.
    pub(crate) fn ctor_prototype(&self, ctor: &Value) -> Option<Value> {
        match ctor {
            Value::Function(f) => Some(fn_proto_get_or_create(f)),
            Value::Object(o) => o.borrow().get("prototype").cloned(),
            _ => None,
        }
    }

    /// An object's prototype — what `Object.getPrototypeOf` reports and what
    /// `instanceof` walks: its own `proto` when one is set (`Some(Value::Null)`
    /// is an explicit null), otherwise the prototype its class global carries,
    /// and `null` for that class prototype itself, where the chain ends.
    pub(crate) fn prototype_of(&self, o: &Rc<RefCell<Object>>) -> Value {
        // The common case — an object with its own prototype — does not even
        // read its class.
        if let Some(proto) = o.borrow().proto.clone() {
            return proto;
        }
        let class = o.borrow().class.clone();
        let Some(ctor) = self.global.borrow().get(&class) else {
            return Value::Null;
        };
        match self.ctor_prototype(&ctor) {
            Some(proto) if !proto.strict_eq(&Value::Object(o.clone())) => proto,
            _ => Value::Null,
        }
    }

    /// Where a lookup's prototype chain starts: the object's own prototype,
    /// else the one its class carries, and `None` when there is none — an
    /// explicit null included. Member lookup and the `in` operator both start
    /// here, so both agree with `Object.getPrototypeOf`.
    pub(crate) fn chain_start(&self, o: &Rc<RefCell<Object>>) -> Option<Value> {
        match self.prototype_of(o) {
            Value::Null => None,
            proto => Some(proto),
        }
    }
}

/// Array constructor with a prototype carrying generic methods that operate on
/// `this` (so Array.prototype.indexOf.call(arr, x) works).
pub(crate) fn array_ctor() -> Value {
    let proto = Value::object();
    proto.as_object().borrow_mut().set(
        "indexOf",
        Value::Function(Rc::new(Function::Native(Box::new(|_i, this, args| {
            let needle = args.first().cloned().unwrap_or(Value::Undefined);
            if let Value::Object(o) = &this {
                let o = o.borrow();
                let idx = o.elements.iter().position(|v| v.strict_eq(&needle));
                return Ok(Value::Number(idx.map(|i| i as f64).unwrap_or(-1.0)));
            }
            Ok(Value::Number(-1.0))
        })))),
    );
    proto.as_object().borrow_mut().set(
        "forEach",
        Value::Function(Rc::new(Function::Native(Box::new(|it, this, args| {
            let cb = args.first().cloned().unwrap_or(Value::Undefined);
            if let Value::Object(o) = &this {
                let items = o.borrow().elements.clone();
                for (i, v) in items.into_iter().enumerate() {
                    let _ = it.invoke(Value::Undefined, cb.clone(), vec![v, Value::Number(i as f64)]);
                }
            }
            Ok(Value::Undefined)
        })))),
    );
    let f = Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::array(Vec::new()))))));
    if let Value::Function(fun) = &f {
        // No ``prototype`` static: `get_member` serves the canonical prototype
        // object, which is the one the methods are copied into below and the one
        // instances inherit from — one identity, so
        // `Object.getPrototypeOf([]) === Array.prototype` holds.
        // Array.from(iterable)
        set_fn_prop(fun, "from", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
            let src = a.first().cloned().unwrap_or(Value::Undefined);
            if let Value::Object(o) = &src {
                let o = o.borrow();
                if o.is_array { return Ok(Value::array(o.elements.clone())); }
                // array-like / keys
                if !o.elements.is_empty() { return Ok(Value::array(o.elements.clone())); }
            }
            Ok(Value::array(Vec::new()))
        })))));
        set_fn_prop(fun, "isArray", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
            let is_array = matches!(a.first(), Some(Value::Object(o)) if o.borrow().is_array);
            Ok(Value::Bool(is_array))
        })))));
        // Array.of(...items): the arguments themselves become the elements, so
        // `Array.of(7)` is a one-element array while `new Array(7)` is empty.
        set_fn_prop(fun, "of", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
            Ok(Value::array(a))
        })))));
    }
    // `Array.prototype` is materialised by `get_member` from FN_PROTOS, not
    // from a plain "prototype" property on the function object. Copy the
    // methods there so `Array.prototype.indexOf.call(...)` works.
    if let Value::Function(fun) = &f {
        let canonical = fn_proto_get_or_create(fun);
        if let (Value::Object(src), Value::Object(dst)) = (&proto, &canonical) {
            let methods: Vec<(String, Value)> = src.borrow().ordered();
            for (k, v) in methods { dst.borrow_mut().set(&k, v); }
        }
    }
    f
}

/// `String(x)` / `Number(x)` / `Boolean(x)` global constructors. Called as
/// functions they must return the primitive conversion (the old stub returned
/// `undefined`, which broke string coercion in real suite code).
pub(crate) fn primitive_ctor(kind: &str) -> Value {
    let kind = kind.to_string();
    Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, a| {
        let v = a.first().cloned().unwrap_or(Value::Undefined);
        Ok(match kind.as_str() {
            "String" => Value::string(v.to_string()),
            "Number" => Value::Number(v.to_number()),
            "Boolean" => Value::Bool(v.is_truthy()),
            _ => Value::Undefined,
        })
    }))))
}

pub(crate) fn make_symbol(desc: Option<String>) -> Value {
    let desc_rc: Option<Rc<str>> = desc.map(Rc::from);
    let id = SYMBOL_COUNTER.with(|c| {
        let n = c.get() + 1;
        c.set(n);
        n
    });
    SYMBOL_META.with(|m| {
        m.borrow_mut().insert(id, desc_rc.clone());
    });
    Value::Symbol(id, desc_rc)
}

pub(crate) fn symbol_for(key: &str) -> Value {
    if let Some((id, desc)) = SYMBOL_REGISTRY.with(|r| r.borrow().get(key).cloned()) {
        return Value::Symbol(id, desc);
    }
    let key_rc: Rc<str> = Rc::from(key);
    let id = SYMBOL_COUNTER.with(|c| {
        let n = c.get() + 1;
        c.set(n);
        n
    });
    SYMBOL_META.with(|m| {
        m.borrow_mut().insert(id, Some(key_rc.clone()));
    });
    SYMBOL_REGISTRY.with(|r| {
        r.borrow_mut().insert(key.to_string(), (id, Some(key_rc.clone())));
    });
    SYMBOL_KEY_FOR.with(|kf| {
        kf.borrow_mut().insert(id, key_rc.clone());
    });
    Value::Symbol(id, Some(key_rc))
}

pub(crate) fn symbol_key_for(v: &Value) -> Value {
    if let Value::Symbol(id, _) = v {
        if let Some(k) = SYMBOL_KEY_FOR.with(|kf| kf.borrow().get(id).cloned()) {
            return Value::String(k);
        }
    }
    Value::Undefined
}

pub(crate) fn well_known_symbol(name: &str) -> Value {
    if let Some((id, desc)) = SYMBOL_WELL_KNOWN.with(|w| w.borrow().get(name).cloned()) {
        return Value::Symbol(id, desc);
    }
    let desc_rc: Rc<str> = Rc::from(name);
    let id = SYMBOL_COUNTER.with(|c| {
        let n = c.get() + 1;
        c.set(n);
        n
    });
    SYMBOL_META.with(|m| {
        m.borrow_mut().insert(id, Some(desc_rc.clone()));
    });
    SYMBOL_WELL_KNOWN.with(|w| {
        w.borrow_mut().insert(name.to_string(), (id, Some(desc_rc.clone())));
    });
    Value::Symbol(id, Some(desc_rc))
}

pub(crate) fn symbol_from_id(id: u64) -> Value {
    let desc = SYMBOL_META.with(|m| m.borrow().get(&id).cloned().unwrap_or(None));
    Value::Symbol(id, desc)
}

/// Object.keys / Object.getOwnPropertyNames for plain objects and arrays (excludes Symbol keys).
pub(crate) fn object_keys(v: &Value) -> Vec<Value> {
    match v {
        Value::Object(o) => {
            let o = o.borrow();
            if o.is_array {
                (0..o.elements.len())
                    .map(|i| Value::string(i.to_string()))
                    .collect()
            } else {
                o.keys()
                    .into_iter()
                    .filter(|k| !k.starts_with(SYMBOL_KEY_PREFIX))
                    .map(Value::string)
                    .collect()
            }
        }
        _ => Vec::new(),
    }
}

/// Object.getOwnPropertySymbols for plain objects.
pub(crate) fn object_symbols(v: &Value) -> Vec<Value> {
    match v {
        Value::Object(o) => {
            let o = o.borrow();
            o.keys()
                .into_iter()
                .filter_map(|k| symbol_key_id(&k).map(symbol_from_id))
                .collect()
        }
        _ => Vec::new(),
    }
}

pub(crate) fn object_values(v: &Value) -> Vec<Value> {
    match v {
        Value::Object(o) => {
            let o = o.borrow();
            if o.is_array {
                o.elements.clone()
            } else {
                o.ordered()
                    .into_iter()
                    .filter(|(k, _)| !k.starts_with(SYMBOL_KEY_PREFIX))
                    .map(|(_, v)| v)
                    .collect()
            }
        }
        _ => Vec::new(),
    }
}
