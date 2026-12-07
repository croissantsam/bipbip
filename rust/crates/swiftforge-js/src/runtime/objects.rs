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

    /// Which wrapper constructor `f` is, by identity with the global
    /// `Number`/`String`/`Boolean` (so `new N(2)` boxes too, with `N` an alias
    /// of `Number`, and nothing depends on a function address).
    pub(crate) fn wrapper_kind(&self, f: &Value) -> Option<Wrapper> {
        let global = self.global.borrow();
        Wrapper::all()
            .into_iter()
            .find(|kind| global.get(kind.name()).is_some_and(|g| g.strict_eq(f)))
    }

    /// `ToPrimitive`: an object answers through its `toString`/`valueOf`
    /// members, never the engine's generic string. `String(x)` asks with the
    /// string hint (`toString` first, a `Date` included) and `+` with the
    /// default hint (`valueOf` first, a `Date` still `toString` first, as in
    /// JS).
    pub(crate) fn to_primitive(&mut self, v: &Value, prefer_string: bool) -> Result<Value> {
        let Value::Object(o) = v else { return Ok(v.clone()) };
        let is_date = o.borrow().get("__timeValue").is_some();
        let order: [&str; 2] = if prefer_string || is_date {
            ["toString", "valueOf"]
        } else {
            ["valueOf", "toString"]
        };
        for name in order {
            let m = self.get_member(v, name)?;
            if !matches!(m, Value::Function(_)) {
                continue;
            }
            let r = self.invoke(v.clone(), m, Vec::new())?;
            // Only an object-like answer is rejected: any other value is a
            // primitive, which ends the conversion.
            if !matches!(r, Value::Object(_) | Value::Function(_) | Value::Promise(_)) {
                return Ok(r);
            }
        }
        Err(Error::new("TypeError: cannot convert object to a primitive value"))
    }

    /// `ToPropertyKey`: `ToPrimitive` with the string hint, then the string
    /// form (a Symbol keeps its identity). `o[date]` keys on the date string,
    /// as in JS, instead of on `[object Object]`.
    pub(crate) fn property_key(&mut self, v: &Value) -> Result<String> {
        Ok(to_property_key(&self.to_primitive(v, true)?))
    }

    /// The property key of argument `idx`; a missing argument is `undefined`,
    /// which JS turns into the key `'undefined'`.
    pub(crate) fn arg_key(&mut self, args: &[Value], idx: usize) -> Result<String> {
        let v = args.get(idx).cloned().unwrap_or(Value::Undefined);
        self.property_key(&v)
    }

/// `l + r`, with the `ToPrimitive` step JS requires (`'' + date` is the
    /// date string, not `[object Object]`).
    pub(crate) fn add_values(&mut self, l: &Value, r: &Value) -> Result<Value> {
        let l = self.to_primitive(l, false)?;
        let r = self.to_primitive(r, false)?;
        Ok(apply_binary(BinaryOp::Add, &l, &r))
    }

    /// Whether a prototype in `o`'s chain defines `key` (a data member or an
    /// accessor). Object member access uses it so a class's generic fallback
    /// (`toString` answering `[object Class]`) never shadows a real method.
    pub(crate) fn chain_defines(&self, o: &Rc<RefCell<Object>>, key: &str) -> bool {
        let mut cur = self.chain_start(o);
        while let Some(proto) = cur {
            let Value::Object(p) = proto else { return false };
            let p = p.borrow();
            if p.get(key).is_some() || p.get_accessor(key).is_some() {
                return true;
            }
            cur = p.proto.clone();
        }
        false
    }
}

/// Array constructor with a prototype carrying generic methods that operate on
/// `this` (so Array.prototype.indexOf.call(arr, x) works).
pub(crate) fn array_ctor() -> Value {
    let proto = Value::object();
    proto.as_object().borrow_mut().set(
        "indexOf",
        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, this, args| {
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
        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|it, this, args| {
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
    let f = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, _a| Ok(Value::array(Vec::new()))))));
    if let Value::Function(fun) = &f {
        // No ``prototype`` static: `get_member` serves the canonical prototype
        // object, which is the one the methods are copied into below and the one
        // instances inherit from — one identity, so
        // `Object.getPrototypeOf([]) === Array.prototype` holds.
        // Array.from(iterable)
        set_fn_prop(fun, "from", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
            let src = a.first().cloned().unwrap_or(Value::Undefined);
            if let Value::Object(o) = &src {
                let o = o.borrow();
                if o.is_array { return Ok(Value::array(o.elements.clone())); }
                // array-like / keys
                if !o.elements.is_empty() { return Ok(Value::array(o.elements.clone())); }
            }
            Ok(Value::array(Vec::new()))
        })))));
        set_fn_prop(fun, "isArray", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
            let is_array = matches!(a.first(), Some(Value::Object(o)) if o.borrow().is_array);
            Ok(Value::Bool(is_array))
        })))));
        // Array.of(...items): the arguments themselves become the elements, so
        // `Array.of(7)` is a one-element array while `new Array(7)` is empty.
        set_fn_prop(fun, "of", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
            Ok(Value::array(a))
        })))));
    }
    // `Array.prototype` is materialised by `get_member` from the function table, not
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

/// `[[PrimitiveValue]]` of a wrapper: the boxed primitive, or a primitive
/// `this` so `Number.prototype.valueOf.call(7)` answers `7`. A `TypeError`
/// when the receiver is neither, as the spec requires.
fn boxed_primitive(this: &Value, kind: Wrapper) -> Result<Value> {
    let v = match this {
        Value::Object(o) => o.borrow().boxed.clone(),
        Value::Number(_) | Value::String(_) | Value::Bool(_) => Some(this.clone()),
        _ => None,
    };
    match v {
        Some(v) if kind.holds(&v) => Ok(v),
        _ => Err(crate::value::type_error(format!(
            "{}.prototype method called on an incompatible receiver",
            kind.name()
        ))),
    }
}

/// `Number.prototype.valueOf`/`toString` and its `String`/`Boolean` twins: the
/// boxed primitive out, and for `Number` the radix the primitive's own
/// `toString` honours.
fn boxed_method(kind: Wrapper, method: &'static str) -> Value {
    Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_it, this, a| {
        let v = boxed_primitive(&this, kind)?;
        Ok(match method {
            "valueOf" => v,
            _ => match &v {
                Value::Number(n) => {
                    let radix = a.first().map(|v| v.to_number() as u32).unwrap_or(10);
                    Value::string(if radix == 10 { fmt_number_pub(*n) } else { format_radix(*n, radix) })
                }
                other => Value::string(other.to_string()),
            },
        })
    }))))
}

/// `String(x)` / `Number(x)` / `Boolean(x)`: called as functions they return
/// the primitive conversion (`Number` through `ToPrimitive`, so
/// `Number(new Number(2))` is `2`). They never look at their receiver:
/// `[[Construct]]` boxes the primitive this answers (`wrapper_kind` tells it
/// which object to build), so a plain call leaves any receiver untouched.
pub(crate) fn wrapper_ctor(kind: Wrapper) -> Value {
    let f = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |it, _t, a| {
        let v = a.first().cloned().unwrap_or(Value::Undefined);
        Ok(match kind {
            Wrapper::String => Value::string(it.to_primitive(&v, true)?.to_string()),
            Wrapper::Number => Value::Number(it.to_primitive(&v, false)?.to_number()),
            Wrapper::Boolean => Value::Bool(v.is_truthy()),
        })
    }))));
    if let Value::Function(fun) = &f {
        if let Value::Object(proto) = fn_proto_get_or_create(fun) {
            for method in ["valueOf", "toString"] {
                proto.borrow_mut().set(method, boxed_method(kind, method));
            }
        }
    }
    f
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

/// The operands an operator sees: a boxed wrapper answers its primitive, but
/// two objects stay two objects to `==`/`!=` (the spec compares them by
/// identity), and `===`/`!==` never convert at all.
pub(crate) fn operator_operands(op: BinaryOp, l: &Value, r: &Value) -> (Value, Value) {
    let two_objects = matches!((l, r), (Value::Object(_), Value::Object(_)));
    match op {
        BinaryOp::EqEqEq | BinaryOp::NotEqEq => (l.clone(), r.clone()),
        BinaryOp::EqEq | BinaryOp::NotEq if two_objects => (l.clone(), r.clone()),
        _ => (unboxed(l), unboxed(r)),
    }
}

/// The parser desugars `/x/g` into an object literal carrying `__isRegExp`;
/// stamping the class where literals are built gives a regex literal the same
/// tag, prototype chain and `instanceof` as `new RegExp('x', 'g')`.
pub(crate) fn mark_regexp_literal(obj: &Value) {
    if let Value::Object(o) = obj {
        let mut o = o.borrow_mut();
        if matches!(o.get("__isRegExp"), Some(Value::Bool(true))) {
            o.class = "RegExp".to_string();
        }
    }
}

/// A boxed `Number`/`String`/`Boolean` answers the primitive it wraps before a
/// binary or unary operator consumes it, so `new Number(2) * 3` is `6`,
/// `new Number(2) == 2` holds and `-new Number(2)` is `-2`. `===`/`!==` never
/// reach here (identity), and any other object is left to the operator.
pub(crate) fn unboxed(v: &Value) -> Value {
    match v {
        Value::Object(o) => o.borrow().boxed.clone().unwrap_or_else(|| v.clone()),
        _ => v.clone(),
    }
}
