use super::*;
use std::rc::Rc;

/// `Promise.prototype.then` and friends: the same behavior as the method an
/// instance answers, reached through the prototype.
fn promise_proto_method(name: &'static str) -> Value {
    Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
        move |it, this, args| {
            let Value::Promise(p) = &this else {
                return Ok(Value::Undefined);
            };
            let method = it.promise_member(p, name)?;
            it.call_with_this(this.clone(), method, args)
        },
    ))))
}

/// `MutationObserver.observe(target, options)`: records one target with the
/// flags the options asked for, and registers the observer the first time.
fn mutation_observe(inst_cb: &Value, inst_reg: &Value, a: &[Value]) -> Result<Value, Error> {
    let Some(target) = a.first().cloned() else {
        return Err(Error::new(
            "TypeError: MutationObserver.observe requires a target",
        ));
    };
    let opts = a.get(1).cloned().unwrap_or(Value::Undefined);
    let field = |k: &str| match &opts {
        Value::Object(o) => o.borrow().get(k).cloned(),
        _ => None,
    };
    let flag = |k: &str| field(k).map(|v| v.is_truthy()).unwrap_or(false);

    let attr_old = flag("attributeOldValue");
    let char_old = flag("characterDataOldValue");
    let attr_filter = field("attributeFilter").unwrap_or(Value::Undefined);

    // Record types default to false; the old-value flags and
    // `attributeFilter` imply their corresponding type.
    let child_list = flag("childList");
    let attributes = flag("attributes") || attr_old || !matches!(attr_filter, Value::Undefined);
    let character_data = flag("characterData") || char_old;
    let subtree = flag("subtree");
    if !child_list && !attributes && !character_data {
        return Err(Error::new(
            "TypeError: The options object must set at least one of \
             'childList', 'attributes', or 'characterData' to true.",
        ));
    }

    let entry = Value::object();
    {
        let mut e = entry.as_object().borrow_mut();
        e.set("target", target);
        e.set("subtree", Value::Bool(subtree));
        e.set("childList", Value::Bool(child_list));
        e.set("attributes", Value::Bool(attributes));
        e.set("characterData", Value::Bool(character_data));
        e.set("attributeOldValue", Value::Bool(attr_old));
        e.set("characterDataOldValue", Value::Bool(char_old));
        e.set("attributeFilter", attr_filter);
    }
    if let Some(Value::Object(observed)) = inst_cb.as_object().borrow_mut().props.get_mut("_observed") {
        observed.borrow_mut().elements.push(entry);
    }
    let ptr = Rc::as_ptr(inst_reg.as_object()) as usize;
    MUTATION_OBSERVERS.with(|m| {
        let mut m = m.borrow_mut();
        let known = m.iter().any(|o| matches!(o, Value::Object(x) if Rc::as_ptr(x) as usize == ptr));
        if !known {
            m.push(inst_reg.clone());
        }
    });
    Ok(Value::Undefined)
}

impl<'a> Interpreter<'a> {

    pub(crate)     fn install_builtins(&mut self) {
        self.install_promise();
        self.install_math();
        self.install_json();
        self.install_date();
        self.install_object();
        self.install_reflect();
        self.install_typed_arrays();
        self.install_url_search_params();
        self.install_set_map();
        self.install_weak_collections();
        self.install_fetch_primitives();
        self.install_errors();
        self.install_symbol();
        self.install_regexp();
        self.install_eval();
        self.install_value_globals();
        self.install_bigint();
        self.install_uri_globals();
        self.install_task_globals();
        self.install_queuing_strategies();
        crate::url::install(self);
        self.install_mutation_observer();
        self.install_clone_and_crypto();
        self.install_intl();
        self.install_proxy();
        self.install_function_ctor();
        self.install_global_this();
    }

    /// `globalThis`: the realm's global object.
    ///
    /// A bare interpreter — test262, a worker script, a document with no
    /// `window` — still has one. The object follows the same contract `window`
    /// does: a missing key reads the global scope, and a write becomes a
    /// global binding. `WebContext` rebinds `globalThis` to the page's window
    /// when it installs one, so the two are the same object there.
    fn install_global_this(&mut self) {
        if self.global.borrow().get("globalThis").is_some() {
            return;
        }
        let global = Value::object();
        if let Value::Object(o) = &global {
            o.borrow_mut().set("__isWindow", Value::Bool(true));
            o.borrow_mut().set("__syntheticGlobal", Value::Bool(true));
        }
        self.global
            .borrow_mut()
            .define("globalThis".to_string(), global);
    }

    /// `Promise`: the constructor (whose executor runs synchronously) and the
    /// prototype that holds `then`/`catch`/`finally` and `constructor`.
    ///
    /// `Promise.prototype` is what `instanceof` and member lookups reach:
    /// core-js inspects `Promise.prototype.constructor === Promise` and
    /// replaces the engine's Promise with its own polyfill when it fails,
    /// which turns every awaited value into a thenable the await cannot
    /// unwrap.
    fn install_promise(&mut self) {
        // Promise constructor: new Promise(executor); executor(resolve, reject)
        // is invoked synchronously.
        let promise_ctor = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
            |it, _this, args| {
                let executor = args.first().cloned().unwrap_or(Value::Undefined);
                let promise = it.new_promise();
                let resolve = {
                    let p = promise.clone();
                    Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |it2, _t, a| {
                        let v = a.first().cloned().unwrap_or(Value::Undefined);
                        it2.resolve_promise(p.clone(), v).map(|_| Value::Undefined)
                    }))))
                };
                let reject = {
                    let p = promise.clone();
                    Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |it2, _t, a| {
                        let v = a.first().cloned().unwrap_or(Value::Undefined);
                        it2.reject_promise(p.clone(), v).map(|_| Value::Undefined)
                    }))))
                };
                if let Err(e) = it.invoke(Value::Undefined, executor, vec![resolve, reject]) {
                    let ev = it.take_error_value(&e);
                    let _ = it.reject_promise(promise.clone(), ev);
                }
                Ok(Value::Promise(promise))
            },
        ))));
        let promise_proto = match &promise_ctor {
            Value::Function(f) => crate::runtime::proto::fn_proto_get_or_create(f),
            _ => unreachable!("the Promise constructor is a function"),
        };
        if let Value::Object(p) = &promise_proto {
            let mut b = p.borrow_mut();
            b.set("constructor", promise_ctor.clone());
            for name in ["then", "catch", "finally"] {
                b.set(name, promise_proto_method(name));
            }
        }
        self.global
            .borrow_mut()
            .define("Promise".to_string(), promise_ctor);
    }

    /// `Error` and its subclasses: `Error.prototype` is the base, and every
    /// subclass owns a prototype inheriting from it, so `new TypeError('t')
    /// instanceof TypeError` and `... instanceof Error` both hold while the
    /// class stays `Error` (`[object Error]`).
    fn install_errors(&mut self) {
        let error_proto = Value::object();
        if let Value::Object(p) = &error_proto {
            let mut p = p.borrow_mut();
            p.set("name", Value::string("Error"));
            p.set(
                "toString",
                Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, this, _a| {
                    let Value::Object(o) = &this else {
                        return Ok(Value::string("Error"));
                    };
                    let (name, message) = {
                        let o = o.borrow();
                        (
                            o.get("name").map(|v| v.to_string()).unwrap_or_else(|| "Error".into()),
                            o.get("message").map(|v| v.to_string()).unwrap_or_default(),
                        )
                    };
                    Ok(Value::string(if message.is_empty() {
                        name
                    } else {
                        format!("{name}: {message}")
                    }))
                })))),
            );
        }
        let error_ctor = error_ctor_value("Error", error_proto.clone());
        if let Value::Function(f) = &error_ctor {
            fn_proto_set(f, error_proto.clone());
        }
        self.global.borrow_mut().define("Error".to_string(), error_ctor);
        for name in [
            "TypeError", "ReferenceError", "RangeError", "SyntaxError", "EvalError", "URIError",
        ] {
            let proto = Value::object();
            if let Value::Object(p) = &proto {
                let mut p = p.borrow_mut();
                p.proto = Some(error_proto.clone());
                p.set("name", Value::string(name));
            }
            let ctor = error_ctor_value(name, proto.clone());
            if let Value::Function(f) = &ctor {
                fn_proto_set(f, proto);
            }
            self.global.borrow_mut().define(name.to_string(), ctor);
        }
    }

    /// `Symbol`: first-class JS symbols (`typeof s === "symbol"`, unique
    /// identity, `Symbol.for` global registry, well-known symbols).
    fn install_symbol(&mut self) {
        let symbol_ctor = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
            let desc = match a.first() {
                None | Some(Value::Undefined) => None,
                Some(v) => Some(v.to_string()),
            };
            Ok(make_symbol(desc))
        }))));
        if let Value::Function(f) = &symbol_ctor {
            // The statics are real own properties. Synthesizing them on member
            // access only worked while the global `Symbol` was this exact
            // function. core-js's `Symbol.prototype.description` module wraps
            // the constructor and copies its own properties onto the wrapper,
            // so a virtual `for`/`keyFor`/well-known symbol reached the wrapper
            // as `undefined` (`Symbol.for` then threw in every React bundle).
            let sym_for = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                |_i, _t, a| {
                    let desc = a
                        .first()
                        .map(|v| v.to_string())
                        .unwrap_or_else(|| "undefined".to_string());
                    Ok(crate::runtime::objects::symbol_for(&desc))
                },
            ))));
            set_fn_prop(f, "for", sym_for);
            let sym_key_for = Value::Function(crate::runtime::gc::function(Function::Native(
                Box::new(|_i, _t, a| {
                    let v = a.first().cloned().unwrap_or(Value::Undefined);
                    Ok(crate::runtime::objects::symbol_key_for(&v))
                }),
            )));
            set_fn_prop(f, "keyFor", sym_key_for);
            for key in [
                "iterator",
                "asyncIterator",
                "toStringTag",
                "species",
                "hasInstance",
                "toPrimitive",
                "unscopables",
                "match",
                "matchAll",
                "replace",
                "search",
                "split",
                "isConcatSpreadable",
            ] {
                set_fn_prop(
                    f,
                    key,
                    crate::runtime::objects::well_known_symbol(&format!("Symbol.{key}")),
                );
            }
        }
        self.global.borrow_mut().define("Symbol".to_string(), symbol_ctor);
    }

    /// `RegExp`: the constructor regex literals and the string methods assume.
    /// `exec`/`test` are served by member access for `__isRegExp` objects, so
    /// this only builds the object. `RegExp(re)` returns `re` itself, and
    /// `RegExp(re, flags)` keeps `re`'s source, as the spec says.
    fn install_regexp(&mut self) {
        self.global.borrow_mut().define(
            "RegExp".to_string(),
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
                let first = a.first().cloned().unwrap_or(Value::Undefined);
                let flags = a.get(1).map(|v| v.to_string()).unwrap_or_default();
                if let Value::Object(o) = &first {
                    let borrowed = o.borrow();
                    if matches!(borrowed.get("__isRegExp"), Some(Value::Bool(true))) {
                        if flags.is_empty() {
                            return Ok(first.clone());
                        }
                        let source = borrowed
                            .get("source")
                            .map(|v| v.to_string())
                            .unwrap_or_default();
                        drop(borrowed);
                        return Ok(regexp_object(source, flags));
                    }
                }
                let source = match &first {
                    Value::Undefined => String::new(),
                    v => v.to_string(),
                };
                Ok(regexp_object(source, flags))
            })))),
        );
    }

    /// `eval`: a call spelled `eval(...)` runs in the caller's scope (see
    /// `eval.rs`); reached any other way it runs in the global scope. The
    /// function is kept on the interpreter so the call site can tell it
    /// apart from a binding that shadows the name.
    fn install_eval(&mut self) {
        let eval_fn = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|it, _t, a| {
            let env = it.global().clone();
            it.eval_source_value(a.first().cloned(), &env)
        }))));
        self.builtin_eval = Some(eval_fn.clone());
        self.global.borrow_mut().define("eval".to_string(), eval_fn);
    }

    /// The scalar globals: `parseInt`/`parseFloat`, the legacy
    /// `escape`/`unescape`, `isNaN`/`isFinite`, and the `NaN`, `Infinity`
    /// and `undefined` bindings.
    fn install_value_globals(&mut self) {
        self.global.borrow_mut().define("parseInt".to_string(), Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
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
        self.global.borrow_mut().define("parseFloat".to_string(), Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
            let raw = a.first().map(|v| v.to_string()).unwrap_or_default();
            let mut end = 0;
            for (i, c) in raw.char_indices() {
                if c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | 'e' | 'E') { end = i + c.len_utf8(); }
                else { break; }
            }
            Ok(Value::Number(raw[..end].parse::<f64>().unwrap_or(f64::NAN)))
        })))));
        // escape/unescape: legacy percent-encoding globals (still used by some bundles).
        self.global.borrow_mut().define("escape".to_string(), Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
            let s = a.first().map(|v| v.to_string()).unwrap_or_default();
            let mut out = String::new();
            for b in s.bytes() {
                let c = b as char;
                if c.is_ascii_alphanumeric() || matches!(c, '@' | '*' | '_' | '+' | '-' | '.' | '/') {
                    out.push(c);
                } else {
                    out.push('%');
                    out.push_str(&format!("{:02X}", b));
                }
            }
            Ok(Value::string(out))
        })))));
        self.global.borrow_mut().define("unescape".to_string(), Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
            let s = a.first().map(|v| v.to_string()).unwrap_or_default();
            let bytes = s.as_bytes();
            let mut out: Vec<u8> = Vec::new();
            let mut i = 0;
            while i < bytes.len() {
                if bytes[i] == b'%' && i + 5 < bytes.len() && bytes[i + 1] == b'u' {
                    if let Ok(cp) = u32::from_str_radix(&s[i + 2..i + 6], 16) {
                        if let Some(ch) = char::from_u32(cp) { let mut buf = [0u8; 4]; out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes()); i += 6; continue; }
                    }
                } else if bytes[i] == b'%' && i + 2 < bytes.len() {
                    if let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16) { out.push(b); i += 3; continue; }
                }
                out.push(bytes[i]);
                i += 1;
            }
            Ok(Value::string(String::from_utf8_lossy(&out).into_owned()))
        })))));
        self.global.borrow_mut().define("isNaN".to_string(), Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
            Ok(Value::Bool(a.first().map(|v| v.to_number().is_nan()).unwrap_or(true)))
        })))));
        self.global.borrow_mut().define("NaN".to_string(), Value::Number(f64::NAN));
        self.global.borrow_mut().define("Infinity".to_string(), Value::Number(f64::INFINITY));
        self.global.borrow_mut().define("undefined".to_string(), Value::Undefined);
        self.global.borrow_mut().define("isNaN".to_string(), Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| Ok(Value::Bool(a.first().map(|v| v.to_number().is_nan()).unwrap_or(true))))))));
        self.global.borrow_mut().define("isFinite".to_string(), Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| Ok(Value::Bool(a.first().map(|v| v.to_number().is_finite()).unwrap_or(false))))))));
    }

    /// URI encoding/decoding globals, `btoa`/`atob`.
    fn install_uri_globals(&mut self) {
        self.global.borrow_mut().define("encodeURIComponent".to_string(), Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
            Ok(Value::string(uri_encode(&a.first().map(|v| v.to_string()).unwrap_or_default(), true)))
        })))));
        self.global.borrow_mut().define("decodeURIComponent".to_string(), Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
            Ok(Value::string(uri_decode(&a.first().map(|v| v.to_string()).unwrap_or_default(), true)))
        })))));
        self.global.borrow_mut().define("encodeURI".to_string(), Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
            Ok(Value::string(uri_encode(&a.first().map(|v| v.to_string()).unwrap_or_default(), false)))
        })))));
        self.global.borrow_mut().define("decodeURI".to_string(), Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
            Ok(Value::string(uri_decode(&a.first().map(|v| v.to_string()).unwrap_or_default(), false)))
        })))));
        self.global.borrow_mut().define("btoa".to_string(), Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
            Ok(Value::string(b64_encode(&a.first().map(|v| v.to_string()).unwrap_or_default().into_bytes())))
        })))));
        self.global.borrow_mut().define("atob".to_string(), Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
            let s = a.first().map(|v| v.to_string()).unwrap_or_default();
            Ok(Value::string(String::from_utf8_lossy(&b64_decode(&s)).into_owned()))
        })))));
    }

    /// `queueMicrotask` and the `requestIdleCallback` stub that runs its
    /// callback immediately.
    fn install_task_globals(&mut self) {
        // queueMicrotask: queues a microtask to run after the current script.
        self.global.borrow_mut().define("queueMicrotask".to_string(), Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|it, _t, a| {
            let cb = a.first().cloned().unwrap_or(Value::Undefined);
            it.enqueue(Box::new(move |i| {
                i.invoke(Value::Undefined, cb.clone(), Vec::new())?;
                Ok(())
            }));
            Ok(Value::Undefined)
        })))));
        // requestIdleCallback: stub that runs the callback immediately.
        self.global.borrow_mut().define("requestIdleCallback".to_string(), Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|it, _t, a| {
            let cb = a.first().cloned().unwrap_or(Value::Undefined);
            let _ = it.invoke(Value::Undefined, cb.clone(), Vec::new());
            Ok(Value::Undefined)
        })))));
    }

    /// Streams queuing strategies (react-dom pulls these in transitively).
    ///
    /// TextEncoder/TextDecoder are installed by `install_object`
    /// (`runtime/builtins/object.rs`); this module must not define them a
    /// second time.
    fn install_queuing_strategies(&mut self) {
        for name in ["ByteLengthQueuingStrategy", "CountQueuingStrategy"] {
            let is_byte = name == "ByteLengthQueuingStrategy";
            let ctor = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                move |_i, _t, a| {
                    let init = a.first().cloned().unwrap_or_else(Value::object);
                    let hwm = if let Value::Object(o) = &init {
                        o.borrow()
                            .get("highWaterMark")
                            .cloned()
                            .unwrap_or(Value::Number(0.0))
                    } else {
                        Value::Number(0.0)
                    };
                    let inst = Value::object();
                    inst.as_object().borrow_mut().set("highWaterMark", hwm);
                    // `size`: byte-length uses byteLength, count uses 1.
                    inst.as_object().borrow_mut().set(
                        "size",
                        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |_i2, _t2, b| {
                                if is_byte {
                                    let v = b.first().cloned().unwrap_or(Value::Undefined);
                                    let n = if let Value::Object(o) = &v {
                                        o.borrow().get("byteLength").cloned().unwrap_or(Value::Number(0.0)).to_number()
                                    } else {
                                        0.0
                                    };
                                    Ok(Value::Number(n))
                                } else {
                                    Ok(Value::Number(1.0))
                                }
                            },
                        )))),
                    );
                    Ok(inst)
                },
            ))));
            self.global.borrow_mut().define(name.to_string(), ctor);
        }
    }

    /// `MutationObserver` — DOM "Mutation observers" module.
    fn install_mutation_observer(&mut self) {
        let mo_ctor = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|it, _t, a| {
            let Some(cb) = a.first().cloned() else {
                return Err(Error::new("TypeError: MutationObserver requires a callback"));
            };
            if !matches!(cb, Value::Function(_)) {
                return Err(Error::new("TypeError: MutationObserver callback must be a function"));
            }
            let inst = Value::object();
            inst.as_object().borrow_mut().set("_records", Value::array(Vec::new()));
            inst.as_object().borrow_mut().set("_observed", Value::array(Vec::new()));
            inst.as_object().borrow_mut().set("_cb", cb);
            // Which document registered this observer. The registry is per
            // thread and node ids collide across documents, so delivery and the
            // drain both compare it: an observer whose document is gone can
            // never match a later document's node.
            let page = it.page_identity();
            inst.as_object()
                .borrow_mut()
                .set("_page", Value::Number(page as f64));

            let inst_cb = inst.clone();
            let inst_reg = inst.clone();
            inst.as_object().borrow_mut().set("observe", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                move |_i, _t, a| mutation_observe(&inst_cb, &inst_reg, &a),
            )))));

            let inst_disc = inst.clone();
            inst.as_object().borrow_mut().set(
                "disconnect",
                Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, _t, _a| {
                    // Stop observing and drop any queued (not yet delivered) records.
                    if let Some(Value::Object(observed)) = inst_disc.as_object().borrow().get("_observed").cloned() {
                        observed.borrow_mut().elements.clear();
                    }
                    if let Some(Value::Object(r)) = inst_disc.as_object().borrow().get("_records").cloned() {
                        r.borrow_mut().elements.clear();
                    }
                    let ptr = Rc::as_ptr(inst_disc.as_object()) as usize;
                    MUTATION_OBSERVERS.with(|m| {
                        m.borrow_mut().retain(|o| match o {
                            Value::Object(x) => Rc::as_ptr(x) as usize != ptr,
                            _ => true,
                        });
                    });
                    PENDING_MUTATION_OBSERVERS.with(|m| {
                        m.borrow_mut().retain(|o| match o {
                            Value::Object(x) => Rc::as_ptr(x) as usize != ptr,
                            _ => true,
                        });
                    });
                    Ok(Value::Undefined)
                })))),
            );

            inst.as_object().borrow_mut().set(
                "takeRecords",
                Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, this, _a| {
                    if let Value::Object(o) = this {
                        if let Some(Value::Object(r)) = o.borrow().get("_records").cloned() {
                            let out = r.borrow_mut().elements.drain(..).collect::<Vec<_>>();
                            return Ok(Value::array(out));
                        }
                    }
                    Ok(Value::array(Vec::new()))
                })))),
            );

            Ok(inst)
        }))));
        self.global.borrow_mut().define("MutationObserver".to_string(), mo_ctor);
    }

    /// `structuredClone` (a deep copy of plain objects and arrays) and
    /// `crypto.randomUUID`.
    fn install_clone_and_crypto(&mut self) {
        // structuredClone: minimal structured clone (deep copy for plain objects/arrays).
        self.global.borrow_mut().define("structuredClone".to_string(), Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|it, _t, a| {
            let v = a.first().cloned().unwrap_or(Value::Undefined);
            Ok(structured_clone_value(it, &v))
        })))));
        // crypto.randomUUID
        let crypto = Value::object();
        crypto.as_object().borrow_mut().set("randomUUID", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, _a| {
            let n = uuid_random_u64();
            Ok(Value::string(format!("{:08x}-{:04x}-{:04x}-{:04x}-{:012x}", n >> 32, (n >> 16) as u32 as u16 as u64, (n >> 8) as u32 as u16 as u64, n as u16 as u64, n & 0xFFFFFFFFFFFF)))
        })))));
        self.global.borrow_mut().define("crypto".to_string(), crypto);
    }

    /// `Function(body)` or `Function(param, ..., body)`: the last argument is
    /// the function body; preceding arguments are param names. `Function()`
    /// (no args) yields an empty body.
    ///
    /// `Error.captureStackTrace` (V8) is not provided; native-function statics
    /// aren't modeled here. Bundles that call it are rare.
    fn install_function_ctor(&mut self) {
        let function_ctor = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |it, _this, args| {
            // Each argument is ToString()d, as the spec says: a compiler hands
            // the generated body as an object with its own `toString` (a
            // SourceNode), and `[object Object]` is not a body.
            let mut src_args: Vec<String> = Vec::with_capacity(args.len());
            for a in &args {
                src_args.push(it.to_primitive(a, true)?.to_string());
            }
            // A `#!` line is only legal at the start of a Script or a Module,
            // never in a Function constructor's parameters or body.
            if src_args.iter().any(|a| a.starts_with("#!")) {
                return Err(Error::new("SyntaxError: a hashbang is not allowed here"));
            }
            let (params, body) = if src_args.is_empty() {
                (Vec::new(), String::new())
            } else {
                let last = src_args.len() - 1;
                (src_args[..last].to_vec(), src_args[last].clone())
            };
            let params_src = params.join(", ");
            let source = format!("function __fn__({params_src}) {{ {body} }}");
            let program = crate::parse(&source).map_err(|e| Error::new(
                if crate::debug_str!("SF_DEBUG_FUNCTION").is_some() {
                    format!("Function: {e}\n--- source ---\n{source}\n--- end ---")
                } else {
                    format!("Function: {e}")
                },
            ))?;
            let (params, body) = match program.body.into_iter().next() {
                Some(Stmt::FunctionDecl { params, body, .. }) => (params, body),
                _ => return Err(Error::new("Function: failed to parse body")),
            };
            let strict = crate::runtime::body_is_strict(&body);
            let f = Value::Function(crate::runtime::gc::function(Function::User {
                name: None,
                params,
                body,
                closure: it.global().clone(),
                this: None,
                async_: false,
                generator: false,
                strict,
            }));
            Ok(f)
        }))));
        self.global.borrow_mut().define("Function".to_string(), function_ctor.clone());
        // `Function.prototype.call`/`apply`/`bind` are function values on the
        // prototype object, not only members of one function value. Core-js
        // builds its call helper as `Function.prototype.call.bind(...)`
        // (Vue's bundle runs that at startup), so a read on the prototype
        // object must answer the generic form, where `this` is the target.
        if let Value::Function(f) = &function_ctor {
            let proto = crate::runtime::proto::fn_proto_get_or_create(f);
            let set = |name: &str, v: Value| proto.as_object().borrow_mut().set(name, v);
            set("call", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|it, target, a| {
                let this_arg = a.first().cloned().unwrap_or(Value::Undefined);
                let rest: Vec<Value> = a.iter().skip(1).cloned().collect();
                it.invoke(this_arg, target, rest)
            })))));
            set("apply", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|it, target, a| {
                let this_arg = a.first().cloned().unwrap_or(Value::Undefined);
                it.invoke(this_arg, target, apply_args(a.get(1)))
            })))));
            set("bind", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_it, target, a| {
                let bound_this = a.first().cloned().unwrap_or(Value::Undefined);
                let bound_args: Vec<Value> = a.iter().skip(1).cloned().collect();
                Ok(Value::Function(crate::runtime::gc::function(Function::Bound {
                    target,
                    this: bound_this,
                    args: bound_args,
                })))
            }))))); 
        }
    }
}

/// The list `Function.prototype.apply` spreads: an array's elements, or an
/// array-like object's indexed properties up to `length`.
fn apply_args(arg: Option<&Value>) -> Vec<Value> {
    match arg {
        Some(Value::Object(o)) => {
            let o = o.borrow();
            if o.is_array {
                return o.elements.clone();
            }
            let len = o.get("length").map(|v| v.to_number()).unwrap_or(0.0).max(0.0) as usize;
            (0..len)
                .map(|i| o.get(&i.to_string()).cloned().unwrap_or(Value::Undefined))
                .collect()
        }
        _ => Vec::new(),
    }
}

/// An `Error`-family constructor. The object it builds carries the `Error`
/// class (so `Object.prototype.toString` answers `[object Error]` for every
/// kind), the `name` of its kind, and the prototype of that kind (`Error.prototype`
/// for `Error`, a subclass prototype that inherits from it otherwise).
fn error_ctor_value(kind: &str, proto: Value) -> Value {
    let kind = kind.to_string();
    Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |it, this, a| {
        let message = a.first().map(|v| v.to_string()).unwrap_or_default();
        let errstack = crate::debug_str!("SF_DEBUG_ERRSTACK");
        let dump = errstack.is_some()
            && (errstack == Some("all")
                || message.contains("#438")
                || message.contains("#423")
                || message.contains("#418"));
        if dump {
            let stack = it.stack_frames(20).join("\n    ");
            eprintln!("ERRSTACK [{}] msg={:?}\n    {}", kind, message, stack);
        }
        // `class X extends Error { constructor(m){ super(m) } }` desugars to
        // `Error.apply(this, [m])`, so the constructor must also install its
        // state on the receiver: the derived instance is what the program reads
        // `message` and `stack` from (Angular's `RuntimeError` keeps a `code`
        // and loses the text otherwise). Only a fresh object that already sits
        // on this kind's prototype chain is filled in place; a plain
        // `Error(msg)` and `Error.call(someOtherObject, msg)` still build a new
        // error.
        let derived = match (&this, &proto) {
            (Value::Object(o), Value::Object(p)) if o.borrow().keys().is_empty() => {
                let mut cur = o.borrow().proto.clone();
                let mut found = false;
                let mut hops = 0;
                while let Some(Value::Object(node)) = cur {
                    if Rc::ptr_eq(&node, p) {
                        found = true;
                        break;
                    }
                    cur = node.borrow().proto.clone();
                    hops += 1;
                    if hops > 64 {
                        break;
                    }
                }
                found
            }
            _ => false,
        };
        let obj = if derived { this.clone() } else { Value::object() };
        if let Value::Object(o) = &obj {
            let mut o = o.borrow_mut();
            if !derived {
                o.class = "Error".to_string();
                o.proto = Some(proto.clone());
            }
            o.set("name", Value::string(kind.clone()));
            o.set("message", Value::string(message.clone()));
            // V8-style `stack` string (React's error formatter reads
            // `error.stack.trim()`); a name+message line suffices.
            o.set("stack", Value::string(format!("{}: {}", kind, message)));
        }
        Ok(obj)
    }))))
}

/// A regex object: the marker every regex-aware method looks for, plus the
/// properties JS exposes. `exec`/`test`/`toString` come from `member.rs`, so a
/// literal built by the parser and a constructed one answer identically.
fn regexp_object(source: String, flags: String) -> Value {
    let obj = Value::object();
    if let Value::Object(o) = &obj {
        let mut b = o.borrow_mut();
        b.class = "RegExp".to_string();
        b.set("__isRegExp", Value::Bool(true));
        b.set("source", Value::string(source));
        b.set("flags", Value::string(flags));
        b.set("lastIndex", Value::Number(0.0));
    }
    obj
}
