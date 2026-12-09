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

    /// The `Function.prototype` object: the prototype of every function value,
    /// so `f instanceof Function` and, through it, `f instanceof Object` hold.
    pub(crate) fn function_prototype(&self) -> Option<Value> {
        let ctor = self.global.borrow().get("Function")?;
        self.ctor_prototype(&ctor)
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
        self.to_primitive_hint(v, prefer_string, true)
    }

    /// `ToPrimitive` with the *number* hint, which every arithmetic, bitwise and
    /// relational operator uses: a `Date` answers `valueOf` there, so
    /// `new Date(0) - 0` is `0`, while `+` keeps the string form.
    pub(crate) fn to_number_primitive(&mut self, v: &Value) -> Result<Value> {
        self.to_primitive_hint(v, false, false)
    }

    fn to_primitive_hint(
        &mut self,
        v: &Value,
        prefer_string: bool,
        date_as_string: bool,
    ) -> Result<Value> {
        let Value::Object(o) = v else { return Ok(v.clone()) };
        let is_date = date_as_string && o.borrow().get("__timeValue").is_some();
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

    /// Every operator except `+` (which is `add_values`), with the
    /// `ToPrimitive` step JS requires on an object operand.
    ///
    /// Without it an object operand reached `to_number`, which answers `NaN`
    /// for anything that is not a primitive — so `2 & [-1]` was `0` instead of
    /// `2 & "-1"`, i.e. 2. Svelte keeps a component's dirty bits in an array
    /// and tests them with `2 & $$.dirty`, so every such test was false and no
    /// component ever re-rendered: that is why its todo list stayed empty.
    pub(crate) fn binary_values(&mut self, op: BinaryOp, l: &Value, r: &Value) -> Result<Value> {
        let (l, r) = operator_operands(op, l, r);
        // Identity comparisons never convert: `[] === []` is false, and two
        // distinct objects are never equal.
        let identity = matches!(op, BinaryOp::EqEqEq | BinaryOp::NotEqEq)
            || (matches!(op, BinaryOp::EqEq | BinaryOp::NotEq)
                && matches!((&l, &r), (Value::Object(_), Value::Object(_))));
        if identity {
            return Ok(apply_binary(op, &l, &r));
        }
        // `==`/`!=` never convert an object when the other side is `null` or
        // `undefined`: the answer is decided without ToPrimitive. Converting
        // there is not only wrong, it can recurse forever on a self-referencing
        // array (Angular asks `null != lView` in its projection walk, and an
        // lView's element links back to the view).
        if matches!(op, BinaryOp::EqEq | BinaryOp::NotEq) {
            let nullish = |v: &Value| matches!(v, Value::Undefined | Value::Null);
            let object_like =
                |v: &Value| matches!(v, Value::Object(_) | Value::Function(_) | Value::Promise(_));
            if (nullish(&l) && object_like(&r)) || (nullish(&r) && object_like(&l)) {
                return Ok(apply_binary(op, &l, &r));
            }
        }
        let l = self.to_number_primitive(&l)?;
        let r = self.to_number_primitive(&r)?;
        Ok(apply_binary(op, &l, &r))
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
    // Marker for `instanceof Array`: an array's class is "Array", but a frame
    // callback can run on the parent interpreter, whose `Array.prototype` is a
    // different object. The interface, not the realm's identity, decides.
    proto
        .as_object()
        .borrow_mut()
        .set("__arrayInterface", Value::Bool(true));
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
    let f = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
        // `new Array(3)` makes three holes. `new Array(1, 2)` and `Array(1, 2)`
        // use the arguments as elements. Angular builds its views with
        // `new Array(host, true, false, parent, null, ...)`, so dropping the
        // arguments here gave an empty view and broke change detection.
        if let Some(Value::Number(n)) = a.first() {
            if a.len() == 1 {
                let n = *n;
                if n < 0.0 || n.fract() != 0.0 || n > 4_294_967_295.0 {
                    return Err(Error::new("RangeError: Invalid array length".to_string()));
                }
                return Ok(Value::array(vec![Value::Undefined; n as usize]));
            }
        }
        Ok(Value::array(a))
    }))));
    if let Value::Function(fun) = &f {
        // No ``prototype`` static: `get_member` serves the canonical prototype
        // object, which is the one the methods are copied into below and the one
        // instances inherit from — one identity, so
        // `Object.getPrototypeOf([]) === Array.prototype` holds.
        // Array.from(iterable)
        set_fn_prop(fun, "from", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
            let src = a.first().cloned().unwrap_or(Value::Undefined);
            // A string iterates by code point, and `Object('abc')` is a boxed
            // string with its characters: core-js's URL parser calls
            // `Array.from(url)` and an empty answer made every URL invalid.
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
                // A Set keeps its elements in its own store: `Array.from(set)`
                // walks it through the iterator protocol in a browser.
                if let Some(Value::Object(store)) = o.get("__store") {
                    return Ok(Value::array(store.borrow().elements.clone()));
                }
                // A Map keeps parallel key/value stores: `Array.from(map)` is a
                // list of `[key, value]` pairs.
                if let (Some(Value::Object(ks)), Some(Value::Object(vs))) =
                    (o.get("__keys"), o.get("__vals"))
                {
                    let out: Vec<Value> = ks
                        .borrow()
                        .elements
                        .iter()
                        .cloned()
                        .zip(vs.borrow().elements.iter().cloned())
                        .map(|(k, v)| Value::array(vec![k, v]))
                        .collect();
                    return Ok(Value::array(out));
                }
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
        // The rest of `Array.prototype`'s methods exist generically: reading
        // `Array.prototype.push` and applying it to an array
        // (`Array.prototype.push.apply(a, xs)`) has to reach the same
        // implementation the instance path serves, with `a` as the receiver.
        // A reader of the prototype answers a re-dispatch, not a method bound
        // to the empty prototype.
        if let Value::Object(dst) = &canonical {
            dst.borrow_mut()
                .set("__isArrayPrototype", Value::Bool(true));
            // Every method is the one generic function of that name: the same
            // value here, on `[].push` and on `Array.prototype.push`, reading
            // its receiver from `this`. A method is never bound to the array it
            // was read from, so extracting it (`var push = arr.push`) is safe.
            for name in ARRAY_METHOD_NAMES {
                dst.borrow_mut().set(name, proto_array_method(*name));
            }
        }
    }
    f
}

/// The names `Array.prototype` serves generically. One function object per
/// name is installed on the prototype; instances read that same value, so
/// `[].push === Array.prototype.push` and an extracted method (`var push =
/// arr.push`, as jQuery does) still works on whatever `this` it is called with.
pub(crate) const ARRAY_METHOD_NAMES: &[&str] = &[
    "push", "pop", "shift", "unshift", "slice", "splice", "concat", "join",
    "toString", "lastIndexOf", "map", "filter", "reduce", "reduceRight", "some",
    "every", "includes", "indexOf", "forEach", "reverse", "sort", "fill", "flat",
    "flatMap", "find", "findIndex", "findLast", "findLastIndex", "at", "toReversed",
    "toSorted", "with", "keys", "values", "entries",
];

/// Which methods mutate their receiver, so a materialised array-like receiver
/// is written back after the call.
fn array_method_mutates(name: &str) -> bool {
    matches!(
        name,
        "push" | "pop" | "shift" | "unshift" | "splice" | "sort" | "reverse" | "fill"
    )
}

/// One `Array.prototype` method, served generically: it works on the receiver
/// it is called with, whoever that is.
///
/// An array receiver is used as it is. Anything else — an array-like object
/// (`arguments`, a DOM collection, a jQuery object, `{0:…, length:1}`) or a
/// string — is read into a real array first, because that is what the generic
/// algorithm iterates; a mutating method then writes the result back to the
/// receiver's indexed properties and `length`. That is what makes
/// `var push = [].push; push.call(jQueryObject, x)` append to the jQuery
/// object instead of to the array the method was read from.
pub(crate) fn proto_array_method(name: &'static str) -> Value {
    Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
        move |it, this, args| {
            // A Proxy receiver goes through its traps for every [[Get]] and
            // [[Set]], as the spec's generic algorithm does. Vue's array
            // instrumentation runs `Array.prototype.push.apply(reactiveProxy,
            // args)` and relies on the proxy's `set` trap to trigger the
            // component update; reading or writing the target directly would
            // append the item and never re-render. The proxy object stores no
            // elements of its own, so the array-like path below cannot serve
            // it either.
            if let Some((_target, _handler)) = crate::runtime::proxy::proxy_of(&this) {
                let len = it.get_member(&this, "length")?.to_number();
                let n = if len > 9007199254740991.0 {
                    9007199254740991usize
                } else if len > 0.0 {
                    len as usize
                } else {
                    0
                };
                // `push` only appends: it reads `length` and writes the new
                // indices. Copying the array first would make every push O(n),
                // and a reactive array is pushed to on each keystroke.
                if name == "push" {
                    let mut n = n;
                    for a in args {
                        it.set_member(&this, &n.to_string(), a)?;
                        n += 1;
                    }
                    it.set_member(&this, "length", Value::Number(n as f64))?;
                    return Ok(Value::Number(n as f64));
                }
                let mut items = Vec::new();
                for i in 0..n {
                    items.push(it.get_member(&this, &i.to_string())?);
                }
                let before = items.clone();
                let target = array_from(items);
                let Some(result) = crate::runtime::member::array_methods::apply(it, &target, name, &args)
                else {
                    return Ok(Value::Undefined);
                };
                let out = result?;
                if array_method_mutates(name) {
                    // Write back only what the method changed, so the traps see
                    // the same writes a real `push`/`splice` makes: the new
                    // indices and the new `length`.
                    let items = target.borrow().elements.clone();
                    for (i, v) in items.iter().enumerate() {
                        let same = before.get(i).map(|old| old.strict_eq(v)).unwrap_or(false);
                        if !same {
                            it.set_member(&this, &i.to_string(), v.clone())?;
                        }
                    }
                    // `pop`, `shift` and `splice` shorten the array: the
                    // indices they removed must be deleted, or they stay in
                    // the target behind a shorter `length`.
                    for i in items.len()..before.len() {
                        it.delete_property(&this, &i.to_string())?;
                    }
                    if items.len() != before.len() {
                        it.set_member(&this, "length", Value::Number(items.len() as f64))?;
                    }
                }
                return Ok(out);
            }
            // `push` on an array-like appends at index `length`; it must not
            // materialize the range 0..length first. Core-js probes
            // `[].push.call({length: 4294967296}, 1)` and expects the new
            // length, and no browser walks the holes to answer it.
            if name == "push" {
                if let Value::Object(o) = &this {
                    let b = o.borrow();
                    if !b.is_array && b.get("__isArrayPrototype").is_none() {
                        let len = b.get("length").map(|v| v.to_number()).unwrap_or(0.0);
                        drop(b);
                        // ToLength: clamp to 2^53 - 1.
                        let mut n = if len > 9007199254740991.0 {
                            9007199254740991usize
                        } else if len > 0.0 {
                            len as usize
                        } else {
                            0
                        };
                        let mut r = o.borrow_mut();
                        for a in args {
                            r.set(&n.to_string(), a);
                            n += 1;
                        }
                        r.set("length", Value::Number(n as f64));
                        return Ok(Value::Number(n as f64));
                    }
                }
            }
            let (target, write_back) = match &this {
                Value::Object(o) => {
                    let b = o.borrow();
                    if b.is_array {
                        (o.clone(), false)
                    } else if b.get("__isArrayPrototype").is_some() {
                        // Called on the prototype itself: there is no receiver
                        // to work on.
                        return Ok(Value::Undefined);
                    } else {
                        drop(b);
                        (array_from(array_like_items(o)), true)
                    }
                }
                Value::String(s) => (
                    array_from(s.chars().map(|c| Value::string(c.to_string())).collect()),
                    false,
                ),
                _ => return Ok(Value::Undefined),
            };
            let Some(result) =
                crate::runtime::member::array_methods::apply(it, &target, name, &args)
            else {
                return Ok(Value::Undefined);
            };
            let out = result?;
            if write_back && array_method_mutates(name) {
                let items = target.borrow().elements.clone();
                if let Value::Object(receiver) = &this {
                    let mut r = receiver.borrow_mut();
                    for (i, v) in items.iter().enumerate() {
                        r.set(&i.to_string(), v.clone());
                    }
                    r.set("length", Value::Number(items.len() as f64));
                }
            }
            Ok(out)
        },
    ))))
}

/// The values `...x` spreads and `for (const v of x)` walks: an array's
/// elements, a string's characters, a Set's members (its `__store` array),
/// and any other value as a single item. Vue's reactivity copies a dependency
/// set with `[...dep]`; answering the Set itself broke every computed update.
pub(crate) fn spread_values(v: &Value) -> Vec<Value> {
    match v {
        Value::String(s) => s.chars().map(|c| Value::string(c.to_string())).collect(),
        Value::Object(o) => {
            let b = o.borrow();
            if b.is_array {
                return b.elements.clone();
            }
            if let Some(Value::Object(store)) = b.get("__store") {
                return store.borrow().elements.clone();
            }
            // A Map spreads as its `[key, value]` entries.
            if let (Some(Value::Object(ks)), Some(Value::Object(vs))) =
                (b.get("__keys"), b.get("__vals"))
            {
                return ks
                    .borrow()
                    .elements
                    .iter()
                    .cloned()
                    .zip(vs.borrow().elements.iter().cloned())
                    .map(|(k, v)| Value::array(vec![k, v]))
                    .collect();
            }
            if let Some(Value::String(st)) = b.boxed.clone() {
                return st.chars().map(|c| Value::string(c.to_string())).collect();
            }
            drop(b);
            vec![v.clone()]
        }
        _ => vec![v.clone()],
    }
}

/// True for `[Symbol.iterator]`: the engine's own well-known symbol, or a symbol
/// with the same description. A bundle that builds its own well-known symbols
/// (core-js does when it decides to shim) holds a different symbol with the same
/// description, and the iterator protocol must answer it too — otherwise
/// `Array.from` takes a fallback path that never ends.
pub(crate) fn is_iterator_key(key: &str) -> bool {
    if key == to_property_key(&well_known_symbol("Symbol.iterator")) {
        return true;
    }
    match crate::value::symbol_key_id(key) {
        Some(id) => SYMBOL_META.with(|m| {
            m.borrow()
                .get(&id)
                .cloned()
                .flatten()
                .map(|d| d.as_ref() == "Symbol.iterator")
                .unwrap_or(false)
        }),
        None => false,
    }
}

/// An iterator object over `items`: `next()` answers `{ value, done }`, and
/// the iterator is itself iterable (`[Symbol.iterator]()` returns it). This is
/// what `str[Symbol.iterator]` and `arr[Symbol.iterator]` hand out; a bundle
/// that walks a string through the protocol (core-js's `Array.from`) needs it.
pub(crate) fn value_iterator(items: Vec<Value>) -> Value {
    let pos = Rc::new(std::cell::Cell::new(0usize));
    let it_obj = Value::object();
    let p = pos;
    let next = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
        move |_i, _t, _a| {
            let i = p.get();
            let out = Value::object();
            if let Value::Object(o) = &out {
                let mut o = o.borrow_mut();
                if i < items.len() {
                    p.set(i + 1);
                    o.set("value", items[i].clone());
                    o.set("done", Value::Bool(false));
                } else {
                    o.set("value", Value::Undefined);
                    o.set("done", Value::Bool(true));
                }
            }
            Ok(out)
        },
    ))));
    if let Value::Object(o) = &it_obj {
        let mut o = o.borrow_mut();
        o.set("next", next);
        let me = it_obj.clone();
        let iter_key = to_property_key(&well_known_symbol("Symbol.iterator"));
        o.set(
            &iter_key,
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                move |_i, _t, _a| Ok(me.clone()),
            )))),
        );
    }
    it_obj
}

/// The `[Symbol.iterator]` method for `items`: calling it builds an iterator.
pub(crate) fn iterator_method(items: Vec<Value>) -> Value {
    Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
        move |_i, _t, _a| Ok(value_iterator(items.clone())),
    ))))
}

fn array_from(items: Vec<Value>) -> Rc<RefCell<Object>> {
    match Value::array(items) {
        Value::Object(o) => o,
        _ => unreachable!("Value::array builds an object"),
    }
}

/// The elements an array-like object exposes: `length` indexed properties, in
/// order, as the generic array methods read them.
fn array_like_items(o: &std::rc::Rc<std::cell::RefCell<Object>>) -> Vec<Value> {
    let b = o.borrow();
    let len = b
        .get("length")
        .map(|v| v.to_number())
        .unwrap_or(0.0)
        .max(0.0) as usize;
    (0..len)
        .map(|i| b.get(&i.to_string()).cloned().unwrap_or(Value::Undefined))
        .collect()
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
        // A function keeps its statics and accessors in the function table, not
        // in an `Object`: list them so `Object.getOwnPropertyNames(Symbol)` and
        // the copy a wrapper makes of it see `for`, `keyFor` and the well-known
        // symbols.
        Value::Function(f) => crate::runtime::proto::fn_prop_names(f)
            .into_iter()
            .map(Value::string)
            .collect(),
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
