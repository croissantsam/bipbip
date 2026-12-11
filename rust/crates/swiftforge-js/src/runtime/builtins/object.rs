use super::*;
use crate::value::Wrapper;

/// The argument list of `Reflect.apply` / `Reflect.construct`: an array's
/// elements, or an empty list for anything else.
fn reflect_args(arg: Option<&Value>) -> Vec<Value> {
    match arg {
        Some(Value::Object(o)) => o.borrow().elements.clone(),
        _ => Vec::new(),
    }
}

/// `Object('abc')`: a String wrapper with `length`, its characters and the
/// string prototype, so protocol code can walk it. core-js's `Array.from`
/// wraps its input this way and then reads both.
fn boxed_string_object(it: &mut dyn crate::runtime::native::NativeHost, s: &str) -> Value {
    let o = Value::object();
    if let Value::Object(ob) = &o {
        let mut b = ob.borrow_mut();
        b.class = "String".to_string();
        b.boxed = Some(Value::string(s));
        for (i, ch) in s.chars().enumerate() {
            b.set(&i.to_string(), Value::string(ch.to_string()));
        }
        b.set(
            "length",
            Value::Number(crate::runtime::strings::utf16_len(s) as f64),
        );
        if let Some(Value::Function(sf)) = it.global().borrow().get("String") {
            b.proto = crate::runtime::proto::fn_proto_get(&Value::Function(sf));
        }
    }
    o
}

/// Install one property from a descriptor object. Accessors go to the object's
/// accessor slots, a data value to its property table (and to the global binding
/// when the target is `window`), and a function target keeps its statics in the
/// function tables.
///
/// `Object.defineProperty` and `Object.defineProperties` both use this. core-js
/// installs whole interfaces with `defineProperties` (the URL polyfill's
/// `pathname`/`search`/`hash` getters among them), so a gap here silently
/// removes every accessor the bundle installs that way.
fn define_one(it: &mut dyn crate::runtime::native::NativeHost, obj: &Value, key: &str, desc: &Value) {
    if let Value::Object(o) = obj {
        let mut window_value: Option<Value> = None;
        {
            let mut o = o.borrow_mut();
            if let Value::Object(d) = desc {
                let d = d.borrow();
                let mut accessor = false;
                if let Some(g) = d.get("get") {
                    if matches!(g, Value::Function(_)) {
                        o.set_accessor(key, g.clone());
                        accessor = true;
                    }
                }
                if let Some(s) = d.get("set") {
                    if matches!(s, Value::Function(_)) {
                        o.set_setter(key, s.clone());
                        accessor = true;
                    }
                }
                if !accessor {
                    if let Some(v) = d.get("value") {
                        o.set(key, v.clone());
                        if matches!(o.get("__isWindow"), Some(Value::Bool(true))) {
                            window_value = Some(v.clone());
                        }
                    }
                }
            }
        }
        if let Some(v) = window_value {
            it.global().borrow_mut().define(key.to_string(), v);
        }
    } else if let Value::Function(f) = obj {
        // Function targets (`static get x(){}` on a class) keep their data
        // properties and accessors in the function tables rather than in an
        // `Object`.
        if let Value::Object(d) = desc {
            let d = d.borrow();
            if let Some(g) = d.get("get") {
                if matches!(g, Value::Function(_)) {
                    set_fn_getter(f, key, g.clone());
                }
            } else if let Some(v) = d.get("value") {
                // `F.prototype = obj` and
                // `Object.defineProperty(F, "prototype", {value: obj})` must
                // reach the same slot: Babel's `_inherits` defines a class's
                // prototype this way, and `new F()`/`instanceof` read it from
                // the function table, not from the statics.
                if key == "prototype" && matches!(v, Value::Object(_) | Value::Function(_)) {
                    crate::runtime::fn_proto_set(f, v.clone());
                } else {
                    set_fn_prop(f, key, v.clone());
                }
            }
        }
    }
}

/// The descriptor `Object.getOwnPropertyDescriptor` answers for `obj` and
/// `key`: an array's `length`, an accessor, a data value, or a function's
/// static — and `undefined` when the object owns none of them.
fn own_property_descriptor(obj: &Value, key: &str) -> Value {
    if let Value::Object(o) = obj {
        let ob = o.borrow();
        // An array's `length` is not an own property in the props map, but it
        // is an own property of the array: core-js checks its descriptor
        // before every `push`. Reporting it as `undefined` made that check
        // throw "read only".
        if ob.is_array && key == "length" {
            let len = ob.elements.len();
            drop(ob);
            let d = Value::object();
            let mut dm = d.as_object().borrow_mut();
            dm.set("value", Value::Number(len as f64));
            dm.set("writable", Value::Bool(true));
            dm.set("enumerable", Value::Bool(false));
            dm.set("configurable", Value::Bool(false));
            drop(dm);
            return d;
        }
        if ob.get_accessor(key).is_some() || ob.get_setter(key).is_some() {
            let g = ob.get_accessor(key).cloned();
            let s = ob.get_setter(key).cloned();
            drop(ob);
            let d = Value::object();
            d.as_object()
                .borrow_mut()
                .set("get", g.unwrap_or(Value::Undefined));
            d.as_object()
                .borrow_mut()
                .set("set", s.unwrap_or(Value::Undefined));
            d.as_object().borrow_mut().set("enumerable", Value::Bool(true));
            d.as_object().borrow_mut().set("configurable", Value::Bool(true));
            return d;
        }
        if let Some(v) = ob.get(key).cloned() {
            drop(ob);
            let d = Value::object();
            d.as_object().borrow_mut().set("value", v);
            d.as_object().borrow_mut().set("writable", Value::Bool(true));
            d.as_object().borrow_mut().set("enumerable", Value::Bool(true));
            d.as_object().borrow_mut().set("configurable", Value::Bool(true));
            return d;
        }
        drop(ob);
    }
    if let Value::Function(f) = obj {
        // A function's statics and accessors live in the function table: a
        // descriptor must report them, or a wrapper that copies the
        // constructor (`Object.getOwnPropertyDescriptor` then `defineProperty`)
        // loses `Symbol.for`.
        if let Some(g) = crate::runtime::proto::fn_getter(f, key) {
            let d = Value::object();
            let mut dm = d.as_object().borrow_mut();
            dm.set("get", g);
            dm.set("set", Value::Undefined);
            dm.set("enumerable", Value::Bool(false));
            dm.set("configurable", Value::Bool(true));
            drop(dm);
            return d;
        }
        if let Some(v) = crate::runtime::proto::fn_prop(f, key) {
            let d = Value::object();
            let mut dm = d.as_object().borrow_mut();
            dm.set("value", v);
            dm.set("writable", Value::Bool(true));
            dm.set("enumerable", Value::Bool(true));
            dm.set("configurable", Value::Bool(true));
            drop(dm);
            return d;
        }
    }
    Value::Undefined
}

/// `Object.prototype` plus the statics every bundle reads first: `keys`,
/// `freeze`, the extensibility and sealing checks, and `isFrozen`.
///
/// `Object.isExtensible` / `preventExtensions` / `isSealed` / `seal` stay
/// permissive: the engine does not enforce extensibility. `freeze` is
/// enforced through `Object::frozen`, so `isFrozen` reports it.
fn install_object_core(object: &Value) {
    object
        .as_object()
        .borrow_mut()
        .set("prototype", Value::object());
    object.as_object().borrow_mut().set(
        "keys",
        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
            let v = a.first().cloned().unwrap_or(Value::Undefined);
            Ok(Value::array(object_keys(&v)))
        })))),
    );
    object.as_object().borrow_mut().set(
        "freeze",
        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
            let v = a.first().cloned().unwrap_or(Value::Undefined);
            if let Value::Object(o) = &v {
                o.borrow_mut().frozen = true;
            }
            Ok(v)
        })))),
    );
    object.as_object().borrow_mut().set(
        "isExtensible",
        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
            Ok(Value::Bool(matches!(a.first(), Some(Value::Object(_)))))
        })))),
    );
    object.as_object().borrow_mut().set(
        "preventExtensions",
        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
            Ok(a.first().cloned().unwrap_or(Value::Undefined))
        })))),
    );
    object.as_object().borrow_mut().set(
        "seal",
        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
            Ok(a.first().cloned().unwrap_or(Value::Undefined))
        })))),
    );
    object.as_object().borrow_mut().set(
        "isFrozen",
        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
            // Primitives are frozen, as in JS; an object reports its flag.
            Ok(Value::Bool(match a.first() {
                Some(Value::Object(o)) => o.borrow().frozen,
                _ => true,
            }))
        })))),
    );
    object.as_object().borrow_mut().set(
        "isSealed",
        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, _a| Ok(Value::Bool(false)))))),
    );
}

/// `Object.values`, `entries` and `fromEntries`.
fn install_object_values(object: &Value) {
    object.as_object().borrow_mut().set(
        "values",
        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
            let v = a.first().cloned().unwrap_or(Value::Undefined);
            Ok(Value::array(object_values(&v)))
        })))),
    );
    object.as_object().borrow_mut().set(
        "entries",
        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
            let v = a.first().cloned().unwrap_or(Value::Undefined);
            let mut out = Vec::new();
            if let Value::Object(o) = &v {
                let o = o.borrow();
                if o.is_array {
                    for (i, el) in o.elements.iter().enumerate() {
                        out.push(Value::array(vec![Value::string(i.to_string()), el.clone()]));
                    }
                } else {
                    for (k, val) in o.ordered() {
                        if k.starts_with(crate::value::SYMBOL_KEY_PREFIX) { continue; }
                        out.push(Value::array(vec![Value::string(k), val]));
                    }
                }
            }
            Ok(Value::array(out))
        })))),
    );
    object.as_object().borrow_mut().set(
        "fromEntries",
        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|it, _t, a| {
            let v = a.first().cloned().unwrap_or(Value::Undefined);
            let obj = Value::object();
            if let Value::Object(o) = &v {
                // Copy the pairs out first: key conversion runs user code
                // (`toString`), which must not run under a borrow.
                let mut pairs: Vec<(Value, Value)> = Vec::new();
                {
                    let o = o.borrow();
                    for entry in o.elements.iter() {
                        if let Value::Object(pair) = entry {
                            let p = pair.borrow();
                            if p.elements.len() >= 2 {
                                pairs.push((
                                    p.elements[0].clone(),
                                    p.elements.get(1).cloned().unwrap_or(Value::Undefined),
                                ));
                            }
                        }
                    }
                }
                for (k, val) in pairs {
                    let key = it.property_key(&k)?;
                    obj.as_object().borrow_mut().set(&key, val);
                }
            }
            Ok(obj)
        })))),
    );
}

/// `Object.assign(target, ...sources)`.
fn install_object_assign(object: &Value) {
    object.as_object().borrow_mut().set(
        "assign",
        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
            // Object.assign(target, ...sources)
            let target = a.first().cloned().unwrap_or_else(Value::object);
            match &target {
                Value::Object(dst) => {
                    for src in a.iter().skip(1) {
                        if let Value::Object(s) = src {
                            let s = s.borrow();
                            let mut d = dst.borrow_mut();
                            for (k, v) in s.ordered() { d.set(&k, v); }
                            if s.is_array {
                                for (i, el) in s.elements.iter().enumerate() { d.set(&i.to_string(), el.clone()); }
                            }
                        }
                    }
                }
                // A function target carries its own properties in the function table
                // (e.g. `Object.assign(queryBuilderFn, { handler })`).
                Value::Function(f) => {
                    for src in a.iter().skip(1) {
                        if let Value::Object(s) = src {
                            let s = s.borrow();
                            for (k, v) in s.ordered() { set_fn_prop(f, &k, v); }
                        }
                    }
                }
                _ => {}
            }
            Ok(target)
        })))),
    );
}

/// `Object.hasOwn` and `Object.groupBy`.
fn install_object_own_checks(object: &Value) {
    object.as_object().borrow_mut().set(
        "hasOwn",
        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|it, _t, a| {
            let target = a.first().cloned().unwrap_or(Value::Undefined);
            let key = it.arg_key(&a, 1)?;
            if let Value::Object(o) = &target {
                let ob = o.borrow();
                Ok(Value::Bool(ob.get(&key).is_some() || ob.get_accessor(&key).is_some()))
            } else {
                Ok(Value::Bool(false))
            }
        })))),
    );
    object.as_object().borrow_mut().set(
        "groupBy",
        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|it, _t, a| {
            let items = a.first().cloned().unwrap_or(Value::Undefined);
            let cb = a.get(1).cloned().unwrap_or(Value::Undefined);
            let result = Value::object();
            if let Value::Object(o) = &items {
                if o.borrow().is_array {
                    for (i, v) in o.borrow().elements.clone().into_iter().enumerate() {
                        let key = it.invoke(Value::Undefined, cb.clone(), vec![v.clone(), Value::Number(i as f64)])?.to_string();
                        let arr = result.as_object().borrow().get(&key).cloned().unwrap_or_else(|| Value::array(Vec::new()));
                        if let Value::Object(ao) = &arr {
                            ao.borrow_mut().elements.push(v);
                        }
                        result.as_object().borrow_mut().set(&key, arr);
                    }
                }
            }
            Ok(result)
        })))),
    );
}

/// `Object.getOwnPropertyNames`, `keys`, `values` and
/// `getOwnPropertySymbols`, installed from one table.
fn install_object_keys(object: &Value) {
    for mode in ["getOwnPropertyNames", "keys", "values", "getOwnPropertySymbols"] {
        let m = mode.to_string();
        object.as_object().borrow_mut().set(
            mode,
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |it, _t, a| {
                let src = a.first().cloned().unwrap_or(Value::Undefined);
                if m == "values" {
                    Ok(Value::array(object_values(&src)))
                } else if m == "getOwnPropertySymbols" {
                    Ok(Value::array(object_symbols(&src)))
                } else {
                    // `keys` / `getOwnPropertyNames`: own string keys, via
                    // `own_keys` so a proxy's `ownKeys` trap is honoured.
                    Ok(Value::array(
                        it.own_keys(&src)?
                            .into_iter()
                            .filter(|k| !matches!(k, Value::Symbol(..)))
                            .collect(),
                    ))
                }
            })))),
        );
    }
}

/// `Object(value)` as a call: objects pass through, a string is boxed, and
/// anything else becomes a wrapper carrying `value`.
fn install_object_call(object: &Value) {
    object.as_object().borrow_mut().set(
        "__call",
        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|it, _t, a| {
            Ok(match a.first().cloned().unwrap_or(Value::Undefined) {
                v @ Value::Object(_) | v @ Value::Function(_) | v @ Value::Promise(_) => v,
                // `Object('abc')` boxes the primitive, with `length`, the
                // indexed characters and the string prototype, as a browser
                // does: core-js's `Array.from` wraps its input this way and
                // then reads `length` and `[Symbol.iterator]`.
                Value::String(s) => boxed_string_object(it, &s),
                // `Object(1n)` is a wrapper whose class is `BigInt`, the way
                // `new Number(2)` carries `Number`.
                Value::BigInt(b) => crate::runtime::bigint::boxed(it, &b),
                v => {
                    let o = Value::object();
                    if let Value::Object(oo) = &o {
                        oo.borrow_mut().set("value", v);
                    }
                    o
                }
            })
        })))),
    );
}

/// `Object.defineProperty`, `defineProperties` and
/// `getOwnPropertyDescriptor`.
fn install_object_descriptors(object: &Value) {
    object.as_object().borrow_mut().set(
        "defineProperty",
        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|it, _t, a| {
            let obj = a.first().cloned().unwrap_or_else(Value::object);
            let key = it.arg_key(&a, 1)?;
            let desc = a.get(2).cloned().unwrap_or(Value::Undefined);
            // A data property defined on the window object is also the
            // global binding: core-js installs its replacements with
            // `Object.defineProperty(globalThis, name, {value})`, and
            // `new Set()` must then reach the replacement.
            define_one(it, &obj, &key, &desc);
            Ok(obj)
        })))),
    );
    object.as_object().borrow_mut().set(
        "defineProperties",
        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|it, _t, a| {
            let obj = a.first().cloned().unwrap_or_else(Value::object);
            let descs = a.get(1).cloned().unwrap_or(Value::Undefined);
            // Every descriptor goes through the same install path as
            // `Object.defineProperty`, accessors included.
            let entries = match &descs {
                Value::Object(dmap) => dmap.borrow().ordered(),
                _ => Vec::new(),
            };
            for (k, desc) in entries {
                define_one(it, &obj, &k, &desc);
            }
            Ok(obj)
        })))),
    );
    object.as_object().borrow_mut().set(
        "getOwnPropertyDescriptor",
        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|it, _t, a| {
            let obj = a.first().cloned().unwrap_or_else(Value::object);
            let key = it.arg_key(&a, 1)?;
            Ok(own_property_descriptor(&obj, &key))
        })))),
    );
}

/// `Object.create` and `is`: a fresh object and identity comparison.
fn install_object_prototypes(object: &Value) {
    object.as_object().borrow_mut().set(
        "create",
        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|it, _t, a| {
            let obj = Value::object();
            if let Value::Object(o) = &obj {
                match a.first() {
                    // An explicit null is stored as such: the new object then
                    // has no prototype at all, not the class default.
                    Some(Value::Null) => o.borrow_mut().proto = Some(Value::Null),
                    Some(Value::Object(proto)) => {
                        o.borrow_mut().proto = Some(Value::Object(proto.clone()))
                    }
                    // The spec allows only an object or `null`; anything
                    // else is a TypeError, not a silently unlinked object.
                    _ => {
                        return Err(Error::new(
                            "TypeError: Object prototype may only be an Object or null",
                        ))
                    }
                }
            }
            // The second argument installs its own properties on the new
            // object: Babel's `_inherits` makes a class prototype this way
            // (`Object.create(Super.prototype, {constructor: {value: C}})`),
            // and a dropped descriptor leaves the class without the
            // `constructor` that `new C().constructor` and React's class
            // detection read.
            if let Some(Value::Object(descs)) = a.get(1) {
                let pairs: Vec<(String, Value)> = {
                    let d = descs.borrow();
                    d.keys()
                        .into_iter()
                        .filter_map(|k| d.get(&k).map(|v| (k, v.clone())))
                        .collect()
                };
                for (key, desc) in pairs {
                    define_one(it, &obj, &key, &desc);
                }
            }
            Ok(obj)
        })))),
    );
    object.as_object().borrow_mut().set(
        "is",
        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
            let x = a.first().cloned().unwrap_or(Value::Undefined);
            let y = a.get(1).cloned().unwrap_or(Value::Undefined);
            Ok(Value::Bool(x.strict_eq(&y)))
        })))),
    );
}

/// `Object.setPrototypeOf` and `getPrototypeOf`: the chain of an existing
/// object, written and read.
fn install_object_chain(object: &Value) {
    object.as_object().borrow_mut().set(
        "setPrototypeOf",
        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|it, _t, a| {
            let obj = a.first().cloned().unwrap_or(Value::Undefined);
            // A class is a function here, not an object, so its link to the
            // parent class is kept in the function table and read back by
            // member lookup: `Child.staticMember` finds the parent's.
            if let Value::Function(f) = &obj {
                let parent = match a.get(1) {
                    Some(Value::Function(p)) => Some(Value::Function(p.clone())),
                    Some(Value::Null) | Some(Value::Undefined) | None => None,
                    Some(_) => {
                        return Err(Error::new(
                            "TypeError: Object prototype may only be an Object or null",
                        ))
                    }
                };
                crate::runtime::proto::set_fn_static_parent(f, parent);
                return Ok(obj);
            }
            let Value::Object(o) = &obj else { return Ok(obj) };
            // An explicit null must stop the chain, not fall back to the
            // class prototype, so it is stored as `Some(Null)`; a prototype
            // has to be an object or null, and a cycle is refused because it
            // would hang every later lookup and `instanceof` walk.
            let proto = match a.get(1) {
                Some(Value::Object(p)) => Value::Object(p.clone()),
                Some(Value::Null) | Some(Value::Undefined) | None => Value::Null,
                Some(_) => {
                    return Err(Error::new(
                        "TypeError: Object prototype may only be an Object or null",
                    ))
                }
            };
            let mut cur = proto.clone();
            for _ in 0..1_000 {
                let Value::Object(p) = cur else { break };
                if Value::Object(p.clone()).strict_eq(&obj) {
                    return Err(Error::new("TypeError: Cyclic Object.setPrototypeOf"));
                }
                cur = it.prototype_of(&p);
            }
            o.borrow_mut().proto = Some(proto);
            Ok(obj)
        })))),
    );
    object.as_object().borrow_mut().set(
        "getPrototypeOf",
        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|it, _t, a| {
            // Primitives and functions are not objects here, so they have
            // no chain to report (no boxing).
            Ok(match a.first() {
                Some(Value::Object(o)) => it.prototype_of(o),
                Some(Value::Function(f)) => {
                    crate::runtime::proto::fn_static_parent(f).unwrap_or(Value::Null)
                }
                _ => Value::Null,
            })
        })))),
    );
}

/// The constructor globals built on the same wrapper machinery: `Array`,
/// `String`, `TextEncoder`/`TextDecoder`, `Number` and `Boolean`.
///
/// TextEncoder/TextDecoder are installed here and nowhere else: `install.rs`
/// must not define them a second time.
fn install_wrapper_ctors(interp: &mut Interpreter<'_>) {
    // Constructor globals with a prototype object and common statics, so
    // sloppy-mode scripts using Array.prototype.slice.call etc. work.
    interp.global.borrow_mut().define("Array".to_string(), array_ctor());
    interp.global.borrow_mut().define("String".to_string(), wrapper_ctor(Wrapper::String));
    // TextEncoder / TextDecoder (UTF-8, minimal).
    interp.global.borrow_mut().define("TextEncoder".to_string(), Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i,_t,_a| {
        let enc = Value::object();
        enc.as_object().borrow_mut().set("encode", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i,_t,a| {
            let s = a.first().map(|v| v.to_string()).unwrap_or_default();
            let bytes: Vec<Value> = s.bytes().map(|b| Value::Number(b as f64)).collect();
            Ok(Value::array(bytes))
        })))));
        Ok(enc)
    })))));
    interp.global.borrow_mut().define("TextDecoder".to_string(), Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i,_t,_a| {
        let dec = Value::object();
        dec.as_object().borrow_mut().set("decode", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i,_t,a| {
            let src = a.first().cloned().unwrap_or(Value::Undefined);
            let bytes: Vec<u8> = if let Value::Object(o) = &src {
                o.borrow().elements.iter().map(|v| v.to_number() as u8).collect()
            } else { Vec::new() };
            Ok(Value::string(String::from_utf8_lossy(&bytes).into_owned()))
        })))));
        Ok(dec)
    })))));
    interp.global.borrow_mut().define("Number".to_string(), wrapper_ctor(Wrapper::Number));
    interp.global.borrow_mut().define("Boolean".to_string(), wrapper_ctor(Wrapper::Boolean));
}

impl<'a> Interpreter<'a> {
    pub(crate)     fn install_object(&mut self) {
        let object = Value::object();
        install_object_core(&object);
        install_object_values(&object);
        install_object_assign(&object);
        install_object_own_checks(&object);
        install_object_keys(&object);
        install_object_call(&object);
        install_object_descriptors(&object);
        install_object_prototypes(&object);
        install_object_chain(&object);
        self.global.borrow_mut().define("Object".to_string(), object);

        install_wrapper_ctors(self);
        // Number static methods.
        self.install_number_statics();
    }

    /// `Number.isInteger`, `isFinite`, `parseFloat`, `parseInt`,
    /// `isSafeInteger`, `isNaN` and the constants, as statics of the
    /// constructor `install_wrapper_ctors` just installed.
    fn install_number_statics(&mut self) {
        let num_ctor = self.global.borrow().get("Number").unwrap_or(Value::Undefined);
        let Value::Function(nf) = &num_ctor else { return };
        let entry = crate::runtime::fn_props_bucket(nf);
        {
            entry.borrow_mut().insert("isInteger".to_string(), Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
                let v = a.first().cloned().unwrap_or(Value::Undefined);
                Ok(Value::Bool(if let Value::Number(n) = v { n.is_finite() && n == n.trunc() } else { false }))
            })))));
            entry.borrow_mut().insert("isFinite".to_string(), Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
                let v = a.first().cloned().unwrap_or(Value::Undefined);
                Ok(Value::Bool(if let Value::Number(n) = v { n.is_finite() } else { false }))
            })))));
            entry.borrow_mut().insert("parseFloat".to_string(), Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
                let raw = a.first().map(|v| v.to_string()).unwrap_or_default();
                let mut end = 0;
                for (i, c) in raw.char_indices() {
                    if c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | 'e' | 'E') { end = i + c.len_utf8(); }
                    else { break; }
                }
                Ok(Value::Number(raw[..end].parse::<f64>().unwrap_or(f64::NAN)))
            })))));
            entry.borrow_mut().insert("parseInt".to_string(), Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
                let raw = a.first().map(|v| v.to_string()).unwrap_or_default().trim().to_string();
                let radix = a.get(1).map(|v| v.to_number() as u32).unwrap_or(10);
                let (sign, body) = if let Some(rest) = raw.strip_prefix('-') { (-1.0, rest) } else if let Some(rest) = raw.strip_prefix('+') { (1.0, rest) } else { (1.0, raw.as_str()) };
                let digits = if radix == 16 { body.strip_prefix("0x").or_else(|| body.strip_prefix("0X")).unwrap_or(body) } else { body };
                let mut value = 0.0;
                let mut any = false;
                for c in digits.chars() {
                    if let Some(d) = c.to_digit(radix) { value = value * radix as f64 + d as f64; any = true; }
                    else { break; }
                }
                Ok(if any { Value::Number(sign * value) } else { Value::Number(f64::NAN) })
            })))));
            entry.borrow_mut().insert("isSafeInteger".to_string(), Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
                let v = a.first().cloned().unwrap_or(Value::Undefined);
                Ok(Value::Bool(if let Value::Number(n) = v { n.is_finite() && n == n.trunc() && n.abs() <= 9007199254740991.0 } else { false }))
            })))));
            entry.borrow_mut().insert("isNaN".to_string(), Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
                let v = a.first().cloned().unwrap_or(Value::Undefined);
                Ok(Value::Bool(matches!(v, Value::Number(n) if n.is_nan())))
            })))));
            let mut e = entry.borrow_mut();
            e.insert("MIN_SAFE_INTEGER".to_string(), Value::Number(-9007199254740991.0));
            e.insert("MAX_SAFE_INTEGER".to_string(), Value::Number(9007199254740991.0));
            e.insert("EPSILON".to_string(), Value::Number(f64::EPSILON));
            e.insert("MIN_VALUE".to_string(), Value::Number(f64::MIN_POSITIVE));
            e.insert("MAX_VALUE".to_string(), Value::Number(f64::MAX));
            e.insert("POSITIVE_INFINITY".to_string(), Value::Number(f64::INFINITY));
            e.insert("NEGATIVE_INFINITY".to_string(), Value::Number(f64::NEG_INFINITY));
            e.insert("NaN".to_string(), Value::Number(f64::NAN));
        }
    }

    /// `Reflect`: real operations, each one over the primitive the engine
    /// already uses for that operation (`get_member`, `set_member`, `has_in`,
    /// `Object::delete`, `invoke`, `construct`, `Object.defineProperty`), so
    /// `Reflect.x` and the syntax agree by construction instead of drifting as
    /// two implementations.
    pub(crate) fn install_reflect(&mut self) {
        let reflect = Value::object();
        let set = |name: &str, f: Value| reflect.as_object().borrow_mut().set(name, f);

        // Reflect.get(target, key): inherited and accessor properties included.
        set("get", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|it, _t, a| {
            let target = a.first().cloned().unwrap_or(Value::Undefined);
            let key = it.arg_key(&a, 1)?;
            it.get_member(&target, &key)
        })))));

        // Reflect.set(target, key, value): the same write path as `t[k] = v`,
        // which already handles arrays, typed arrays and host objects.
        set("set", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|it, _t, a| {
            let target = a.first().cloned().unwrap_or(Value::Undefined);
            let key = it.arg_key(&a, 1)?;
            let value = a.get(2).cloned().unwrap_or(Value::Undefined);
            it.set_member(&target, &key, value)?;
            Ok(Value::Bool(true))
        })))));

        set("has", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|it, _t, a| {
            let target = a.first().cloned().unwrap_or(Value::Undefined);
            let key = it.arg_key(&a, 1)?;
            Ok(Value::Bool(it.property_in(&target, &key)?))
        })))));

        // Reflect.ownKeys: string keys first, then symbol keys, as JS orders
        // them (the two halves `Object.keys` / `Object.getOwnPropertySymbols`
        // already produce).
        set("ownKeys", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|it, _t, a| {
            let target = a.first().cloned().unwrap_or(Value::Undefined);
            Ok(Value::array(it.own_keys(&target)?))
        })))));

        set("deleteProperty", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|it, _t, a| {
            let target = a.first().cloned().unwrap_or(Value::Undefined);
            let key = it.arg_key(&a, 1)?;
            it.delete_property(&target, &key)?;
            Ok(Value::Bool(true))
        })))));

        // Reflect.apply(fn, thisArg, argsArray).
        set("apply", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|it, _t, a| {
            let f = a.first().cloned().unwrap_or(Value::Undefined);
            let this_arg = a.get(1).cloned().unwrap_or(Value::Undefined);
            it.invoke(this_arg, f, reflect_args(a.get(2)))
        })))));

        // Reflect.construct(fn, argsArray): the `new` path, so `instanceof`
        // holds and a constructor returning an object still wins.
        set("construct", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|it, _t, a| {
            let f = a.first().cloned().unwrap_or(Value::Undefined);
            // The optional `newTarget` decides the instance's prototype.
            it.construct_with_new_target(f, reflect_args(a.get(1)), a.get(2).cloned())
        })))));

        // Reflect.defineProperty delegates to `Object.defineProperty` so a
        // descriptor keeps one meaning (getter vs value) instead of two.
        let define_property = match self.global.borrow().get("Object") {
            Some(Value::Object(o)) => o.borrow().get("defineProperty").cloned(),
            _ => None,
        }
        .unwrap_or(Value::Undefined);
        set("defineProperty", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |it, _t, a| {
            it.invoke(Value::Undefined, define_property.clone(), a)?;
            Ok(Value::Bool(true))
        })))));

        self.global.borrow_mut().define("Reflect".to_string(), reflect);
    }
}
