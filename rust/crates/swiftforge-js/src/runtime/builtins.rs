//! Global/builtin installation (Math, JSON, Date, Object, Set/Map, URLSearchParams).
//!
//! Split out of runtime.rs. These are `Interpreter` methods; `pub(crate)` so
//! `new()` in the parent module can call `install_builtins`. They access the
//! parent module's private free helpers and `Interpreter` fields directly.

use std::cell::RefCell;
use std::rc::Rc;

use crate::value::{Function, Object, Value};
use crate::ast::Stmt;
use crate::error::Error;

thread_local! {
    /// Prototype objects for the Fetch `Headers`/`Response` globals, so
    /// `instanceof` (which walks the proto chain against
    /// `fn_proto_get_or_create(ctor)`) recognises constructed instances.
    static HEADERS_PROTO: RefCell<Option<Value>> = const { RefCell::new(None) };
    static RESPONSE_PROTO: RefCell<Option<Value>> = const { RefCell::new(None) };
}
use crate::runtime::{
    Env, Interpreter, Scope,
    SYMBOL_CTOR, MUTATION_OBSERVERS, PENDING_MUTATION_OBSERVERS,
    make_symbol, object_symbols, uri_encode, uri_decode, b64_encode, b64_decode,
    structured_clone_value, uuid_random_u64,
    store_set_add, store_set_has, store_set_delete, store_set_size,
    map_set, map_get, map_pos, percent_decode,
    json_stringify, json_parse, date_to_string, parse_date_string,
    ms_to_iso_string, ms_to_utc_string, utc_date_to_ms, local_date_to_ms,
    ms_to_utc_year, ms_to_utc_month, ms_to_utc_date, ms_to_utc_hours,
    ms_to_utc_minutes, ms_to_utc_seconds, ms_to_utc_milliseconds,
    ms_to_local_year, ms_to_local_month, ms_to_local_date, ms_to_local_hours,
    ms_to_local_minutes, ms_to_local_seconds, ms_to_local_milliseconds,
    ms_to_utc_day, ms_to_local_day,
    set_fn_prop, fn_proto_get_or_create, object_keys, object_values,
    array_ctor, primitive_ctor, to_property_key, FN_PROPS,
};

impl<'a> Interpreter<'a> {

    pub(crate)     fn install_builtins(&mut self) {
        // Promise constructor: new Promise(executor); executor(resolve, reject)
        // is invoked synchronously.
        let promise_ctor = Value::Function(Rc::new(Function::Native(Box::new(
            |it, _this, args| {
                let executor = args.first().cloned().unwrap_or(Value::Undefined);
                let promise = it.new_promise();
                let resolve = {
                    let p = promise.clone();
                    Value::Function(Rc::new(Function::Native(Box::new(move |it2, _t, a| {
                        let v = a.first().cloned().unwrap_or(Value::Undefined);
                        it2.resolve_promise(p.clone(), v).map(|_| Value::Undefined)
                    }))))
                };
                let reject = {
                    let p = promise.clone();
                    Value::Function(Rc::new(Function::Native(Box::new(move |it2, _t, a| {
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
        self.global
            .borrow_mut()
            .define("Promise".to_string(), promise_ctor);

        self.install_math();
        self.install_json();
        self.install_date();
        self.install_object();
        self.install_url_search_params();
        self.install_set_map();
        self.install_fetch_primitives();
        // Error constructors: used by real suite code for validation errors.
        // Each subclass produces an object with the matching `name`.
        for name in [
            "Error", "TypeError", "ReferenceError", "RangeError", "SyntaxError",
            "EvalError", "URIError",
        ] {
            let error_name = name.to_string();
            let error_ctor = Value::Function(Rc::new(Function::Native(Box::new(
                move |it, _t, a| {
                    let message = a.first().map(|v| v.to_string()).unwrap_or_default();
                    let errstack = crate::debug_str!("SF_DEBUG_ERRSTACK");
                    let dump = errstack.is_some()
                        && (errstack == Some("all")
                            || message.contains("#438")
                            || message.contains("#423")
                            || message.contains("#418"));
                    if dump {
                        let stack = it
                            .call_stack
                            .iter()
                            .rev()
                            .take(20)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join("\n    ");
                        eprintln!("ERRSTACK [{}] msg={:?}\n    {}", error_name, message, stack);
                    }
                    let obj = Value::object();
                    if let Value::Object(o) = &obj {
                        o.borrow_mut().set("name", Value::string(error_name.clone()));
                        o.borrow_mut().set("message", Value::string(message.clone()));
                        // V8-style `stack` string (React's error formatter reads
                        // `error.stack.trim()`); a name+message line suffices.
                        o.borrow_mut().set(
                            "stack",
                            Value::string(format!("{}: {}", error_name, message)),
                        );
                    }
                    Ok(obj)
                },
            ))));
            self.global.borrow_mut().define(name.to_string(), error_ctor);
        }
        // Symbol: first-class JS symbols (`typeof s === "symbol"`, unique identity,
        // `Symbol.for` global registry, well-known symbols).
        let symbol_ctor = Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
            let desc = match a.first() {
                None | Some(Value::Undefined) => None,
                Some(v) => Some(v.to_string()),
            };
            Ok(make_symbol(desc))
        }))));
        if let Value::Function(f) = &symbol_ctor {
            SYMBOL_CTOR.with(|c| c.set(Rc::as_ptr(f) as usize));
        }
        self.global.borrow_mut().define("Symbol".to_string(), symbol_ctor);
        self.global.borrow_mut().define("parseInt".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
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
        self.global.borrow_mut().define("parseFloat".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
            let raw = a.first().map(|v| v.to_string()).unwrap_or_default();
            let mut end = 0;
            for (i, c) in raw.char_indices() {
                if c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | 'e' | 'E') { end = i + c.len_utf8(); }
                else { break; }
            }
            Ok(Value::Number(raw[..end].parse::<f64>().unwrap_or(f64::NAN)))
        })))));
        // escape/unescape: legacy percent-encoding globals (still used by some bundles).
        self.global.borrow_mut().define("escape".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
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
        self.global.borrow_mut().define("unescape".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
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
        self.global.borrow_mut().define("isNaN".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
            Ok(Value::Bool(a.first().map(|v| v.to_number().is_nan()).unwrap_or(true)))
        })))));
        self.global.borrow_mut().define("NaN".to_string(), Value::Number(f64::NAN));
        self.global.borrow_mut().define("Infinity".to_string(), Value::Number(f64::INFINITY));
        self.global.borrow_mut().define("undefined".to_string(), Value::Undefined);
        self.global.borrow_mut().define("isNaN".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| Ok(Value::Bool(a.first().map(|v| v.to_number().is_nan()).unwrap_or(true))))))));
        self.global.borrow_mut().define("isFinite".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| Ok(Value::Bool(a.first().map(|v| v.to_number().is_finite()).unwrap_or(false))))))));
        // URI encoding/decoding globals.
        self.global.borrow_mut().define("encodeURIComponent".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
            Ok(Value::string(uri_encode(&a.first().map(|v| v.to_string()).unwrap_or_default(), true)))
        })))));
        self.global.borrow_mut().define("decodeURIComponent".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
            Ok(Value::string(uri_decode(&a.first().map(|v| v.to_string()).unwrap_or_default(), true)))
        })))));
        self.global.borrow_mut().define("encodeURI".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
            Ok(Value::string(uri_encode(&a.first().map(|v| v.to_string()).unwrap_or_default(), false)))
        })))));
        self.global.borrow_mut().define("decodeURI".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
            Ok(Value::string(uri_decode(&a.first().map(|v| v.to_string()).unwrap_or_default(), false)))
        })))));
        self.global.borrow_mut().define("btoa".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
            Ok(Value::string(b64_encode(&a.first().map(|v| v.to_string()).unwrap_or_default().into_bytes())))
        })))));
        self.global.borrow_mut().define("atob".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
            let s = a.first().map(|v| v.to_string()).unwrap_or_default();
            Ok(Value::string(String::from_utf8_lossy(&b64_decode(&s)).into_owned()))
        })))));
        // queueMicrotask: queues a microtask to run after the current script.
        self.global.borrow_mut().define("queueMicrotask".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|it, _t, a| {
            let cb = a.first().cloned().unwrap_or(Value::Undefined);
            it.enqueue(Box::new(move |i| {
                i.invoke(Value::Undefined, cb.clone(), Vec::new())?;
                Ok(())
            }));
            Ok(Value::Undefined)
        })))));
        // requestIdleCallback: stub that runs the callback immediately.
        self.global.borrow_mut().define("requestIdleCallback".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|it, _t, a| {
            let cb = a.first().cloned().unwrap_or(Value::Undefined);
            let _ = it.invoke(Value::Undefined, cb.clone(), Vec::new());
            Ok(Value::Undefined)
        })))));
        // TextEncoder: minimal UTF-8 encoder constructor.
        let te = Value::Function(Rc::new(Function::Native(Box::new(|_it, _t, _a| {
            let inst = Value::object();
            inst.as_object().borrow_mut().set("encode", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                let s = a.first().map(|v| v.to_string()).unwrap_or_default();
                let bytes: Vec<Value> = s.bytes().map(|b| Value::Number(b as f64)).collect();
                Ok(Value::array(bytes))
            })))));
            Ok(inst)
        }))));
        self.global.borrow_mut().define("TextEncoder".to_string(), te);
        // Streams queuing strategies (react-dom pulls these in transitively).
        for name in ["ByteLengthQueuingStrategy", "CountQueuingStrategy"] {
            let is_byte = name == "ByteLengthQueuingStrategy";
            let ctor = Value::Function(Rc::new(Function::Native(Box::new(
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
                        Value::Function(Rc::new(Function::Native(Box::new(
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
        crate::url::install(self);
        // MutationObserver — DOM "Mutation observers" module.
        let mo_ctor = Value::Function(Rc::new(Function::Native(Box::new(|_it, _t, a| {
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

            let inst_cb = inst.clone();
            let inst_reg = inst.clone();
            inst.as_object().borrow_mut().set("observe", Value::Function(Rc::new(Function::Native(Box::new(
                move |_i, _t, a| {
                    let Some(target) = a.first().cloned() else {
                        return Err(Error::new("TypeError: MutationObserver.observe requires a target"));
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
                    let attributes =
                        flag("attributes") || attr_old || !matches!(attr_filter, Value::Undefined);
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
                },
            )))));

            let inst_disc = inst.clone();
            inst.as_object().borrow_mut().set(
                "disconnect",
                Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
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
                Value::Function(Rc::new(Function::Native(Box::new(|_i, this, _a| {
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

        // structuredClone: minimal structured clone (deep copy for plain objects/arrays).
        self.global.borrow_mut().define("structuredClone".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|it, _t, a| {
            let v = a.first().cloned().unwrap_or(Value::Undefined);
            Ok(structured_clone_value(it, &v))
        })))));
        // crypto.randomUUID
        let crypto = Value::object();
        crypto.as_object().borrow_mut().set("randomUUID", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
            let n = uuid_random_u64();
            Ok(Value::string(format!("{:08x}-{:04x}-{:04x}-{:04x}-{:012x}", n >> 32, (n >> 16) as u32 as u16 as u64, (n >> 8) as u32 as u16 as u64, n as u16 as u64, n & 0xFFFFFFFFFFFF)))
        })))));
        self.global.borrow_mut().define("crypto".to_string(), crypto);
        // Intl: minimal stub (collator, etc. not needed for framework bundles).
        let intl = Value::object();
        for name in ["Collator", "NumberFormat", "DateTimeFormat"] {
            intl.as_object().borrow_mut().set(name, Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::object()))))));
        }
        self.global.borrow_mut().define("Intl".to_string(), intl);
        // `Error.captureStackTrace` (V8) is not provided; native-function statics
        // aren't modeled here. Bundles that call it are rare.
        // `Function` constructor: Function(body) or Function(param, ..., body).
        // The last argument is the function body; preceding arguments are param names.
        // `Function()` (no args) yields an empty body.
        let function_ctor = Value::Function(Rc::new(Function::Native(Box::new(move |it, _this, args| {
            let src_args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            let (params, body) = if src_args.is_empty() {
                (Vec::new(), String::new())
            } else {
                let last = src_args.len() - 1;
                (src_args[..last].to_vec(), src_args[last].clone())
            };
            let params_src = params.join(", ");
            let source = format!("function __fn__({params_src}) {{ {body} }}");
            let program = crate::parse(&source)
                .map_err(|e| Error::new(format!("Function: {e}")))?;
            let (params, body) = match program.body.into_iter().next() {
                Some(Stmt::FunctionDecl { params, body, .. }) => (params, body),
                _ => return Err(Error::new("Function: failed to parse body")),
            };
            let f = Value::Function(Rc::new(Function::User {
                name: None,
                params,
                body: Rc::new(body),
                closure: it.global.clone(),
                this: None,
                async_: false,
            }));
            Ok(f)
        }))));
        self.global.borrow_mut().define("Function".to_string(), function_ctor);
    }

/// Get the element list from a Set (its `__store`) or an array.
fn set_elements(v: &Value) -> Vec<Value> {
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
fn set_new(elements: Vec<Value>) -> Value {
    let obj = Value::object();
    let store = Value::array(Vec::new());
    for v in elements { store_set_add(&store, v); }
    obj.as_object().borrow_mut().set("__store", store.clone());
    let s = store.clone();
    obj.as_object().borrow_mut().set("add", Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
        if let Some(v)=a.first().cloned() { store_set_add(&s, v); }
        Ok(Value::Undefined)
    })))));
    let s = store.clone();
    obj.as_object().borrow_mut().set("has", Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
        let v = a.first().cloned().unwrap_or(Value::Undefined);
        Ok(Value::Bool(store_set_has(&s, &v)))
    })))));
    let s = store.clone();
    obj.as_object().borrow_mut().set("delete", Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
        let v = a.first().cloned().unwrap_or(Value::Undefined);
        store_set_delete(&s, &v);
        Ok(Value::Undefined)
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
    obj.as_object().borrow_mut().set("size", Value::Number(store_set_size(&s) as f64));
    obj
}

    pub(crate)     fn install_set_map(&mut self) {
        // Minimal Set
        let set_ctor = Value::Function(Rc::new(Function::Native(Box::new(|_it, _t, args| {
            let seed = match args.first() {
                Some(Value::Object(o)) if o.borrow().is_array => o.borrow().elements.clone(),
                _ => Vec::new(),
            };
            Ok(Self::set_new(seed))
        }))));
        self.global.borrow_mut().define("Set".to_string(), set_ctor);

        // Minimal Map
        let map_ctor = Value::Function(Rc::new(Function::Native(Box::new(|_it, _t, args| {
            let obj = Value::object();
            let keys = Value::array(Vec::new());
            let vals = Value::array(Vec::new());
            obj.as_object().borrow_mut().set("__keys", keys.clone());
            obj.as_object().borrow_mut().set("__vals", vals.clone());
            if let Some(Value::Object(o)) = args.first() {
                // assume array of [k,v]
                for pair in o.borrow().elements.clone() {
                    if let Value::Object(p)=&pair { let p=p.borrow(); if p.elements.len()>=2 { map_set(&keys,&vals,p.elements[0].clone(),p.elements[1].clone()); } }
                }
            }
            let k = keys.clone(); let v = vals.clone();
            obj.as_object().borrow_mut().set("set", Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
                let key=a.first().cloned().unwrap_or(Value::Undefined); let val=a.get(1).cloned().unwrap_or(Value::Undefined);
                map_set(&k,&v,key,val); Ok(Value::Undefined)
            })))));
            let k = keys.clone(); let v = vals.clone();
            obj.as_object().borrow_mut().set("get", Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
                let key=a.first().cloned().unwrap_or(Value::Undefined);
                Ok(map_get(&k,&v,&key).unwrap_or(Value::Undefined))
            })))));
            let k = keys.clone();
            obj.as_object().borrow_mut().set("has", Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
                let key=a.first().cloned().unwrap_or(Value::Undefined);
                Ok(Value::Bool(map_pos(&k,&key).is_some()))
            })))));
            let k = keys.clone(); let v = vals.clone();
            obj.as_object().borrow_mut().set("delete", Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
                let key=a.first().cloned().unwrap_or(Value::Undefined);
                if let Some(i)=map_pos(&k,&key){ k.as_object().borrow_mut().elements.remove(i); v.as_object().borrow_mut().elements.remove(i); }
                Ok(Value::Undefined)
            })))));
            let k = keys.clone(); let v = vals.clone();
            obj.as_object().borrow_mut().set("keys", Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,_a| {
                Ok(Value::array(k.as_object().borrow().elements.clone()))
            })))));
            let k = keys.clone(); let v = vals.clone();
            obj.as_object().borrow_mut().set("values", Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,_a| {
                Ok(Value::array(v.as_object().borrow().elements.clone()))
            })))));
            let k = keys.clone(); let v = vals.clone();
            obj.as_object().borrow_mut().set("entries", Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,_a| {
                let kb = k.as_object().borrow(); let vb = v.as_object().borrow();
                let out: Vec<Value> = kb.elements.iter().cloned().zip(vb.elements.iter().cloned()).map(|(kk,vv)| Value::array(vec![kk,vv])).collect();
                Ok(Value::array(out))
            })))));
            let k = keys.clone(); let v = vals.clone();
            let obj_fe = obj.clone();
            obj.as_object().borrow_mut().set("forEach", Value::Function(Rc::new(Function::Native(Box::new(move |it,_t,a| {
                let cb = a.first().cloned().unwrap_or(Value::Undefined);
                let this_arg = a.get(1).cloned().unwrap_or(Value::Undefined);
                let kb = k.as_object().borrow().elements.clone(); let vb = v.as_object().borrow().elements.clone();
                for (kk,vv) in kb.into_iter().zip(vb.into_iter()) {
                    it.invoke(this_arg.clone(), cb.clone(), vec![vv, kk, obj_fe.clone()])?;
                }
                Ok(Value::Undefined)
            })))));
            let k = keys.clone();
            obj.as_object().borrow_mut().set("size", Value::Number(k.as_object().borrow().elements.len() as f64));
            Ok(obj)
        }))));
        self.global.borrow_mut().define("Map".to_string(), map_ctor);
    }

    pub(crate)     fn install_url_search_params(&mut self) {
        let ctor = Value::Function(Rc::new(Function::Native(Box::new(|_it, _t, args| {
            let obj = Value::object();
            // Build a query-pair map.
            let pairs = Value::object();
            let init = args.first().cloned().unwrap_or(Value::Undefined);
            match &init {
                Value::String(qs) => {
                    let q = qs.trim_start_matches('?').to_string();
                    for part in q.split('&') {
                        if part.is_empty() { continue; }
                        let mut kv = part.splitn(2, '=');
                        let k = percent_decode(kv.next().unwrap_or(""));
                        let v = percent_decode(kv.next().unwrap_or(""));
                        pairs.as_object().borrow_mut().set(&k, Value::string(v));
                    }
                }
                Value::Object(o) => {
                    let o = o.borrow();
                    for (k, v) in o.ordered() { pairs.as_object().borrow_mut().set(&k, Value::string(v.to_string())); }
                }
                _ => {}
            }
            // store
            obj.as_object().borrow_mut().set("__pairs", pairs.clone());
            // methods
            let pairs_get = pairs.clone();
            obj.as_object().borrow_mut().set("get", Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
                let k = a.first().map(|v| v.to_string()).unwrap_or_default();
                let got = pairs_get.as_object().borrow().get(&k).cloned().unwrap_or(Value::Null);
                Ok(got)
            })))));
            let pairs_has = pairs.clone();
            obj.as_object().borrow_mut().set("has", Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
                let k = a.first().map(|v| v.to_string()).unwrap_or_default();
                Ok(Value::Bool(pairs_has.as_object().borrow().get(&k).is_some()))
            })))));
            let pairs_del = pairs.clone();
            obj.as_object().borrow_mut().set("delete", Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
                let k = a.first().map(|v| v.to_string()).unwrap_or_default();
                let mut p = pairs_del.as_object().borrow_mut();
                p.delete(&k);
                Ok(Value::Undefined)
            })))));
            let pairs_keys = pairs.clone();
            obj.as_object().borrow_mut().set("keys", Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,_a| {
                let p = pairs_keys.as_object().borrow();
                let ks: Vec<Value> = p.keys().into_iter().map(Value::string).collect();
                Ok(Value::array(ks))
            })))));
            let pairs_tos = pairs.clone();
            obj.as_object().borrow_mut().set("toString", Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,_a| {
                let p = pairs_tos.as_object().borrow();
                let mut parts: Vec<String> = Vec::new();
                for (k, v) in p.ordered() { parts.push(format!("{}={}", k, v.to_string())); }
                Ok(Value::string(parts.join("&")))
            })))));
            Ok(obj)
        }))));
        self.global.borrow_mut().define("URLSearchParams".to_string(), ctor);

        // Dynamic import(spec): returns a Promise that resolves to the module
        // namespace. The module source is resolved against the current module
        // URL and fetched on demand (modulepreload / http). This is what lets
        // code-split chunks (e.g. TanStack route chunks) load at runtime, which
        // streaming hydration depends on to resolve the router promise.
        let import_fn = Value::Function(Rc::new(Function::Native(Box::new(
            |it, _this, args| {
                let spec = args.first().map(|v| v.to_string()).unwrap_or_default();
                let resolved = it.resolve_specifier(&spec);
                let promise = it.new_promise();
                let source = it
                    .ctx
                    .get_module_source(&resolved)
                    .or_else(|| it.ctx.get_module_source(&spec));
                if crate::debug_flag!("SF_DEBUG_IMPORT") {
                    eprintln!("IMPORT spec={:?} resolved={:?} curmod={:?} found={}", spec, resolved, it.current_module, source.is_some());
                }
                match source {
                    Some(src) => {
                        let prev = it.current_module.replace(resolved.clone());
                        let r = it.eval_module_cached(&src, &resolved);
                        it.current_module = prev;
                        match r {
                            Ok(exports) => it.resolve_promise(promise.clone(), exports)?,
                            Err(e) => it.reject_promise(promise.clone(), Value::string(e.to_string()))?,
                        }
                    }
                    None => {
                        it.reject_promise(
                            promise.clone(),
                            Value::string(format!("TypeError: module not found: {spec}")),
                        )?;
                    }
                }
                Ok(Value::Promise(promise))
            },
        ))));
        self.global.borrow_mut().define("import".to_string(), import_fn);
    }

    /// Fetch API primitives: `Headers` and `Response`.
    ///
    /// TanStack Start's server-function RPC and redirect handling construct
    /// `new Response(null, {status, headers})` and test `x instanceof Response`
    /// / `x instanceof Headers`. Without these globals the loader throws
    /// "Response is not defined" and the router load rejects. Implemented as
    /// plain objects with the constructor's `.prototype` in their proto chain so
    /// `instanceof` (which walks the chain against
    /// `fn_proto_get_or_create(ctor)`) recognises them.
    pub(crate)     fn install_fetch_primitives(&mut self) {
        // ---- Headers ----
        // Storage: `__headersPairs` = Array of [name, value] pairs. Lookups are
        // case-insensitive; `set` replaces, `append` adds.
        let headers_ctor = Value::Function(Rc::new(Function::Native(Box::new(
            |_it, _t, args| {
                let obj = Value::object();
                let pairs: Vec<(String, String)> = match args.first() {
                    Some(Value::Object(o)) if o.borrow().get("__headersPairs").is_some() => {
                        let arr = o.borrow().get("__headersPairs").unwrap().clone();
                        collect_header_pairs(&arr)
                    }
                    Some(Value::Object(o)) if o.borrow().is_array => collect_header_pairs(args.first().unwrap()),
                    Some(Value::Object(o)) => {
                        let b = o.borrow();
                        b.ordered().into_iter().map(|(k, v)| (k, v.to_string())).collect()
                    }
                    _ => Vec::new(),
                };
                set_header_pairs(&obj, pairs);
                let proto = HEADERS_PROTO.with(|c| c.borrow().clone());
                if let (Value::Object(o), Some(Value::Object(p))) = (&obj, proto) {
                    o.borrow_mut().proto = Some(Value::Object(p));
                }
                define_header_methods(&obj);
                Ok(obj)
            },
        ))));
        if let Value::Function(f) = &headers_ctor {
            let proto = fn_proto_get_or_create(f);
            HEADERS_PROTO.with(|c| *c.borrow_mut() = Some(proto));
        }
        self.global.borrow_mut().define("Headers".to_string(), headers_ctor);

        // ---- Response ----
        let response_ctor = Value::Function(Rc::new(Function::Native(Box::new(
            |_it, _t, args| {
                let obj = Value::object();
                let init = args.get(1).cloned().unwrap_or(Value::Undefined);
                let init_obj = match &init {
                    Value::Object(o) => Some(o.clone()),
                    _ => None,
                };
                let status = init_obj.as_ref().and_then(|o| o.borrow().get("status").cloned()).map(|v| v.to_number()).unwrap_or(200.0);
                let headers = match init_obj.as_ref().and_then(|o| o.borrow().get("headers").cloned()) {
                    Some(h @ Value::Object(_)) => h,
                    _ => Value::object(),
                };
                let status_text = init_obj.as_ref().and_then(|o| o.borrow().get("statusText").cloned()).unwrap_or(Value::string(""));
                let resp_url = init_obj.as_ref().and_then(|o| o.borrow().get("url").cloned()).unwrap_or(Value::string(""));
                {
                    let o = obj.as_object();
                    let mut b = o.borrow_mut();
                    b.set("status", Value::Number(status));
                    b.set("statusText", status_text);
                    b.set("ok", Value::Bool(status >= 200.0 && status < 300.0));
                    b.set("headers", headers);
                    b.set("url", resp_url);
                    b.set("body", args.first().cloned().unwrap_or(Value::Null));
                }
                let proto = RESPONSE_PROTO.with(|c| c.borrow().clone());
                if let (Value::Object(o), Some(Value::Object(p))) = (&obj, proto) {
                    o.borrow_mut().proto = Some(Value::Object(p));
                }
                // text()/json() resolve to the body (stringified) asynchronously.
                let body_str = args.first().map(|v| v.to_string()).unwrap_or_default();
                let b1 = body_str.clone();
                obj.as_object().borrow_mut().set("text", Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, _a| {
                    let p = it.new_promise();
                    it.resolve_promise(p.clone(), Value::string(b1.clone()))?;
                    Ok(Value::Promise(p))
                })))));
                obj.as_object().borrow_mut().set("json", Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, _a| {
                    let p = it.new_promise();
                    let v = crate::runtime::json_parse(&body_str);
                    it.resolve_promise(p.clone(), v)?;
                    Ok(Value::Promise(p))
                })))));
                Ok(obj)
            },
        ))));
        if let Value::Function(f) = &response_ctor {
            let proto = fn_proto_get_or_create(f);
            RESPONSE_PROTO.with(|c| *c.borrow_mut() = Some(proto));
        }
        self.global.borrow_mut().define("Response".to_string(), response_ctor);
    }

    pub(crate)     fn install_math(&mut self) {
        let math = Value::object();
        let num1 = |f: fn(f64) -> f64| {
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, a| {
                Ok(Value::Number(f(a.first().map(|v| v.to_number()).unwrap_or(0.0))))
            }))))
        };
        math.as_object().borrow_mut().set("floor", num1(f64::floor));
        math.as_object().borrow_mut().set("ceil", num1(f64::ceil));
        math.as_object().borrow_mut().set("round", num1(f64::round));
        math.as_object().borrow_mut().set(
            "max",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                let m = a.iter().map(|v| v.to_number()).fold(f64::NEG_INFINITY, f64::max);
                Ok(Value::Number(m))
            })))),
        );
        math.as_object().borrow_mut().set(
            "min",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                let m = a.iter().map(|v| v.to_number()).fold(f64::INFINITY, f64::min);
                Ok(Value::Number(m))
            })))),
        );
        math.as_object().borrow_mut().set("pow", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| { let base = a.first().map(|v| v.to_number()).unwrap_or(0.0); let exp = a.get(1).map(|v| v.to_number()).unwrap_or(1.0); Ok(Value::Number(base.powf(exp))) })))));
        math.as_object().borrow_mut().set("imul", Value::Function(Rc::new(Function::Native(Box::new(|_i,_t,a| { let x=(a.first().map(|v|v.to_number()).unwrap_or(0.0) as i32); let y=(a.get(1).map(|v|v.to_number()).unwrap_or(0.0) as i32); Ok(Value::Number(x.wrapping_mul(y) as f64)) })))));
        math.as_object().borrow_mut().set("log", Value::Function(Rc::new(Function::Native(Box::new(|_i,_t,a| Ok(Value::Number(a.first().map(|v|v.to_number()).unwrap_or(0.0).ln())))))));
        math.as_object().borrow_mut().set("sqrt", Value::Function(Rc::new(Function::Native(Box::new(|_i,_t,a| Ok(Value::Number(a.first().map(|v|v.to_number()).unwrap_or(0.0).sqrt())))))));
        math.as_object().borrow_mut().set("abs", Value::Function(Rc::new(Function::Native(Box::new(|_i,_t,a| Ok(Value::Number(a.first().map(|v|v.to_number()).unwrap_or(0.0).abs())))))));
        math.as_object().borrow_mut().set("trunc", Value::Function(Rc::new(Function::Native(Box::new(|_i,_t,a| Ok(Value::Number(a.first().map(|v|v.to_number()).unwrap_or(0.0).trunc())))))));
        math.as_object().borrow_mut().set("random", Value::Function(Rc::new(Function::Native(Box::new(|_i,_t,_a| Ok(Value::Number(0.5)))))));
        math.as_object().borrow_mut().set("sign", Value::Function(Rc::new(Function::Native(Box::new(|_i,_t,a| { let x=a.first().map(|v|v.to_number()).unwrap_or(0.0); Ok(Value::Number(if x>0.0{1.0}else if x<0.0{-1.0}else{0.0})) })))));
        math.as_object().borrow_mut().set("sin", Value::Function(Rc::new(Function::Native(Box::new(|_i,_t,a| Ok(Value::Number(a.first().map(|v|v.to_number()).unwrap_or(0.0).sin())))))));
        math.as_object().borrow_mut().set("cos", Value::Function(Rc::new(Function::Native(Box::new(|_i,_t,a| Ok(Value::Number(a.first().map(|v|v.to_number()).unwrap_or(0.0).cos())))))));
        math.as_object().borrow_mut().set("tan", Value::Function(Rc::new(Function::Native(Box::new(|_i,_t,a| Ok(Value::Number(a.first().map(|v|v.to_number()).unwrap_or(0.0).tan())))))));
        math.as_object().borrow_mut().set("exp", Value::Function(Rc::new(Function::Native(Box::new(|_i,_t,a| Ok(Value::Number(a.first().map(|v|v.to_number()).unwrap_or(0.0).exp())))))));
        math.as_object().borrow_mut().set("log2", Value::Function(Rc::new(Function::Native(Box::new(|_i,_t,a| Ok(Value::Number(a.first().map(|v|v.to_number()).unwrap_or(0.0).log2())))))));
        math.as_object().borrow_mut().set("log10", Value::Function(Rc::new(Function::Native(Box::new(|_i,_t,a| Ok(Value::Number(a.first().map(|v|v.to_number()).unwrap_or(0.0).log10())))))));
        math.as_object().borrow_mut().set("cbrt", Value::Function(Rc::new(Function::Native(Box::new(|_i,_t,a| Ok(Value::Number(a.first().map(|v|v.to_number()).unwrap_or(0.0).cbrt())))))));
        math.as_object().borrow_mut().set("hypot", Value::Function(Rc::new(Function::Native(Box::new(|_i,_t,a| {
            let m = a.iter().map(|v| v.to_number()).fold(0.0, |acc, x| acc + x*x).sqrt();
            Ok(Value::Number(m))
        })))));
        math.as_object().borrow_mut().set("clamp", Value::Function(Rc::new(Function::Native(Box::new(|_i,_t,a| {
            let v = a.first().map(|v| v.to_number()).unwrap_or(0.0);
            let min = a.get(1).map(|v| v.to_number()).unwrap_or(f64::NEG_INFINITY);
            let max = a.get(2).map(|v| v.to_number()).unwrap_or(f64::INFINITY);
            Ok(Value::Number(v.clamp(min, max)))
        })))));
        math.as_object().borrow_mut().set("PI", Value::Number(std::f64::consts::PI));
        math.as_object().borrow_mut().set("E", Value::Number(std::f64::consts::E));
        math.as_object().borrow_mut().set("LN2", Value::Number(std::f64::consts::LN_2));
        math.as_object().borrow_mut().set("LN10", Value::Number(std::f64::consts::LN_10));
        math.as_object().borrow_mut().set("LOG2E", Value::Number(std::f64::consts::LOG2_E));
        math.as_object().borrow_mut().set("LOG10E", Value::Number(std::f64::consts::LOG10_E));
        math.as_object().borrow_mut().set("SQRT2", Value::Number(std::f64::consts::SQRT_2));
        math.as_object().borrow_mut().set("SQRT1_2", Value::Number(std::f64::consts::FRAC_1_SQRT_2));
        // clz32: count leading zero bits of ToUint32(x). React's scheduler
        // relies on this (via `31 - Math.clz32`) to walk lane bitmasks; a
        // missing/incorrect implementation makes its loops spin forever.
        math.as_object().borrow_mut().set(
            "clz32",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                let x = a.first().map(|v| v.to_number()).unwrap_or(0.0);
                // ToUint32: wrap modulo 2^32 (and map NaN to 0).
                let u = if x.is_finite() {
                    (x.trunc() as i64 as u64 & 0xFFFF_FFFF) as u32
                } else {
                    0
                };
                Ok(Value::Number(u.leading_zeros() as f64))
            })))),
        );
        self.global.borrow_mut().define("Math".to_string(), math);
    }

    pub(crate)     fn install_json(&mut self) {
        let json = Value::object();
        json.as_object().borrow_mut().set(
            "stringify",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                let v = a.first().cloned().unwrap_or(Value::Undefined);
                Ok(Value::string(json_stringify(&v)))
            })))),
        );
        json.as_object().borrow_mut().set(
            "parse",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                let s = a.first().map(|v| v.to_string()).unwrap_or_default();
                Ok(json_parse(&s))
            })))),
        );
        self.global.borrow_mut().define("JSON".to_string(), json);
    }

    pub(crate)     fn install_date(&mut self) {
        // Date constructor: new Date() | new Date(value) | new Date(year, month, day, hours, minutes, seconds, ms)
        // Date() as function returns string representation of current time
        // Shared cell so the constructor can link instances to Date.prototype
        // (which is created below).
        let date_proto: Rc<RefCell<Option<Value>>> = Rc::new(RefCell::new(None));
        let date_proto_ctor = date_proto.clone();
        let date_ctor = Value::Function(Rc::new(Function::Native(Box::new(move |_it, _this, args| {
            // When called as a function (without new), return current date string
            if _this.type_of() != "object" || !matches!(_this, Value::Object(_)) {
                // Called as Date() - return string
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as f64;
                return Ok(Value::string(date_to_string(now)));
            }
            // Called as new Date() - create Date object
            let time_ms = if args.is_empty() {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as f64
            } else if args.len() == 1 {
                let arg = &args[0];
                match arg {
                    Value::Number(n) if n.is_finite() => *n,
                    Value::String(s) => parse_date_string(s),
                    _ => arg.to_number(),
                }
            } else {
                // new Date(year, month, day, hours, minutes, seconds, ms)
                let year = args.get(0).map(|v| v.to_number()).unwrap_or(0.0);
                let month = args.get(1).map(|v| v.to_number()).unwrap_or(0.0);
                let day = args.get(2).map(|v| v.to_number()).unwrap_or(1.0);
                let hours = args.get(3).map(|v| v.to_number()).unwrap_or(0.0);
                let minutes = args.get(4).map(|v| v.to_number()).unwrap_or(0.0);
                let seconds = args.get(5).map(|v| v.to_number()).unwrap_or(0.0);
                let ms = args.get(6).map(|v| v.to_number()).unwrap_or(0.0);
                utc_date_to_ms(year, month, day, hours, minutes, seconds, ms)
            };
            let obj = Value::object();
            if let Value::Object(o) = &obj {
                o.borrow_mut().set("__timeValue", Value::Number(time_ms));
                o.borrow_mut().class = "Date".to_string();
                o.borrow_mut().proto = date_proto_ctor.borrow().clone();
            }
            Ok(obj)
        }))));

        // Static methods on Date constructor
        // Date.now()
        // Static methods on Date constructor: Date.now / Date.parse / Date.UTC.
        if let Value::Function(f) = &date_ctor {
            set_fn_prop(f, "now", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as f64;
                Ok(Value::Number(now))
            })))));
            // Date.parse(dateString)
            set_fn_prop(f, "parse", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                let s = a.first().map(|v| v.to_string()).unwrap_or_default();
                Ok(Value::Number(parse_date_string(&s)))
            })))));
            // Date.UTC(year, month, day, hours, minutes, seconds, ms)
            set_fn_prop(f, "UTC", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                let year = a.get(0).map(|v| v.to_number()).unwrap_or(0.0);
                let month = a.get(1).map(|v| v.to_number()).unwrap_or(0.0);
                let day = a.get(2).map(|v| v.to_number()).unwrap_or(1.0);
                let hours = a.get(3).map(|v| v.to_number()).unwrap_or(0.0);
                let minutes = a.get(4).map(|v| v.to_number()).unwrap_or(0.0);
                let seconds = a.get(5).map(|v| v.to_number()).unwrap_or(0.0);
                let ms = a.get(6).map(|v| v.to_number()).unwrap_or(0.0);
                Ok(Value::Number(utc_date_to_ms(year, month, day, hours, minutes, seconds, ms)))
            })))));
        }

        // Date.prototype methods
        let proto = Value::object();
        proto.as_object().borrow_mut().set("constructor", date_ctor.clone());
        *date_proto.borrow_mut() = Some(proto.clone());

        // getTime() - returns the time value in milliseconds
        proto.as_object().borrow_mut().set("getTime", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, _a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    return Ok(Value::Number(t));
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        // setTime(time) - sets the time value
        proto.as_object().borrow_mut().set("setTime", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, a| {
            let time = a.first().map(|v| v.to_number()).unwrap_or(f64::NAN);
            if let Value::Object(o) = &this {
                o.borrow_mut().set("__timeValue", Value::Number(time));
            }
            Ok(Value::Number(time))
        })))));

        // toString() - returns date as string
        proto.as_object().borrow_mut().set("toString", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, _a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    return Ok(Value::string(date_to_string(t)));
                }
            }
            Ok(Value::string("Invalid Date"))
        })))));

        // toISOString() - returns ISO 8601 string
        proto.as_object().borrow_mut().set("toISOString", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, _a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        return Ok(Value::string(ms_to_iso_string(t)));
                    }
                }
            }
            // Throw RangeError for invalid dates
            Ok(Value::string("Invalid Date"))
        })))));

        // toUTCString() - returns UTC date string
        proto.as_object().borrow_mut().set("toUTCString", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, _a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        return Ok(Value::string(ms_to_utc_string(t)));
                    }
                }
            }
            Ok(Value::string("Invalid Date"))
        })))));

        // valueOf() - returns primitive value (time in ms)
        proto.as_object().borrow_mut().set("valueOf", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, _a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    return Ok(Value::Number(t));
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        // Getter methods - local time
        proto.as_object().borrow_mut().set("getFullYear", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, _a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        return Ok(Value::Number(ms_to_local_year(t)));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        proto.as_object().borrow_mut().set("getMonth", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, _a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        return Ok(Value::Number(ms_to_local_month(t)));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        proto.as_object().borrow_mut().set("getDate", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, _a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        return Ok(Value::Number(ms_to_local_date(t)));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        proto.as_object().borrow_mut().set("getDay", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, _a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        return Ok(Value::Number(ms_to_local_day(t)));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        proto.as_object().borrow_mut().set("getHours", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, _a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        return Ok(Value::Number(ms_to_local_hours(t)));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        proto.as_object().borrow_mut().set("getMinutes", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, _a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        return Ok(Value::Number(ms_to_local_minutes(t)));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        proto.as_object().borrow_mut().set("getSeconds", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, _a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        return Ok(Value::Number(ms_to_local_seconds(t)));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        proto.as_object().borrow_mut().set("getMilliseconds", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, _a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        return Ok(Value::Number(ms_to_local_milliseconds(t)));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        // Getter methods - UTC
        proto.as_object().borrow_mut().set("getUTCFullYear", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, _a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        return Ok(Value::Number(ms_to_utc_year(t)));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        proto.as_object().borrow_mut().set("getUTCMonth", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, _a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        return Ok(Value::Number(ms_to_utc_month(t)));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        proto.as_object().borrow_mut().set("getUTCDate", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, _a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        return Ok(Value::Number(ms_to_utc_date(t)));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        proto.as_object().borrow_mut().set("getUTCDay", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, _a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        return Ok(Value::Number(ms_to_utc_day(t)));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        proto.as_object().borrow_mut().set("getUTCHours", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, _a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        return Ok(Value::Number(ms_to_utc_hours(t)));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        proto.as_object().borrow_mut().set("getUTCMinutes", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, _a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        return Ok(Value::Number(ms_to_utc_minutes(t)));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        proto.as_object().borrow_mut().set("getUTCSeconds", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, _a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        return Ok(Value::Number(ms_to_utc_seconds(t)));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        proto.as_object().borrow_mut().set("getUTCMilliseconds", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, _a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        return Ok(Value::Number(ms_to_utc_milliseconds(t)));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        // Setter methods - local time
        proto.as_object().borrow_mut().set("setFullYear", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        let year = a.get(0).map(|v| v.to_number()).unwrap_or(0.0);
                        let month = a.get(1).map(|v| v.to_number()).unwrap_or(ms_to_local_month(t));
                        let day = a.get(2).map(|v| v.to_number()).unwrap_or(ms_to_local_date(t));
                        let new_ms = local_date_to_ms(year, month, day, ms_to_local_hours(t), ms_to_local_minutes(t), ms_to_local_seconds(t), ms_to_local_milliseconds(t));
                        o.borrow_mut().set("__timeValue", Value::Number(new_ms));
                        return Ok(Value::Number(new_ms));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        proto.as_object().borrow_mut().set("setMonth", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        let month = a.get(0).map(|v| v.to_number()).unwrap_or(0.0);
                        let day = a.get(1).map(|v| v.to_number()).unwrap_or(ms_to_local_date(t));
                        let new_ms = local_date_to_ms(ms_to_local_year(t), month, day, ms_to_local_hours(t), ms_to_local_minutes(t), ms_to_local_seconds(t), ms_to_local_milliseconds(t));
                        o.borrow_mut().set("__timeValue", Value::Number(new_ms));
                        return Ok(Value::Number(new_ms));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        proto.as_object().borrow_mut().set("setDate", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        let day = a.get(0).map(|v| v.to_number()).unwrap_or(1.0);
                        let new_ms = local_date_to_ms(ms_to_local_year(t), ms_to_local_month(t), day, ms_to_local_hours(t), ms_to_local_minutes(t), ms_to_local_seconds(t), ms_to_local_milliseconds(t));
                        o.borrow_mut().set("__timeValue", Value::Number(new_ms));
                        return Ok(Value::Number(new_ms));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        proto.as_object().borrow_mut().set("setHours", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        let hours = a.get(0).map(|v| v.to_number()).unwrap_or(0.0);
                        let minutes = a.get(1).map(|v| v.to_number()).unwrap_or(ms_to_local_minutes(t));
                        let seconds = a.get(2).map(|v| v.to_number()).unwrap_or(ms_to_local_seconds(t));
                        let ms = a.get(3).map(|v| v.to_number()).unwrap_or(ms_to_local_milliseconds(t));
                        let new_ms = local_date_to_ms(ms_to_local_year(t), ms_to_local_month(t), ms_to_local_date(t), hours, minutes, seconds, ms);
                        o.borrow_mut().set("__timeValue", Value::Number(new_ms));
                        return Ok(Value::Number(new_ms));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        proto.as_object().borrow_mut().set("setMinutes", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        let minutes = a.get(0).map(|v| v.to_number()).unwrap_or(0.0);
                        let seconds = a.get(1).map(|v| v.to_number()).unwrap_or(ms_to_local_seconds(t));
                        let ms = a.get(2).map(|v| v.to_number()).unwrap_or(ms_to_local_milliseconds(t));
                        let new_ms = local_date_to_ms(ms_to_local_year(t), ms_to_local_month(t), ms_to_local_date(t), ms_to_local_hours(t), minutes, seconds, ms);
                        o.borrow_mut().set("__timeValue", Value::Number(new_ms));
                        return Ok(Value::Number(new_ms));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        proto.as_object().borrow_mut().set("setSeconds", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        let seconds = a.get(0).map(|v| v.to_number()).unwrap_or(0.0);
                        let ms = a.get(1).map(|v| v.to_number()).unwrap_or(ms_to_local_milliseconds(t));
                        let new_ms = local_date_to_ms(ms_to_local_year(t), ms_to_local_month(t), ms_to_local_date(t), ms_to_local_hours(t), ms_to_local_minutes(t), seconds, ms);
                        o.borrow_mut().set("__timeValue", Value::Number(new_ms));
                        return Ok(Value::Number(new_ms));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        proto.as_object().borrow_mut().set("setMilliseconds", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        let ms = a.get(0).map(|v| v.to_number()).unwrap_or(0.0);
                        let new_ms = local_date_to_ms(ms_to_local_year(t), ms_to_local_month(t), ms_to_local_date(t), ms_to_local_hours(t), ms_to_local_minutes(t), ms_to_local_seconds(t), ms);
                        o.borrow_mut().set("__timeValue", Value::Number(new_ms));
                        return Ok(Value::Number(new_ms));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        // Setter methods - UTC
        proto.as_object().borrow_mut().set("setUTCFullYear", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        let year = a.get(0).map(|v| v.to_number()).unwrap_or(0.0);
                        let month = a.get(1).map(|v| v.to_number()).unwrap_or(ms_to_utc_month(t));
                        let day = a.get(2).map(|v| v.to_number()).unwrap_or(ms_to_utc_date(t));
                        let new_ms = utc_date_to_ms(year, month, day, ms_to_utc_hours(t), ms_to_utc_minutes(t), ms_to_utc_seconds(t), ms_to_utc_milliseconds(t));
                        o.borrow_mut().set("__timeValue", Value::Number(new_ms));
                        return Ok(Value::Number(new_ms));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        proto.as_object().borrow_mut().set("setUTCMonth", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        let month = a.get(0).map(|v| v.to_number()).unwrap_or(0.0);
                        let day = a.get(1).map(|v| v.to_number()).unwrap_or(ms_to_utc_date(t));
                        let new_ms = utc_date_to_ms(ms_to_utc_year(t), month, day, ms_to_utc_hours(t), ms_to_utc_minutes(t), ms_to_utc_seconds(t), ms_to_utc_milliseconds(t));
                        o.borrow_mut().set("__timeValue", Value::Number(new_ms));
                        return Ok(Value::Number(new_ms));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        proto.as_object().borrow_mut().set("setUTCDate", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        let day = a.get(0).map(|v| v.to_number()).unwrap_or(1.0);
                        let new_ms = utc_date_to_ms(ms_to_utc_year(t), ms_to_utc_month(t), day, ms_to_utc_hours(t), ms_to_utc_minutes(t), ms_to_utc_seconds(t), ms_to_utc_milliseconds(t));
                        o.borrow_mut().set("__timeValue", Value::Number(new_ms));
                        return Ok(Value::Number(new_ms));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        proto.as_object().borrow_mut().set("setUTCHours", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        let hours = a.get(0).map(|v| v.to_number()).unwrap_or(0.0);
                        let minutes = a.get(1).map(|v| v.to_number()).unwrap_or(ms_to_utc_minutes(t));
                        let seconds = a.get(2).map(|v| v.to_number()).unwrap_or(ms_to_utc_seconds(t));
                        let ms = a.get(3).map(|v| v.to_number()).unwrap_or(ms_to_utc_milliseconds(t));
                        let new_ms = utc_date_to_ms(ms_to_utc_year(t), ms_to_utc_month(t), ms_to_utc_date(t), hours, minutes, seconds, ms);
                        o.borrow_mut().set("__timeValue", Value::Number(new_ms));
                        return Ok(Value::Number(new_ms));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        proto.as_object().borrow_mut().set("setUTCMinutes", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        let minutes = a.get(0).map(|v| v.to_number()).unwrap_or(0.0);
                        let seconds = a.get(1).map(|v| v.to_number()).unwrap_or(ms_to_utc_seconds(t));
                        let ms = a.get(2).map(|v| v.to_number()).unwrap_or(ms_to_utc_milliseconds(t));
                        let new_ms = utc_date_to_ms(ms_to_utc_year(t), ms_to_utc_month(t), ms_to_utc_date(t), ms_to_utc_hours(t), minutes, seconds, ms);
                        o.borrow_mut().set("__timeValue", Value::Number(new_ms));
                        return Ok(Value::Number(new_ms));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        proto.as_object().borrow_mut().set("setUTCSeconds", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        let seconds = a.get(0).map(|v| v.to_number()).unwrap_or(0.0);
                        let ms = a.get(1).map(|v| v.to_number()).unwrap_or(ms_to_utc_milliseconds(t));
                        let new_ms = utc_date_to_ms(ms_to_utc_year(t), ms_to_utc_month(t), ms_to_utc_date(t), ms_to_utc_hours(t), ms_to_utc_minutes(t), seconds, ms);
                        o.borrow_mut().set("__timeValue", Value::Number(new_ms));
                        return Ok(Value::Number(new_ms));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        proto.as_object().borrow_mut().set("setUTCMilliseconds", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        let ms = a.get(0).map(|v| v.to_number()).unwrap_or(0.0);
                        let new_ms = utc_date_to_ms(ms_to_utc_year(t), ms_to_utc_month(t), ms_to_utc_date(t), ms_to_utc_hours(t), ms_to_utc_minutes(t), ms_to_utc_seconds(t), ms);
                        o.borrow_mut().set("__timeValue", Value::Number(new_ms));
                        return Ok(Value::Number(new_ms));
                    }
                }
            }
            Ok(Value::Number(f64::NAN))
        })))));

        // toLocaleString, toLocaleDateString, toLocaleTimeString - simplified
        for name in ["toLocaleString", "toLocaleDateString", "toLocaleTimeString"] {
            proto.as_object().borrow_mut().set(name, Value::Function(Rc::new(Function::Native(Box::new(move |_i, this, _a| {
                if let Value::Object(o) = &this {
                    if let Some(Value::Number(t)) = o.borrow().get("__timeValue") {
                        let t = *t;
                        if t.is_finite() {
                            return Ok(Value::string(date_to_string(t)));
                        }
                    }
                }
                Ok(Value::string("Invalid Date"))
            })))));
        }

        // getTimezoneOffset - returns difference in minutes between UTC and local time
        proto.as_object().borrow_mut().set("getTimezoneOffset", Value::Function(Rc::new(Function::Native(Box::new(|_i, this, _a| {
            if let Value::Object(o) = &this {
                if let Some(&Value::Number(t)) = o.borrow().get("__timeValue") {
                    if t.is_finite() {
                        // Simplified: assume UTC (offset 0)
                        return Ok(Value::Number(0.0));
                    }
                }
            }
            Ok(Value::Number(0.0))
        })))));

        // Link prototype to constructor (function statics live in FN_PROPS).
        if let Value::Function(f) = &date_ctor {
            set_fn_prop(f, "prototype", proto.clone());
        }

        // Register prototype for fn_proto_get_or_create
        if let Value::Function(f) = &date_ctor {
            let canonical = fn_proto_get_or_create(f);
            if let (Value::Object(src), Value::Object(dst)) = (&proto, &canonical) {
                let methods: Vec<(String, Value)> = src.borrow().ordered();
                for (k, v) in methods { dst.borrow_mut().set(&k, v); }
            }
        }

        self.global.borrow_mut().define("Date".to_string(), date_ctor);
    }

    pub(crate)     fn install_object(&mut self) {
        let object = Value::object();
        object
            .as_object()
            .borrow_mut()
            .set("prototype", Value::object());
        object.as_object().borrow_mut().set(
            "keys",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                let v = a.first().cloned().unwrap_or(Value::Undefined);
                Ok(Value::array(object_keys(&v)))
            })))),
        );
        object.as_object().borrow_mut().set(
            "freeze",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                Ok(a.first().cloned().unwrap_or(Value::Undefined))
            })))),
        );
        // Object.isExtensible / preventExtensions / isFrozen / isSealed / seal.
        // The engine does not enforce extensibility, so these report the
        // permissive defaults (extensible, not frozen/sealed).
        object.as_object().borrow_mut().set(
            "isExtensible",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                Ok(Value::Bool(matches!(a.first(), Some(Value::Object(_)))))
            })))),
        );
        object.as_object().borrow_mut().set(
            "preventExtensions",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                Ok(a.first().cloned().unwrap_or(Value::Undefined))
            })))),
        );
        object.as_object().borrow_mut().set(
            "seal",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                Ok(a.first().cloned().unwrap_or(Value::Undefined))
            })))),
        );
        object.as_object().borrow_mut().set(
            "isFrozen",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::Bool(false)))))),
        );
        object.as_object().borrow_mut().set(
            "isSealed",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::Bool(false)))))),
        );
        object.as_object().borrow_mut().set(
            "values",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                let v = a.first().cloned().unwrap_or(Value::Undefined);
                Ok(Value::array(object_values(&v)))
            })))),
        );
        object.as_object().borrow_mut().set(
            "entries",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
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
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                let v = a.first().cloned().unwrap_or(Value::Undefined);
                let obj = Value::object();
                if let Value::Object(o) = &v {
                    let o = o.borrow();
                    if let Value::Object(dst) = &obj {
                        let mut dst = dst.borrow_mut();
                        for entry in o.elements.iter() {
                            if let Value::Object(pair) = entry {
                                let p = pair.borrow();
                                if p.elements.len() >= 2 {
                                    dst.set(
                                        &to_property_key(&p.elements[0]),
                                        p.elements.get(1).cloned().unwrap_or(Value::Undefined),
                                    );
                                }
                            }
                        }
                    }
                }
                Ok(obj)
            })))),
        );
        object.as_object().borrow_mut().set(
            "assign",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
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
                    // A function target carries its own properties in FN_PROPS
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
        object.as_object().borrow_mut().set(
            "hasOwn",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                let target = a.first().cloned().unwrap_or(Value::Undefined);
                let key = a.get(1).map(to_property_key).unwrap_or_default();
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
            Value::Function(Rc::new(Function::Native(Box::new(|it, _t, a| {
                let items = a.first().cloned().unwrap_or(Value::Undefined);
                let cb = a.get(1).cloned().unwrap_or(Value::Undefined);
                let mut result = Value::object();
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
        for mode in ["getOwnPropertyNames", "keys", "values", "getOwnPropertySymbols"] {
            let m = mode.to_string();
            object.as_object().borrow_mut().set(
                mode,
                Value::Function(Rc::new(Function::Native(Box::new(move |_it, _t, a| {
                    let src = a.first().cloned().unwrap_or(Value::Undefined);
                    if m == "values" {
                        Ok(Value::array(object_values(&src)))
                    } else if m == "getOwnPropertySymbols" {
                        Ok(Value::array(object_symbols(&src)))
                    } else {
                        Ok(Value::array(object_keys(&src)))
                    }
                })))),
            );
        }
        object.as_object().borrow_mut().set(
            "__call",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                Ok(match a.first().cloned().unwrap_or(Value::Undefined) {
                    v @ Value::Object(_) | v @ Value::Function(_) | v @ Value::Promise(_) => v,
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
        object.as_object().borrow_mut().set(
            "defineProperty",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                let obj = a.first().cloned().unwrap_or_else(Value::object);
                let key = a.get(1).map(to_property_key).unwrap_or_default();
                let desc = a.get(2).cloned().unwrap_or(Value::Undefined);
                if let Value::Object(o) = &obj {
                    let mut o = o.borrow_mut();
                    if let Value::Object(d) = &desc {
                        let d = d.borrow();
                        if let Some(g) = d.get("get") {
                            if matches!(g, Value::Function(_)) {
                                o.set_accessor(&key, g.clone());
                            } else if let Some(v) = d.get("value") {
                                o.set(&key, v.clone());
                            }
                        } else if let Some(v) = d.get("value") {
                            o.set(&key, v.clone());
                        } else if let Some(s) = d.get("set") {
                            // Setters aren't modeled; store as a no-op getter
                            // so the property at least exists.
                            if matches!(s, Value::Function(_)) {
                                o.set_accessor(
                                    &key,
                                    Value::Function(Rc::new(Function::Native(Box::new(
                                        |_i, _t, _a| Ok(Value::Undefined),
                                    )))),
                                );
                            }
                        }
                    }
                }
                Ok(obj)
            })))),
        );
        object.as_object().borrow_mut().set(
            "defineProperties",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                let obj = a.first().cloned().unwrap_or_else(Value::object);
                let descs = a.get(1).cloned().unwrap_or(Value::Undefined);
                if let (Value::Object(o), Value::Object(dmap)) = (&obj, &descs) {
                    let dmap = dmap.borrow();
                    for (k, desc) in dmap.ordered() {
                        if let Value::Object(d) = desc {
                            let d = d.borrow();
                            if let Some(v) = d.get("value") { o.borrow_mut().set(&k, v.clone()); }
                        }
                    }
                }
                Ok(obj)
            })))),
        );
        object.as_object().borrow_mut().set(
            "getOwnPropertyDescriptor",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                let obj = a.first().cloned().unwrap_or_else(Value::object);
                let key = a.get(1).map(to_property_key).unwrap_or_default();
                if let Value::Object(o) = &obj {
                    let ob = o.borrow();
                    if let Some(g) = ob.get_accessor(&key).cloned() {
                        drop(ob);
                        let d = Value::object();
                        d.as_object().borrow_mut().set("get", g);
                        d.as_object().borrow_mut().set("set", Value::Undefined);
                        d.as_object().borrow_mut().set("enumerable", Value::Bool(true));
                        d.as_object().borrow_mut().set("configurable", Value::Bool(true));
                        return Ok(d);
                    }
                    if let Some(v) = ob.get(&key).cloned() {
                        drop(ob);
                        let d = Value::object();
                        d.as_object().borrow_mut().set("value", v);
                        d.as_object().borrow_mut().set("writable", Value::Bool(true));
                        d.as_object().borrow_mut().set("enumerable", Value::Bool(true));
                        d.as_object().borrow_mut().set("configurable", Value::Bool(true));
                        return Ok(d);
                    }
                    drop(ob);
                }
                Ok(Value::Undefined)
            })))),
        );
        object.as_object().borrow_mut().set(
            "create",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                let obj = Value::object();
                if let Some(Value::Object(proto)) = a.first() {
                    if let Value::Object(o) = &obj { o.borrow_mut().proto = Some(Value::Object(proto.clone())); }
                }
                Ok(obj)
            })))),
        );
        object.as_object().borrow_mut().set(
            "is",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                let x = a.first().cloned().unwrap_or(Value::Undefined);
                let y = a.get(1).cloned().unwrap_or(Value::Undefined);
                Ok(Value::Bool(x.strict_eq(&y)))
            })))),
        );
        object.as_object().borrow_mut().set(
            "setPrototypeOf",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                let obj = a.first().cloned().unwrap_or(Value::Undefined);
                let proto = a.get(1).cloned().unwrap_or(Value::Null);
                if let Value::Object(o) = &obj {
                    o.borrow_mut().proto = if matches!(proto, Value::Null | Value::Undefined) { None } else { Some(proto) };
                }
                Ok(obj)
            })))),
        );
        object.as_object().borrow_mut().set(
            "getPrototypeOf",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                let obj = a.first().cloned().unwrap_or(Value::Undefined);
                if let Value::Object(o) = &obj {
                    if let Some(p) = &o.borrow().proto { return Ok(p.clone()); }
                }
                Ok(Value::Null)
            })))),
        );
        self.global.borrow_mut().define("Object".to_string(), object);

        // Constructor globals with a prototype object and common statics, so
        // sloppy-mode scripts using Array.prototype.slice.call etc. work.
        self.global.borrow_mut().define("Array".to_string(), array_ctor());
        self.global.borrow_mut().define("String".to_string(), primitive_ctor("String"));
        // Typed arrays (minimal: backed by a dense number array).
        for ta in ["Uint8Array","Int8Array","Uint16Array","Int16Array","Uint32Array","Int32Array","Float32Array","Float64Array","Uint8ClampedArray"] {
            let name = ta.to_string();
            self.global.borrow_mut().define(name.clone(), Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,args| {
                let a = args.first().cloned().unwrap_or(Value::Undefined);
                let elems: Vec<Value> = match &a {
                    Value::Number(n) => (0..(*n as usize)).map(|_| Value::Number(0.0)).collect(),
                    Value::Object(o) if o.borrow().is_array => o.borrow().elements.clone(),
                    Value::Object(o) => o.borrow().elements.iter().map(|v| Value::Number(v.to_number())).collect(),
                    _ => Vec::new(),
                };
                let arr = Value::array(elems);
                if let Value::Object(o) = &arr { o.borrow_mut().class = name.clone(); }
                Ok(arr)
            })))));
        }
        self.global.borrow_mut().define("ArrayBuffer".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|_i,_t,args| {
            let n = args.first().map(|v| v.to_number() as usize).unwrap_or(0);
            let buf = Value::array((0..n).map(|_| Value::Number(0.0)).collect());
            if let Value::Object(o) = &buf { o.borrow_mut().class = "ArrayBuffer".to_string(); o.borrow_mut().set("byteLength", Value::Number(n as f64)); }
            Ok(buf)
        })))));
        self.global.borrow_mut().define("DataView".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|_i,_t,_a| Ok(Value::object()))))));
        // TextEncoder / TextDecoder (UTF-8, minimal).
        self.global.borrow_mut().define("TextEncoder".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|_i,_t,_a| {
            let enc = Value::object();
            enc.as_object().borrow_mut().set("encode", Value::Function(Rc::new(Function::Native(Box::new(|_i,_t,a| {
                let s = a.first().map(|v| v.to_string()).unwrap_or_default();
                let bytes: Vec<Value> = s.bytes().map(|b| Value::Number(b as f64)).collect();
                Ok(Value::array(bytes))
            })))));
            Ok(enc)
        })))));
        self.global.borrow_mut().define("TextDecoder".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|_i,_t,_a| {
            let dec = Value::object();
            dec.as_object().borrow_mut().set("decode", Value::Function(Rc::new(Function::Native(Box::new(|_i,_t,a| {
                let src = a.first().cloned().unwrap_or(Value::Undefined);
                let bytes: Vec<u8> = if let Value::Object(o) = &src {
                    o.borrow().elements.iter().map(|v| v.to_number() as u8).collect()
                } else { Vec::new() };
                Ok(Value::string(String::from_utf8_lossy(&bytes).into_owned()))
            })))));
            Ok(dec)
        })))));

        self.global.borrow_mut().define("Number".to_string(), primitive_ctor("Number"));
        self.global.borrow_mut().define("Boolean".to_string(), primitive_ctor("Boolean"));
        // Number static methods.
        let num_ctor = self.global.borrow().get("Number").unwrap_or(Value::Undefined);
        if let Value::Function(nf) = &num_ctor {
            let ptr = Rc::as_ptr(nf) as usize;
            FN_PROPS.with(|m| {
                let mut m = m.borrow_mut();
                let entry = m.entry(ptr).or_insert_with(|| Rc::new(std::cell::RefCell::new(std::collections::HashMap::new())));
                entry.borrow_mut().insert("isInteger".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                    let v = a.first().cloned().unwrap_or(Value::Undefined);
                    Ok(Value::Bool(if let Value::Number(n) = v { n.is_finite() && n == n.trunc() } else { false }))
                })))));
                entry.borrow_mut().insert("isFinite".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                    let v = a.first().cloned().unwrap_or(Value::Undefined);
                    Ok(Value::Bool(if let Value::Number(n) = v { n.is_finite() } else { false }))
                })))));
                entry.borrow_mut().insert("parseFloat".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                    let raw = a.first().map(|v| v.to_string()).unwrap_or_default();
                    let mut end = 0;
                    for (i, c) in raw.char_indices() {
                        if c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | 'e' | 'E') { end = i + c.len_utf8(); }
                        else { break; }
                    }
                    Ok(Value::Number(raw[..end].parse::<f64>().unwrap_or(f64::NAN)))
                })))));
                entry.borrow_mut().insert("parseInt".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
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
                entry.borrow_mut().insert("isSafeInteger".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                    let v = a.first().cloned().unwrap_or(Value::Undefined);
                    Ok(Value::Bool(if let Value::Number(n) = v { n.is_finite() && n == n.trunc() && n.abs() <= 9007199254740991.0 } else { false }))
                })))));
                entry.borrow_mut().insert("isNaN".to_string(), Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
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
            });
        }
    }
}

// ---- Fetch Headers/Response helpers ----

fn collect_header_pairs(arr: &Value) -> Vec<(String, String)> {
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

fn get_header_pairs(obj: &Value) -> Vec<(String, String)> {
    if let Value::Object(o) = obj {
        let b = o.borrow();
        if let Some(arr) = b.get("__headersPairs") {
            return collect_header_pairs(&arr);
        }
    }
    Vec::new()
}

fn set_header_pairs(obj: &Value, pairs: Vec<(String, String)>) {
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

fn define_header_methods(obj: &Value) {
    let o = obj.as_object();
    // get(name)
    let g = obj.clone();
    o.borrow_mut().set("get", Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, a| {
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
    o.borrow_mut().set("set", Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, a| {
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
    o.borrow_mut().set("has", Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, a| {
        let k = a.first().map(|v| v.to_string()).unwrap_or_default();
        Ok(Value::Bool(get_header_pairs(&h).iter().any(|(n, _)| n.eq_ignore_ascii_case(&k))))
    })))));
    // append(name, value)
    let ap = obj.clone();
    o.borrow_mut().set("append", Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, a| {
        let k = a.first().map(|v| v.to_string()).unwrap_or_default();
        let v = a.get(1).map(|v| v.to_string()).unwrap_or_default();
        let mut pairs = get_header_pairs(&ap);
        pairs.push((k, v));
        set_header_pairs(&ap, pairs);
        Ok(Value::Undefined)
    })))));
    // delete(name)
    let d = obj.clone();
    o.borrow_mut().set("delete", Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, a| {
        let k = a.first().map(|v| v.to_string()).unwrap_or_default();
        let mut pairs = get_header_pairs(&d);
        pairs.retain(|(n, _)| !n.eq_ignore_ascii_case(&k));
        set_header_pairs(&d, pairs);
        Ok(Value::Undefined)
    })))));
    // entries() -> [[k, v], ...]
    let en = obj.clone();
    o.borrow_mut().set("entries", Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
        let pairs = get_header_pairs(&en);
        Ok(Value::array(
            pairs.into_iter().map(|(k, v)| Value::array(vec![Value::string(k), Value::string(v)])).collect(),
        ))
    })))));
    // keys()
    let kn = obj.clone();
    o.borrow_mut().set("keys", Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
        Ok(Value::array(get_header_pairs(&kn).into_iter().map(|(k, _)| Value::string(k)).collect()))
    })))));
    // values()
    let vl = obj.clone();
    o.borrow_mut().set("values", Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
        Ok(Value::array(get_header_pairs(&vl).into_iter().map(|(_, v)| Value::string(v)).collect()))
    })))));
    // forEach(cb)
    let fe = obj.clone();
    o.borrow_mut().set("forEach", Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, a| {
        let cb = a.first().cloned().unwrap_or(Value::Undefined);
        let this = fe.clone();
        for (k, v) in get_header_pairs(&fe) {
            it.invoke(this.clone(), cb.clone(), vec![Value::string(v), Value::string(k), this.clone()])?;
        }
        Ok(Value::Undefined)
    })))));
}
