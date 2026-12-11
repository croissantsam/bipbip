use super::*;
use crate::runtime::objects::{value_iterator, well_known_symbol};
use crate::value::to_property_key;

impl<'a> Interpreter<'a> {
    pub(crate)     fn install_set_map(&mut self) {
        // Minimal Set
        let set_ctor = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_it, _t, args| {
            let seed = match args.first() {
                Some(Value::Object(o)) if o.borrow().is_array => o.borrow().elements.clone(),
                _ => Vec::new(),
            };
            Ok(Self::set_new(seed))
        }))));
        // A real prototype with forwarding methods: bundles feature-detect
        // `Set.prototype.forEach`/`values` before they decide to replace the
        // engine's Set, and instances keep this prototype afterwards.
        let set_proto = crate::runtime::builtins::sets::collection_proto(
            &set_ctor,
            &[
                "add",
                "has",
                "delete",
                "clear",
                "forEach",
                "values",
                "keys",
                "entries",
                "union",
                "intersection",
                "difference",
                "symmetricDifference",
                "isSubsetOf",
                "isSupersetOf",
                "isDisjointFrom",
            ],
            "values",
        );
        crate::runtime::builtins::sets::remember_set_proto(set_proto);
        self.global.borrow_mut().define("Set".to_string(), set_ctor);

        // Minimal Map
        let map_ctor = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_it, _t, args| {
            let obj = Value::object();
            // Its methods stay per instance (they close over this map's keys and
            // values), while the class gives it the constructor's prototype for
            // `instanceof` and `Object.getPrototypeOf`.
            obj.as_object().borrow_mut().class = "Map".to_string();
            let keys = Value::array(Vec::new());
            let vals = Value::array(Vec::new());
            obj.as_object().borrow_mut().set("__keys", keys.clone());
            obj.as_object().borrow_mut().set("__vals", vals.clone());
            if let Some(Value::Object(o)) = args.first() {
                // `new Map(otherMap)` copies it; anything else is read as an
                // array of [k, v] pairs.
                let from_map = {
                    let b = o.borrow();
                    if b.class == "Map" {
                        let read = |name: &str| match b.get(name) {
                            Some(Value::Object(a)) => Some(a.borrow().elements.clone()),
                            _ => None,
                        };
                        match (read("__keys"), read("__vals")) {
                            (Some(k), Some(v)) => Some((k, v)),
                            _ => None,
                        }
                    } else {
                        None
                    }
                };
                if let Some((sk, sv)) = from_map {
                    for (kk, vv) in sk.into_iter().zip(sv.into_iter()) {
                        map_set(&keys, &vals, kk, vv);
                    }
                } else {
                    // assume array of [k,v]
                    for pair in o.borrow().elements.clone() {
                        if let Value::Object(p)=&pair { let p=p.borrow(); if p.elements.len()>=2 { map_set(&keys,&vals,p.elements[0].clone(),p.elements[1].clone()); } }
                    }
                }
            }
            let k = keys.clone(); let v = vals.clone();
            // `set` returns the map, so `m.set(a, 1).set(b, 2)` chains.
            let ret = obj.clone();
            obj.as_object().borrow_mut().set("set", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| {
                let key=a.first().cloned().unwrap_or(Value::Undefined); let val=a.get(1).cloned().unwrap_or(Value::Undefined);
                map_set(&k,&v,key,val); Ok(ret.clone())
            })))));
            let k = keys.clone(); let v = vals.clone();
            obj.as_object().borrow_mut().set("get", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| {
                let key=a.first().cloned().unwrap_or(Value::Undefined);
                Ok(map_get(&k,&v,&key).unwrap_or(Value::Undefined))
            })))));
            let k = keys.clone();
            obj.as_object().borrow_mut().set("has", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| {
                let key=a.first().cloned().unwrap_or(Value::Undefined);
                Ok(Value::Bool(map_pos(&k,&key).is_some()))
            })))));
            let k = keys.clone(); let v = vals.clone();
            obj.as_object().borrow_mut().set("delete", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| {
                let key=a.first().cloned().unwrap_or(Value::Undefined);
                let pos = map_pos(&k,&key);
                if let Some(i)=pos { k.as_object().borrow_mut().elements.remove(i); v.as_object().borrow_mut().elements.remove(i); }
                Ok(Value::Bool(pos.is_some()))
            })))));
            let k = keys.clone(); let v = vals.clone();
            // `Map.prototype.clear` drops both parallel stores.
            obj.as_object().borrow_mut().set("clear", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,_a| {
                k.as_object().borrow_mut().elements.clear();
                v.as_object().borrow_mut().elements.clear();
                Ok(Value::Undefined)
            })))));
            // `keys`, `values`, `entries` and `[Symbol.iterator]` answer the
            // iterator protocol (`next()`), not a plain array: spread and
            // `Array.from` walk them through it.
            let k = keys.clone(); let v = vals.clone();
            obj.as_object().borrow_mut().set("keys", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,_a| {
                Ok(value_iterator(k.as_object().borrow().elements.clone()))
            })))));
            let k = keys.clone(); let v = vals.clone();
            obj.as_object().borrow_mut().set("values", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,_a| {
                Ok(value_iterator(v.as_object().borrow().elements.clone()))
            })))));
            let k = keys.clone(); let v = vals.clone();
            let entries_fn = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,_a| {
                let kb = k.as_object().borrow(); let vb = v.as_object().borrow();
                let out: Vec<Value> = kb.elements.iter().cloned().zip(vb.elements.iter().cloned()).map(|(kk,vv)| Value::array(vec![kk,vv])).collect();
                Ok(value_iterator(out))
            }))));
            obj.as_object().borrow_mut().set("entries", entries_fn.clone());
            obj.as_object()
                .borrow_mut()
                .set(&to_property_key(&well_known_symbol("Symbol.iterator")), entries_fn);
            let k = keys.clone(); let v = vals.clone();
            let obj_fe = obj.clone();
            obj.as_object().borrow_mut().set("forEach", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |it,_t,a| {
                let cb = a.first().cloned().unwrap_or(Value::Undefined);
                let this_arg = a.get(1).cloned().unwrap_or(Value::Undefined);
                let kb = k.as_object().borrow().elements.clone(); let vb = v.as_object().borrow().elements.clone();
                for (kk,vv) in kb.into_iter().zip(vb.into_iter()) {
                    it.invoke(this_arg.clone(), cb.clone(), vec![vv, kk, obj_fe.clone()])?;
                }
                Ok(Value::Undefined)
            })))));
            let k = keys.clone();
            obj.as_object().borrow_mut().set_accessor("size", live_size(move || {
                k.as_object().borrow().elements.len()
            }));
            Ok(obj)
        }))));
        self.global.borrow_mut().define("Map".to_string(), map_ctor);
    }

    pub(crate)     fn install_url_search_params(&mut self) {
        let ctor = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_it, _t, args| {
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
            obj.as_object().borrow_mut().set("get", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| {
                let k = a.first().map(|v| v.to_string()).unwrap_or_default();
                let got = pairs_get.as_object().borrow().get(&k).cloned().unwrap_or(Value::Null);
                Ok(got)
            })))));
            let pairs_has = pairs.clone();
            obj.as_object().borrow_mut().set("has", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| {
                let k = a.first().map(|v| v.to_string()).unwrap_or_default();
                Ok(Value::Bool(pairs_has.as_object().borrow().get(&k).is_some()))
            })))));
            let pairs_del = pairs.clone();
            obj.as_object().borrow_mut().set("delete", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| {
                let k = a.first().map(|v| v.to_string()).unwrap_or_default();
                let mut p = pairs_del.as_object().borrow_mut();
                p.delete(&k);
                Ok(Value::Undefined)
            })))));
            let pairs_keys = pairs.clone();
            obj.as_object().borrow_mut().set("keys", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,_a| {
                let p = pairs_keys.as_object().borrow();
                let ks: Vec<Value> = p.keys().into_iter().map(Value::string).collect();
                Ok(Value::array(ks))
            })))));
            let pairs_tos = pairs.clone();
            obj.as_object().borrow_mut().set("toString", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,_a| {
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
        let import_fn = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
            |it, _this, args| {
                let spec = args.first().map(|v| v.to_string()).unwrap_or_default();
                let resolved = it.resolve_specifier(&spec);
                let promise = it.new_promise();
                // One lookup per distinct key: for an absolute specifier
                // `resolved` is `spec`, and a failed fetch is not cached, so a
                // second lookup would be a second request on the wire.
                let mut source = it.ctx().get_module_source(&resolved);
                if source.is_none() && resolved != spec {
                    source = it.ctx().get_module_source(&spec);
                }
                if crate::debug_flag!("SF_DEBUG_IMPORT") {
                    eprintln!("IMPORT spec={:?} resolved={:?} curmod={:?} found={}", spec, resolved, it.current_module(), source.is_some());
                }
                match source {
                    Some(src) => {
                        let prev = it.set_current_module(Some(resolved.clone()));
                        let r = it.eval_module_cached(&src, &resolved);
                        it.set_module_url(prev);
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
        // `import.meta` parses to a member read on the `import` function, so
        // the per-module object comes from a native getter that sees which
        // module is being evaluated.
        if let Value::Function(f) = &import_fn {
            set_fn_getter(f, "meta", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                |it, _t, _a| {
                    let meta = Value::object();
                    meta.as_object().borrow_mut().set(
                        "url",
                        Value::string(it.current_module().map(str::to_string).unwrap_or_default()),
                    );
                    Ok(meta)
                },
            )))));
        }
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
        let headers_ctor = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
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
        let response_ctor = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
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
                obj.as_object().borrow_mut().set("text", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |it, _t, _a| {
                    let p = it.new_promise();
                    it.resolve_promise(p.clone(), Value::string(b1.clone()))?;
                    Ok(Value::Promise(p))
                })))));
                obj.as_object().borrow_mut().set("json", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |it, _t, _a| {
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
}
