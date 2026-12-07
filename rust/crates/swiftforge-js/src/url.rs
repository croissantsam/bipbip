//! Minimal `URL` and `URLSearchParams` implementations (M4 subset).

use crate::{Function, Interpreter, Value};
use std::rc::Rc;
use std::cell::RefCell;

pub fn install(interp: &mut Interpreter) {
    let url_ctor = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_it, _t, args| {
        let input = args.first().map(|v| v.to_string()).unwrap_or_default();
        let base = args.get(1).map(|v| v.to_string());

        // Resolve relative inputs against an optional base.
        let mut s = input.clone();
        if !s.contains("://") {
            if let Some(b) = base {
                if s.starts_with('/') {
                    if let Some(i) = b.find("://") {
                        let origin_end = b[i + 3..]
                            .find('/')
                            .map(|j| i + 3 + j)
                            .unwrap_or(b.len());
                        s = format!("{}{}", &b[..origin_end], s);
                    }
                } else if s.starts_with('?') || s.starts_with('#') {
                    if let Some(i) = b.find("://") {
                        let path_end = b
                            .find('?')
                            .or_else(|| b.find('#'))
                            .unwrap_or(b.len());
                        s = format!("{}{}", &b[..path_end], s);
                    }
                } else {
                    if let Some(i) = b.find("://") {
                        let origin_end = b[i + 3..]
                            .find('/')
                            .map(|j| i + 3 + j)
                            .unwrap_or(b.len());
                        let base_path = &b[origin_end..];
                        let dir = base_path
                            .rfind('/')
                            .map(|j| &base_path[..=j])
                            .unwrap_or("/");
                        s = format!("{}{}{}", &b[..origin_end], dir, s);
                    }
                }
            }
        }

        // Split off hash and search.
        let mut hash = String::new();
        let mut search = String::new();
        let mut main = s.clone();
        if let Some(i) = main.find('#') {
            hash = main[i..].to_string();
            main.truncate(i);
        }
        if let Some(i) = main.find('?') {
            search = main[i..].to_string();
            main.truncate(i);
        }

        // authority + path
        let (authority, path) = if let Some(i) = main.find("://") {
            let rest = &main[i + 3..];
            if let Some(j) = rest.find('/') {
                let auth_end = i + 3 + j;
                (main[i + 3..auth_end].to_string(), main[auth_end..].to_string())
            } else {
                (rest.to_string(), "/".to_string())
            }
        } else if let Some(i) = main.find('/') {
            (main[..i].to_string(), main[i..].to_string())
        } else {
            (main.clone(), "/".to_string())
        };

        let protocol = s
            .find("://")
            .map(|i| format!("{}:", &s[..i]))
            .unwrap_or_default();

        let (hostname, port) = if let Some(i) = authority.rfind(':') {
            (authority[..i].to_string(), authority[i + 1..].to_string())
        } else {
            (authority.clone(), String::new())
        };
        let host = if port.is_empty() {
            hostname.clone()
        } else {
            format!("{}:{}", hostname, port)
        };
        let origin = if protocol.is_empty() {
            String::new()
        } else {
            format!("{}//{}", protocol, host)
        };
        let path = if path.is_empty() {
            "/".to_string()
        } else {
            path
        };
        let href = if protocol.is_empty() {
            s.clone()
        } else {
            format!(
                "{}//{}{}{}{}",
                protocol, host, path, search, hash
            )
        };

        let inst = Value::object();
        {
            let mut o = inst.as_object().borrow_mut();
            o.set("href", Value::string(href.clone()));
            o.set(
                "protocol",
                Value::string(if protocol.is_empty() {
                    String::new()
                } else {
                    format!("{}:", protocol.trim_end_matches(':'))
                }),
            );
            o.set("host", Value::string(host.clone()));
            o.set("hostname", Value::string(hostname.clone()));
            o.set("port", Value::string(port.clone()));
            o.set("pathname", Value::string(path.clone()));
            o.set("search", Value::string(search.clone()));
            o.set("hash", Value::string(hash.clone()));
            o.set("origin", Value::string(origin.clone()));
        }
        let href_c = href.clone();
        inst.as_object().borrow_mut().set(
            "toString",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                move |_i, _t, _a| Ok(Value::string(href_c.clone())),
            )))),
        );
        let href_c = href.clone();
        inst.as_object().borrow_mut().set(
            "toJSON",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                move |_i, _t, _a| Ok(Value::string(href_c.clone())),
            )))),
        );
        Ok(inst)
    }))));
    interp.global().borrow_mut().define("URL".to_string(), url_ctor);

    // URLSearchParams
    let usp_ctor = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_it, _t, args| {
        let mut pairs: Vec<(String, String)> = Vec::new();
        match args.first() {
            // A query string: "?a=1&b=2".
            Some(Value::String(s)) => {
                let q = s.trim_start_matches('?');
                for part in q.split('&') {
                    if part.is_empty() {
                        continue;
                    }
                    let mut kv = part.splitn(2, '=');
                    let k = kv.next().unwrap_or("").to_string();
                    let v = kv.next().unwrap_or("").to_string();
                    pairs.push((decode_component(&k), decode_component(&v)));
                }
            }
            // A record: { a: 1, b: 2 }.
            Some(Value::Object(o)) if !o.borrow().is_array => {
                let props: Vec<(String, String)> = o
                    .borrow()
                    .ordered()
                    .into_iter()
                    .map(|(k, v)| (k, v.to_string()))
                    .collect();
                pairs.extend(props);
            }
            // A sequence of [key, value] pairs.
            Some(Value::Object(o)) if o.borrow().is_array => {
                let items = o.borrow().elements.clone();
                for item in items {
                    if let Value::Object(p) = item {
                        let p = p.borrow();
                        if p.is_array && p.elements.len() >= 2 {
                            pairs.push((p.elements[0].to_string(), p.elements[1].to_string()));
                        }
                    }
                }
            }
            _ => {}
        }
        let arr: Vec<Value> = pairs
            .into_iter()
            .map(|(k, v)| Value::array(vec![Value::string(k), Value::string(v)]))
            .collect();
        let inst = Value::object();
        inst.as_object().borrow_mut().set("__p", Value::array(arr));

        // get
        inst.as_object().borrow_mut().set(
            "get",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, this, args| {
                let name = args.first().map(|v| v.to_string()).unwrap_or_default();
                if let Value::Object(o) = this {
                    if let Some(Value::Object(a)) = o.borrow().get("__p").cloned() {
                        for pair in a.borrow().elements.iter() {
                            if let Value::Object(p) = pair {
                                let p = p.borrow();
                                if p.elements.first().map(|v| v.to_string()).as_deref()
                                    == Some(name.as_str())
                                {
                                    return Ok(p.elements.get(1).cloned().unwrap_or(Value::Null));
                                }
                            }
                        }
                    }
                }
                Ok(Value::Null)
            })))),
        );

        // has
        inst.as_object().borrow_mut().set(
            "has",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, this, args| {
                let name = args.first().map(|v| v.to_string()).unwrap_or_default();
                if let Value::Object(o) = this {
                    if let Some(Value::Object(a)) = o.borrow().get("__p").cloned() {
                        for pair in a.borrow().elements.iter() {
                            if let Value::Object(p) = pair {
                                let p = p.borrow();
                                if p.elements.first().map(|v| v.to_string()).as_deref()
                                    == Some(name.as_str())
                                {
                                    return Ok(Value::Bool(true));
                                }
                            }
                        }
                    }
                }
                Ok(Value::Bool(false))
            })))),
        );

        // append
        inst.as_object().borrow_mut().set(
            "append",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, this, args| {
                let name = args.first().map(|v| v.to_string()).unwrap_or_default();
                let value = args.get(1).map(|v| v.to_string()).unwrap_or_default();
                if let Value::Object(o) = this {
                    if let Some(Value::Object(a)) = o.borrow().get("__p").cloned() {
                        a.borrow_mut().elements.push(Value::array(vec![
                            Value::string(name),
                            Value::string(value),
                        ]));
                    }
                }
                Ok(Value::Undefined)
            })))),
        );

        // set
        inst.as_object().borrow_mut().set(
            "set",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, this, args| {
                let name = args.first().map(|v| v.to_string()).unwrap_or_default();
                let value = args.get(1).map(|v| v.to_string()).unwrap_or_default();
                if let Value::Object(o) = this {
                    if let Some(Value::Object(a)) = o.borrow().get("__p").cloned() {
                        let mut elems = a.borrow_mut().elements.clone();
                        let matches: Vec<usize> = elems
                            .iter()
                            .enumerate()
                            .filter_map(|(i, pair)| match pair {
                                Value::Object(p) => (p.borrow().elements.first().map(|v| v.to_string())
                                    == Some(name.clone())).then_some(i),
                                _ => None,
                            })
                            .collect();
                        match matches.first() {
                            // Replace the first matching pair's value in place,
                            // then drop any further pairs with the same name.
                            Some(&first) => {
                                if let Value::Object(p) = &elems[first] {
                                    let mut p = p.borrow_mut();
                                    if p.elements.len() >= 2 {
                                        p.elements[1] = Value::string(value);
                                    } else {
                                        p.elements.push(Value::string(value));
                                    }
                                }
                                let mut to_drop = std::collections::HashSet::new();
                                for i in matches.iter().skip(1) {
                                    to_drop.insert(*i);
                                }
                                let mut idx = 0;
                                elems.retain(|_| {
                                    let keep = !to_drop.contains(&idx);
                                    idx += 1;
                                    keep
                                });
                            }
                            // No existing pair: append a new one.
                            None => elems.push(Value::array(vec![
                                Value::string(name),
                                Value::string(value),
                            ])),
                        }
                        a.borrow_mut().elements = elems;
                    }
                }
                Ok(Value::Undefined)
            })))),
        );

        // delete
        inst.as_object().borrow_mut().set(
            "delete",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, this, args| {
                let name = args.first().map(|v| v.to_string()).unwrap_or_default();
                if let Value::Object(o) = this {
                    if let Some(Value::Object(a)) = o.borrow().get("__p").cloned() {
                        a.borrow_mut().elements.retain(|pair| {
                            if let Value::Object(p) = pair {
                                let p = p.borrow();
                                p.elements.first().map(|v| v.to_string()).as_deref()
                                    != Some(name.as_str())
                            } else {
                                true
                            }
                        });
                    }
                }
                Ok(Value::Undefined)
            })))),
        );

        // toString
        inst.as_object().borrow_mut().set(
            "toString",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, this, _a| {
                let mut out = Vec::new();
                if let Value::Object(o) = this {
                    if let Some(Value::Object(a)) = o.borrow().get("__p").cloned() {
                        for pair in a.borrow().elements.iter() {
                            if let Value::Object(p) = pair {
                                let p = p.borrow();
                                let k = p.elements.first().map(|v| v.to_string()).unwrap_or_default();
                                let v = p.elements.get(1).map(|v| v.to_string()).unwrap_or_default();
                                out.push(format!("{}={}", k, v));
                            }
                        }
                    }
                }
                Ok(Value::string(out.join("&")))
            })))),
        );

        // entries() -> [[key, value], ...]
        inst.as_object().borrow_mut().set(
            "entries",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, this, _a| {
                let out = pairs_of(&this)
                    .into_iter()
                    .map(|(k, v)| Value::array(vec![k, v]))
                    .collect::<Vec<_>>();
                Ok(Value::array(out))
            })))),
        );

        // keys() -> [key, ...]
        inst.as_object().borrow_mut().set(
            "keys",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, this, _a| {
                let out = pairs_of(&this).into_iter().map(|(k, _)| k).collect::<Vec<_>>();
                Ok(Value::array(out))
            })))),
        );

        // values() -> [value, ...]
        inst.as_object().borrow_mut().set(
            "values",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, this, _a| {
                let out = pairs_of(&this).into_iter().map(|(_, v)| v).collect::<Vec<_>>();
                Ok(Value::array(out))
            })))),
        );

        // forEach(callback, thisArg?)
        inst.as_object().borrow_mut().set(
            "forEach",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|it, this, args| {
                let cb = args.first().cloned().unwrap_or(Value::Undefined);
                let this_arg = args.get(1).cloned().unwrap_or(Value::Undefined);
                for (k, v) in pairs_of(&this) {
                    it.invoke(this_arg.clone(), cb.clone(), vec![v, k, this.clone()])?;
                }
                Ok(Value::Undefined)
            })))),
        );

        // sort() — sort pairs by key name (stable).
        inst.as_object().borrow_mut().set(
            "sort",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, this, _a| {
                if let Value::Object(o) = &this {
                    if let Some(Value::Object(a)) = o.borrow().get("__p").cloned() {
                        a.borrow_mut().elements.sort_by(|x, y| {
                            let key = |v: &Value| match v {
                                Value::Object(p) => p.borrow().elements.first().map(|s| s.to_string()).unwrap_or_default(),
                                other => other.to_string(),
                            };
                            key(x).cmp(&key(y))
                        });
                    }
                }
                Ok(Value::Undefined)
            })))),
        );

        Ok(inst)
    }))));
    interp.global().borrow_mut().define("URLSearchParams".to_string(), usp_ctor);
}
/// The `(key, value)` pairs backing a `URLSearchParams` instance.
fn pairs_of(this: &Value) -> Vec<(Value, Value)> {
    let items = match this {
        Value::Object(o) => match o.borrow().get("__p").cloned() {
            Some(Value::Object(a)) if a.borrow().is_array => a.borrow().elements.clone(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    };
    items
        .into_iter()
        .filter_map(|p| match p {
            Value::Object(o) => {
                let b = o.borrow();
                Some((b.elements.first()?.clone(), b.elements.get(1)?.clone()))
            }
            _ => None,
        })
        .collect()
}

/// Percent-decode a `application/x-www-form-urlencoded` component.
fn decode_component(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(b) => {
                        out.push(b);
                        i += 3;
                    }
                    Err(_) => {
                        out.push(bytes[i]);
                        i += 1;
                    }
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
