//! Property get/set (member access).
//!
//! Split out of runtime.rs. `Interpreter` methods; `pub(crate)` so sibling
//! submodules and the parent can call them. Access the parent's private free
//! helpers, thread_locals, and `Interpreter` fields via `use crate::runtime::*`.

use std::cell::RefCell;
use std::rc::Rc;
use crate::ast::*;
use crate::error::*;
use crate::value::*;
use crate::runtime::*;

impl<'a> Interpreter<'a> {

    pub(crate)     fn get_member(&mut self, o: &Value, key: &str) -> Result<Value> {
        self.profile.member_gets += 1;
        // Lenient: undefined/null .call/.apply -> no-op (framework bundles call
        // .call on a temporarily-undefined superclass during circular init).
        if matches!(o, Value::Undefined | Value::Null) && (key == "call" || key == "apply" || key == "remove") {
            return Ok(Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined))))));
        }
        // Host objects first. Treat a null return as "not found" so we keep
        // looking (e.g. on the prototype chain) instead of surfacing null as
        // a callable value.
        if let Some(v) = self.ctx.get_prop(o, key) {
            if !matches!(v, Value::Null) {
                return Ok(v);
            }
        }
        // RegExp instances: expose exec/test (backed by the internal matcher).
        if key == "exec" || key == "test" {
            if let Value::Object(obj) = o {
                let is_re = matches!(obj.borrow().get("__isRegExp"), Some(Value::Bool(true)));
                if is_re {
                    let src = match obj.borrow().get("source") {
                        Some(Value::String(s)) => s.to_string(),
                        _ => String::new(),
                    };
                    let flags = match obj.borrow().get("flags") {
                        Some(Value::String(s)) => s.to_string(),
                        _ => String::new(),
                    };
                    let is_test = key == "test";
                    return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                        move |_it, _this, args| {
                            let s = args.first().map(|v| v.to_string()).unwrap_or_default();
                            let ms = crate::regex::find_matches_with_flags(&src, &flags, &s, false);
                            if is_test {
                                return Ok(Value::Bool(!ms.is_empty()));
                            }
                            match ms.into_iter().next() {
                                Some((start, end)) => {
                                    let matched: String = s.chars().skip(start).take(end - start).collect();
                                    let arr = Value::array(vec![Value::string(matched)]);
                                    if let Value::Object(a) = &arr {
                                        let mut a = a.borrow_mut();
                                        a.set("index", Value::Number(start as f64));
                                        a.set("input", Value::string(s.clone()));
                                    }
                                    Ok(arr)
                                }
                                None => Ok(Value::Null),
                            }
                        },
                    )))));
                }
            }
        }
        if let Value::Function(f) = o {
            let ptr = Rc::as_ptr(f) as usize;
            let found = FN_PROPS.with(|m| {
                m.borrow().get(&ptr).and_then(|p| p.borrow().get(key).cloned())
            });
            if let Some(v) = found { return Ok(v); }
            // Function.prototype.toString (native functions have no source text).
            if key == "toString" {
                return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                    move |_i, _t, _a| Ok(Value::string("function () { [native code] }")),
                )))));
            }
        }
        match o {
            Value::Bool(b) => {
                let bv = *b;
                if key == "toString" {
                    return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                        move |_i, _t, _a| Ok(Value::string(if bv { "true" } else { "false" })),
                    )))));
                }
                if key == "valueOf" {
                    return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                        move |_i, _t, _a| Ok(Value::Bool(bv)),
                    )))));
                }
                return Ok(Value::Undefined);
            }
            Value::Number(n) => {
                let num = *n;
                match key {
                    "toString" => {
                        return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                            move |_i, _t, a| {
                                let radix = a.first().map(|v| v.to_number() as u32).unwrap_or(10);
                                if radix == 10 {
                                    Ok(Value::string(fmt_number_pub(num)))
                                } else {
                                    Ok(Value::string(format_radix(num, radix)))
                                }
                            },
                        )))));
                    }
                    "toFixed" => {
                        return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                            move |_i, _t, a| {
                                let digits = a.first().map(|v| v.to_number() as usize).unwrap_or(0).min(10);
                                Ok(Value::string(format!("{:.1$}", num, digits)))
                            },
                        )))));
                    }
                    "toPrecision" => {
                        return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                            move |_i, _t, a| {
                                let digits = a.first().map(|v| v.to_number() as usize).unwrap_or(6).max(1);
                                Ok(Value::string(format!("{:.1$}", num, digits.saturating_sub(1))))
                            },
                        )))));
                    }
                    _ => return Ok(Value::Undefined),
                }
            }
            Value::String(s) => {
                if let Ok(idx) = key.parse::<usize>() {
                    if let Some(c) = s.chars().nth(idx) {
                        return Ok(Value::string(c.to_string()));
                    }
                }
                if key == "length" {
                    return Ok(Value::Number(s.chars().count() as f64));
                }
                if key == "toString" || key == "valueOf" {
                    let sv = s.to_string();
                    return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                        move |_i, _t, _a| Ok(Value::string(sv.clone())),
                    )))));
                }
                if key == "indexOf" {
                    let s = s.clone();
                    return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                        move |_it, _t, args| {
                            let needle = args.first().map(|v| v.to_string()).unwrap_or_default();
                            let from: i64 = args.get(1).map(|v| v.to_number() as i64).unwrap_or(0);
                            let chars: Vec<char> = s.chars().collect();
                            let len = chars.len() as i64;
                            // Clamp fromIndex: negative counts from the end, > len pins to len.
                            let start = if from < 0 { (len + from).max(0) } else { from.min(len) } as usize;
                            if needle.is_empty() {
                                return Ok(Value::Number(start as f64));
                            }
                            let hay: String = chars[start..].iter().collect();
                            let idx = hay
                                .find(&needle)
                                .map(|i| hay[..i].chars().count() as i64 + start as i64)
                                .unwrap_or(-1);
                            Ok(Value::Number(idx as f64))
                        },
                    )))));
                }
                if key == "substring" {
                    let s = s.clone();
                    return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                        move |_it, _t, args| {
                            let chars: Vec<char> = s.chars().collect();
                            let len = chars.len() as i64;
                            let mut a = args.first().map(|v| v.to_number() as i64).unwrap_or(0).max(0).min(len);
                            let mut b = args.get(1).map(|v| v.to_number() as i64).unwrap_or(len).max(0).min(len);
                            if a > b { std::mem::swap(&mut a, &mut b); }
                            let out: String = chars[a as usize..b as usize].iter().collect();
                            Ok(Value::string(out))
                        },
                    )))));
                }
                if key == "slice" {
                    let s = s.clone();
                    return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                        move |_it, _t, args| {
                            let chars: Vec<char> = s.chars().collect();
                            let len = chars.len() as i64;
                            let mut a = args.first().map(|v| v.to_number() as i64).unwrap_or(0);
                            if a < 0 { a = (len + a).max(0); } else { a = a.min(len); }
                            let mut b = args.get(1).map(|v| v.to_number() as i64).unwrap_or(len);
                            if b < 0 { b = (len + b).max(0); } else { b = b.min(len); }
                            if b < a { b = a; }
                            let out: String = chars[a as usize..b as usize].iter().collect();
                            Ok(Value::string(out))
                        },
                    )))));
                }
                if key == "substr" {
                    let s = s.clone();
                    return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                        move |_i, _t, args| {
                            let chars: Vec<char> = s.chars().collect();
                            let len = chars.len() as i64;
                            let mut start = args.first().map(|v| v.to_number() as i64).unwrap_or(0);
                            if start < 0 { start = (len + start).max(0); } else { start = start.min(len); }
                            let count = args.get(1).map(|v| v.to_number() as i64).unwrap_or(len);
                            let end = (start + count.max(0)).min(len).max(start) as usize;
                            Ok(Value::string(chars[start as usize..end].iter().collect::<String>()))
                        },
                    )))));
                }
                if key == "trim" { let s = s.trim().to_string(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,_a| Ok(Value::string(s.clone()))))))); }
                // trimStart/trimEnd/startsWith/endsWith/includes/toUpperCase/toLowerCase/charAt/replace/split
                if key == "trimStart" { let s = s.trim_start().to_string(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,_a| Ok(Value::string(s.clone()))))))); }
                if key == "trimEnd" { let s = s.trim_end().to_string(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,_a| Ok(Value::string(s.clone()))))))); }
                if key == "startsWith" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| Ok(Value::Bool(s.starts_with(&a.first().map(|v|v.to_string()).unwrap_or_default())))))))); }
                if key == "endsWith" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| Ok(Value::Bool(s.ends_with(&a.first().map(|v|v.to_string()).unwrap_or_default())))))))); }
                if key == "includes" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| Ok(Value::Bool(s.contains(&a.first().map(|v|v.to_string()).unwrap_or_default())))))))); }
                if key == "toUpperCase" { let s = s.to_uppercase(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,_a| Ok(Value::string(s.clone()))))))); }
                if key == "toLowerCase" { let s = s.to_lowercase(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,_a| Ok(Value::string(s.clone()))))))); }
                if key == "search" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
                    let pat = a.first().cloned().unwrap_or(Value::Undefined);
                    let (src, flags) = if let Value::Object(o) = &pat {
                        let b = o.borrow();
                        (
                            b.get("source").map(|v| v.to_string()).unwrap_or_default(),
                            b.get("flags").map(|v| v.to_string()).unwrap_or_default(),
                        )
                    } else {
                        (pat.to_string(), String::new())
                    };
                    let idx = crate::regex::find_matches_with_flags(&src, &flags, &s, false).into_iter().next().map(|(i,_)| i as f64).unwrap_or(-1.0);
                    Ok(Value::Number(idx))
                }))))); }
                if key == "concat" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| { let mut out = s.to_string(); for x in a { out.push_str(&x.to_string()); } Ok(Value::string(out)) }))))); }
                if key == "charAt" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| { let i=a.first().map(|v|v.to_number() as usize).unwrap_or(0); let ch=s.chars().nth(i).map(|c|c.to_string()).unwrap_or_default(); Ok(Value::string(ch)) }))))); }
                if key == "charCodeAt" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| { let i=a.first().map(|v|v.to_number() as usize).unwrap_or(0); match s.chars().nth(i) { Some(c) => Ok(Value::Number(c as u32 as f64)), None => Ok(Value::Number(f64::NAN)) } }))))); }
                if key == "codePointAt" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| { let i=a.first().map(|v|v.to_number() as usize).unwrap_or(0); match s.chars().nth(i) { Some(c) => Ok(Value::Number(c as u32 as f64)), None => Ok(Value::Undefined) } }))))); }
                if key == "at" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| { let chars: Vec<char> = s.chars().collect(); let len = chars.len() as i64; let mut i = a.first().map(|v| v.to_number() as i64).unwrap_or(0); if i < 0 { i += len; } if i < 0 || i >= len { return Ok(Value::Undefined); } Ok(Value::string(chars[i as usize].to_string())) }))))); }
                if key == "replace" {
                    let s = s.clone();
                    return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, a| {
                        let pattern = a.first().cloned().unwrap_or(Value::Undefined);
                        let to = a.get(1).cloned().unwrap_or(Value::Undefined);
                        let is_regex = matches!(&pattern, Value::Object(o) if matches!(o.borrow().get("__isRegExp"), Some(Value::Bool(true))));
                        if is_regex {
                            let (src, flags) = if let Value::Object(o) = &pattern {
                                let b = o.borrow();
                                (
                                    b.get("source").map(|v| v.to_string()).unwrap_or_default(),
                                    b.get("flags").map(|v| v.to_string()).unwrap_or_default(),
                                )
                            } else {
                                (String::new(), String::new())
                            };
                            let groups = regex_group_patterns(&src);
                            match &to {
                                Value::Function(_) => {
                                    let out = crate::regex::replace_with_flags(&src, &flags, &s, |m| {
                                        let mut argv = vec![Value::string(m)];
                                        for g in &groups {
                                            let span = crate::regex::find_matches_with_flags(g, &flags, m, false).into_iter().next();
                                            argv.push(match span {
                                                Some((a, b)) => Value::string(m.chars().skip(a).take(b - a).collect::<String>()),
                                                None => Value::Undefined,
                                            });
                                        }
                                        match it.invoke(Value::Undefined, to.clone(), argv) {
                                            Ok(v) => v.to_string(),
                                            Err(_) => String::new(),
                                        }
                                    });
                                    Ok(Value::string(out))
                                }
                                _ => {
                                    let rep = to.to_string();
                                    let out = crate::regex::replace_with_flags(&src, &flags, &s, |m| {
                                        if !rep.contains('$') {
                                            return rep.clone();
                                        }
                                        let mut res = String::with_capacity(rep.len());
                                        let chars: Vec<char> = rep.chars().collect();
                                        let mut i = 0;
                                        while i < chars.len() {
                                            if chars[i] == '$' && i + 1 < chars.len() {
                                                match chars[i + 1] {
                                                    '$' => { res.push('$'); i += 2; continue; }
                                                    '&' => { res.push_str(m); i += 2; continue; }
                                                    d if d.is_ascii_digit() => {
                                                        let idx = (d as usize - '0' as usize);
                                                        if idx >= 1 && idx <= groups.len() {
                                                            if let Some((a, b)) = crate::regex::find_matches_with_flags(&groups[idx - 1], &flags, m, false).into_iter().next() {
                                                                res.push_str(&m.chars().skip(a).take(b - a).collect::<String>());
                                                            }
                                                            i += 2;
                                                            continue;
                                                        }
                                                    }
                                                    _ => {}
                                                }
                                            }
                                            res.push(chars[i]);
                                            i += 1;
                                        }
                                        res
                                    });
                                    Ok(Value::string(out))
                                }
                            }
                        } else {
                            let from = pattern.to_string();
                            let rep = to.to_string();
                            Ok(Value::string(s.replacen(&from, &rep, 1)))
                        }
                    })))));
                }
                if key == "replaceAll" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| { let from=a.first().map(|v|v.to_string()).unwrap_or_default(); let to=a.get(1).map(|v|v.to_string()).unwrap_or_default(); Ok(Value::string(s.replace(&from,&to))) }))))); }
                if key == "split" {
                    let s = s.clone();
                    return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, a| {
                        let sep_val = a.first().cloned().unwrap_or(Value::Undefined);
                        if matches!(sep_val, Value::Undefined) {
                            return Ok(Value::array(vec![Value::string(s.to_string())]));
                        }
                        if let Value::Object(o) = &sep_val {
                            let ob = o.borrow();
                            if matches!(ob.get("__isRegExp"), Some(Value::Bool(true))) {
                                let src = ob.get("source").map(|v| v.to_string()).unwrap_or_default();
                                let flags = ob.get("flags").map(|v| v.to_string()).unwrap_or_default();
                                let spans = crate::regex::find_matches_with_flags(&src, &flags, &s, true);
                                let chars: Vec<char> = s.chars().collect();
                                let mut parts = Vec::new();
                                let mut last = 0;
                                for (a, b) in spans {
                                    if a < last { continue; }
                                    parts.push(Value::string(chars[last..a].iter().collect::<String>()));
                                    last = b;
                                }
                                parts.push(Value::string(chars[last..].iter().collect::<String>()));
                                return Ok(Value::array(parts));
                            }
                        }
                        let sep = sep_val.to_string();
                        let parts: Vec<Value> = if sep.is_empty() {
                            s.chars().map(|c| Value::string(c.to_string())).collect()
                        } else {
                            s.split(&sep).map(|p| Value::string(p.to_string())).collect()
                        };
                        Ok(Value::array(parts))
                    })))));
                }
                if key == "match" {
                    let s = s.clone();
                    return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
                        let pattern = a.first().cloned().unwrap_or(Value::Undefined);
                        let (src, flags) = if let Value::Object(o) = &pattern {
                            let ob = o.borrow();
                            if matches!(ob.get("__isRegExp"), Some(Value::Bool(true))) {
                                (
                                    ob.get("source").map(|v| v.to_string()).unwrap_or_default(),
                                    ob.get("flags").map(|v| v.to_string()).unwrap_or_default(),
                                )
                            } else {
                                (pattern.to_string(), String::new())
                            }
                        } else {
                            (pattern.to_string(), String::new())
                        };
                        let global = flags.contains('g');
                        let ms = crate::regex::find_matches_with_flags(&src, &flags, &s, global);
                        if ms.is_empty() {
                            return Ok(Value::Null);
                        }
                        let mut out = Vec::new();
                        for (a, b) in ms {
                            out.push(Value::string(s.chars().skip(a).take(b - a).collect::<String>()));
                        }
                        Ok(Value::array(out))
                    })))));
                }
                if key == "padStart" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
                    let target_len = a.first().map(|v| v.to_number() as usize).unwrap_or(0);
                    let pad = a.get(1).map(|v| v.to_string()).unwrap_or_else(|| " ".to_string());
                    if s.len() >= target_len || pad.is_empty() { return Ok(Value::string(s.to_string())); }
                    let mut result = String::new();
                    let pad_chars: Vec<char> = pad.chars().collect();
                    while result.chars().count() + s.len() < target_len {
                        result.extend(pad_chars.iter().cloned());
                    }
                    let needed = target_len - s.len();
                    let take = needed.min(result.chars().count());
                    let pad_part: String = result.chars().take(take).collect();
                    Ok(Value::string(format!("{}{}", pad_part, s)))
                }))))); }
                if key == "padEnd" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
                    let target_len = a.first().map(|v| v.to_number() as usize).unwrap_or(0);
                    let pad = a.get(1).map(|v| v.to_string()).unwrap_or_else(|| " ".to_string());
                    if s.len() >= target_len || pad.is_empty() { return Ok(Value::string(s.to_string())); }
                    let mut result = s.to_string();
                    let pad_chars: Vec<char> = pad.chars().collect();
                    while result.len() < target_len {
                        result.extend(pad_chars.iter().cloned());
                    }
                    result.truncate(target_len);
                    Ok(Value::string(result))
                }))))); }
                if key == "repeat" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
                    let count = a.first().map(|v| v.to_number() as usize).unwrap_or(0);
                    let mut result = String::new();
                    for _ in 0..count { result.push_str(&s); }
                    Ok(Value::string(result))
                }))))); }
                if key == "matchAll" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |it,_t,a| {
                    let pattern = a.first().cloned().unwrap_or(Value::Undefined);
                    let (src, flags) = if let Value::Object(o) = &pattern {
                        let ob = o.borrow();
                        (
                            ob.get("source").map(|v| v.to_string()).unwrap_or_default(),
                            ob.get("flags").map(|v| v.to_string()).unwrap_or_default(),
                        )
                    } else {
                        (String::new(), String::new())
                    };
                    let matches = crate::regex::find_matches_with_flags(&src, &flags, &s, true);
                    let mut out = Vec::new();
                    for (a, b) in matches {
                        let m: String = s.chars().skip(a).take(b - a).collect();
                        let arr = Value::array(vec![Value::string(m)]);
                        if let Value::Object(o) = &arr { o.borrow_mut().set("index", Value::Number(a as f64)); }
                        out.push(arr);
                    }
                    Ok(Value::array(out))
                }))))); }
                Ok(string_prop(s, key))
            }
            Value::Promise(p) => self.promise_member(p, key),
            Value::Symbol(id, desc) => {
                let id = *id;
                let desc = desc.clone();
                match key {
                    "description" => Ok(desc.map(Value::String).unwrap_or(Value::Undefined)),
                    "toString" => Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                        Ok(Value::string(format!("Symbol({})", desc.as_deref().unwrap_or(""))))
                    }))))),
                    "valueOf" => Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                        Ok(Value::Symbol(id, desc.clone()))
                    }))))),
                    _ => Ok(Value::Undefined),
                }
            }
            Value::Function(f) if key == "prototype" => {
                Ok(fn_proto_get_or_create(&f))
            }
            Value::Function(_) if key == "from" => {
                // Array.from(iterable)
                Ok(Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                    let src = a.first().cloned().unwrap_or(Value::Undefined);
                    if let Value::Object(o) = &src {
                        let o = o.borrow();
                        if o.is_array { return Ok(Value::array(o.elements.clone())); }
                        if !o.elements.is_empty() { return Ok(Value::array(o.elements.clone())); }
                    }
                    Ok(Value::array(Vec::new()))
                })))))
            }
            Value::Function(f) if key == "bind" => {
                let f = f.clone();
                return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                    move |_it, _t, args| {
                        let bound_this = args.first().cloned().unwrap_or(Value::Undefined);
                        let bound_args: Vec<Value> = args.iter().skip(1).cloned().collect();
                        let f = f.clone();
                        Ok(Value::Function(Rc::new(Function::Native(Box::new(move |it2, _t2, rest| {
                            let mut all = bound_args.clone();
                            all.extend(rest.iter().cloned());
                            it2.invoke(bound_this.clone(), Value::Function(f.clone()), all)
                        })))))
                    },
                )))));
            }
            Value::Function(_) if key == "fromCharCode" || key == "fromCodePoint" => {
                let point = key == "fromCodePoint";
                Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, a| {
                    let s: String = a.iter().map(|v| {
                        let n = v.to_number() as u32;
                        char::from_u32(n).unwrap_or('\u{fffd}')
                    }).collect();
                    let _ = point;
                    Ok(Value::string(s))
                })))))
            }
            Value::Function(f) if SYMBOL_CTOR.with(|c| c.get() == Rc::as_ptr(f) as usize) && key == "for" => {
                Ok(Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                    let desc = a.first().map(|v| v.to_string()).unwrap_or_else(|| "undefined".to_string());
                    Ok(symbol_for(&desc))
                })))))
            }
            Value::Function(f) if SYMBOL_CTOR.with(|c| c.get() == Rc::as_ptr(f) as usize) && key == "keyFor" => {
                Ok(Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                    let v = a.first().cloned().unwrap_or(Value::Undefined);
                    Ok(symbol_key_for(&v))
                })))))
            }
            Value::Function(f)
                if SYMBOL_CTOR.with(|c| c.get() == Rc::as_ptr(f) as usize)
                    && matches!(key, "iterator" | "asyncIterator" | "toStringTag" | "species" | "hasInstance" | "toPrimitive" | "unscopables" | "match" | "matchAll" | "replace" | "search" | "split" | "isConcatSpreadable") =>
            {
                Ok(well_known_symbol(&format!("Symbol.{key}")))
            }
            Value::Function(f) if key == "call" || key == "apply" => {
                let f = f.clone();
                let is_apply = key == "apply";
                Ok(Value::Function(Rc::new(Function::Native(Box::new(
                    move |it, _t, args| {
                        let this = args.first().cloned().unwrap_or(Value::Undefined);
                        let rest: Vec<Value> = if is_apply {
                            match args.get(1) {
                                Some(Value::Object(o)) if o.borrow().is_array => o.borrow().elements.clone(),
                                _ => Vec::new(),
                            }
                        } else {
                            args.iter().skip(1).cloned().collect()
                        };
                        it.invoke(this, Value::Function(f.clone()), rest)
                    },
                )))))
            }
            Value::Function(_) if key == "resolve" || key == "reject" => {
                // Promise.resolve / Promise.reject statics.
                let reject = key == "reject";
                Ok(Value::Function(Rc::new(Function::Native(Box::new(
                    move |it, _t, args| {
                        let p = it.new_promise();
                        let v = args.first().cloned().unwrap_or(Value::Undefined);
                        if reject {
                            it.reject_promise(p.clone(), v)?;
                        } else {
                            it.resolve_promise(p.clone(), v)?;
                        }
                        Ok(Value::Promise(p))
                    },
                )))))
            }
            Value::Function(_) if key == "getOwnPropertyNames" || key == "keys" || key == "values" || key == "getOwnPropertySymbols" => {
                let mode = key.to_string();
                Ok(Value::Function(Rc::new(Function::Native(Box::new(
                    move |_it, _t, args| {
                        let src = args.first().cloned().unwrap_or(Value::Undefined);
                        if mode == "values" {
                            Ok(Value::array(object_values(&src)))
                        } else if mode == "getOwnPropertySymbols" {
                            Ok(Value::array(object_symbols(&src)))
                        } else {
                            Ok(Value::array(object_keys(&src)))
                        }
                    },
                )))))
            }
            Value::Function(_) if key == "race" || key == "all" || key == "allSettled" || key == "any" => {
                // Promise.race / Promise.all / Promise.allSettled / Promise.any statics.
                let is_all = key == "all";
                let is_all_settled = key == "allSettled";
                let is_any = key == "any";
                Ok(Value::Function(Rc::new(Function::Native(Box::new(
                    move |it, _t, args| {
                        let p = it.new_promise();
                        let items: Vec<Value> = match args.first() {
                            Some(Value::Object(o)) if o.borrow().is_array => o.borrow().elements.clone(),
                            _ => Vec::new(),
                        };
                        if is_all {
                            let results = Rc::new(RefCell::new(vec![Value::Undefined; items.len()]));
                            let remaining = Rc::new(RefCell::new(items.len()));
                            if items.is_empty() {
                                it.resolve_promise(p.clone(), Value::array(Vec::new()))?;
                            }
                            for (i, v) in items.into_iter().enumerate() {
                                if let Value::Promise(inner) = v {
                                    let p_ok = p.clone();
                                    let r_ok = results.clone();
                                    let rem_ok = remaining.clone();
                                    let on_ok = Value::Function(Rc::new(Function::Native(Box::new(
                                        move |it2, _t2, a2| {
                                            let v = a2.first().cloned().unwrap_or(Value::Undefined);
                                            r_ok.borrow_mut()[i] = v;
                                            let mut rem = rem_ok.borrow_mut();
                                            *rem -= 1;
                                            if *rem == 0 {
                                                it2.resolve_promise(p_ok.clone(), Value::array(r_ok.borrow().clone()))?;
                                            }
                                            Ok(Value::Undefined)
                                        },
                                    ))));
                                    let p_err = p.clone();
                                    let on_err = Value::Function(Rc::new(Function::Native(Box::new(
                                        move |it2, _t2, a2| {
                                            let v = a2.first().cloned().unwrap_or(Value::Undefined);
                                            it2.reject_promise(p_err.clone(), v).map(|_| Value::Undefined)
                                        },
                                    ))));
                                    it.attach_reaction(inner, on_ok, on_err);
                                } else {
                                    results.borrow_mut()[i] = v;
                                    let mut rem = remaining.borrow_mut();
                                    *rem -= 1;
                                    if *rem == 0 {
                                        it.resolve_promise(p.clone(), Value::array(results.borrow().clone()))?;
                                    }
                                }
                            }
                        } else if is_all_settled {
                            let results = Rc::new(RefCell::new(vec![Value::Undefined; items.len()]));
                            let remaining = Rc::new(RefCell::new(items.len()));
                            if items.is_empty() {
                                it.resolve_promise(p.clone(), Value::array(Vec::new()))?;
                            }
                            for (i, v) in items.into_iter().enumerate() {
                                let idx = i;
                                if let Value::Promise(inner) = v {
                                    let p_ok = p.clone();
                                    let r_ok = results.clone();
                                    let rem_ok = remaining.clone();
                                    let on_ok = Value::Function(Rc::new(Function::Native(Box::new(
                                        move |it2, _t2, a2| {
                                            let val = a2.first().cloned().unwrap_or(Value::Undefined);
                                            let obj = Value::object();
                                            if let Value::Object(o) = &obj {
                                                o.borrow_mut().set("status", Value::string("fulfilled"));
                                                o.borrow_mut().set("value", val);
                                            }
                                            r_ok.borrow_mut()[idx] = obj;
                                            let mut rem = rem_ok.borrow_mut();
                                            *rem -= 1;
                                            if *rem == 0 {
                                                it2.resolve_promise(p_ok.clone(), Value::array(r_ok.borrow().clone()))?;
                                            }
                                            Ok(Value::Undefined)
                                        },
                                    ))));
                                    let p_err = p.clone();
                                    let r_ok_err = results.clone();
                                    let rem_ok_err = remaining.clone();
                                    let p_ok_err = p.clone();
                                    let on_err = Value::Function(Rc::new(Function::Native(Box::new(
                                        move |it2, _t2, a2| {
                                            let val = a2.first().cloned().unwrap_or(Value::Undefined);
                                            let obj = Value::object();
                                            if let Value::Object(o) = &obj {
                                                o.borrow_mut().set("status", Value::string("rejected"));
                                                o.borrow_mut().set("reason", val);
                                            }
                                            r_ok_err.borrow_mut()[idx] = obj;
                                            let mut rem = rem_ok_err.borrow_mut();
                                            *rem -= 1;
                                            if *rem == 0 {
                                                it2.resolve_promise(p_ok_err.clone(), Value::array(r_ok_err.borrow().clone()))?;
                                            }
                                            Ok(Value::Undefined)
                                        },
                                    ))));
                                    it.attach_reaction(inner, on_ok, on_err);
                                } else {
                                    let obj = Value::object();
                                    if let Value::Object(o) = &obj {
                                        o.borrow_mut().set("status", Value::string("fulfilled"));
                                        o.borrow_mut().set("value", v);
                                    }
                                    results.borrow_mut()[idx] = obj;
                                    let mut rem = remaining.borrow_mut();
                                    *rem -= 1;
                                    if *rem == 0 {
                                        it.resolve_promise(p.clone(), Value::array(results.borrow().clone()))?;
                                    }
                                }
                            }
                        } else if is_any {
                            let remaining = Rc::new(RefCell::new(items.len()));
                            let settled = Rc::new(RefCell::new(false));
                            let first_rejection = Rc::new(RefCell::new(Value::Undefined));
                            if items.is_empty() {
                                it.reject_promise(p.clone(), Value::string("All promises were rejected")).map(|_| ());
                            }
                            for v in items {
                                if let Value::Promise(inner) = v {
                                    let p_ok = p.clone();
                                    let rem_ok = remaining.clone();
                                    let set_ok = settled.clone();
                                    let first_rej = first_rejection.clone();
                                    let on_ok = Value::Function(Rc::new(Function::Native(Box::new(
                                        move |it2, _t2, a2| {
                                            let mut s = set_ok.borrow_mut();
                                if !*s {
                                                *s = true;
                                                let val = a2.first().cloned().unwrap_or(Value::Undefined);
                                            let _ = it2.resolve_promise(p_ok.clone(), val);
                                            }
                                            Ok(Value::Undefined)
                                        },
                                    ))));
                                    let p_err = p.clone();
                                    let rem_err = remaining.clone();
                                    let set_err = settled.clone();
                                    let first_rej2 = first_rejection.clone();
                                    let on_err = Value::Function(Rc::new(Function::Native(Box::new(
                                        move |it2, _t2, a2| {
                                            let val = a2.first().cloned().unwrap_or(Value::Undefined);
                                            let mut s = set_err.borrow_mut();
                                            if !*s {
                                                *first_rej2.borrow_mut() = val;
                                            }
                                            let mut rem = rem_err.borrow_mut();
                                            *rem -= 1;
                                            if *rem == 0 {
                                                let mut s2 = set_err.borrow_mut();
                                                if !*s2 {
                                                    let _ = it2.reject_promise(p_err.clone(), first_rej2.borrow().clone());
                                                }
                                            }
                                            Ok(Value::Undefined)
                                        },
                                    ))));
                                    it.attach_reaction(inner, on_ok, on_err);
                                } else {
                                    let mut s = settled.borrow_mut();
                                    if !*s {
                                        *s = true;
                                        let _ = it.resolve_promise(p.clone(), v);
                                    }
                                }
                            }
                        } else {
                            for v in items {
                                if let Value::Promise(inner) = v {
                                    let p_ok = p.clone();
                                    let on_ok = Value::Function(Rc::new(Function::Native(Box::new(
                                        move |it2, _t2, a2| {
                                            let v = a2.first().cloned().unwrap_or(Value::Undefined);
                                            it2.resolve_promise(p_ok.clone(), v).map(|_| Value::Undefined)
                                        },
                                    ))));
                                    let p_err = p.clone();
                                    let on_err = Value::Function(Rc::new(Function::Native(Box::new(
                                        move |it2, _t2, a2| {
                                            let v = a2.first().cloned().unwrap_or(Value::Undefined);
                                            it2.reject_promise(p_err.clone(), v).map(|_| Value::Undefined)
                                        },
                                    ))));
                                    it.attach_reaction(inner, on_ok, on_err);
                                } else {
                                    it.resolve_promise(p.clone(), v)?;
                                    break;
                                }
                            }
                        }
                        Ok(Value::Promise(p))
                    },
                )))))
            }
            Value::Object(obj) => {
                let obj_ref = obj.borrow();
                if key == "forEach" && obj_ref.get(key).is_none() && obj_ref.get("__nodeId").is_none() {
                    let len = obj_ref.get("length").map(|v| v.to_number() as usize).unwrap_or(0);
                    let src = obj.clone();
                    drop(obj_ref);
                    return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                        move |it, _t, a| {
                            let cb = a.first().cloned().unwrap_or(Value::Undefined);
                            let n = src.borrow().get("length").map(|v| v.to_number() as usize).unwrap_or(len);
                            for i in 0..n {
                                let v = src.borrow().get(&i.to_string()).cloned().unwrap_or(Value::Undefined);
                                let _ = it.invoke(Value::Undefined, cb.clone(), vec![v, Value::Number(i as f64), Value::Object(src.clone())]);
                            }
                            Ok(Value::Undefined)
                        },
                    )))));
                }
                if key == "toString" && obj_ref.get(key).is_none() {
                    let class = obj_ref.class.clone();
                    drop(obj_ref);
                    return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                        move |_i, _t, _a| Ok(Value::string(format!("[object {class}]"))),
                    )))));
                }
                if key == "hasOwnProperty" && obj_ref.get(key).is_none() && obj_ref.get_accessor(key).is_none() {
                    let src = obj.clone();
                    drop(obj_ref);
                    return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                        move |_i, this, a| {
                            let k = a.first().map(to_property_key).unwrap_or_default();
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
                    return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                        move |_i, this, a| {
                            let k = a.first().map(to_property_key).unwrap_or_default();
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
                    return Ok(Value::Function(Rc::new(Function::Native(Box::new(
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
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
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
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                                move |_it, _t, args| {
                                    let sep = args
                                        .first()
                                        .map(|v| v.to_string())
                                        .unwrap_or_else(|| ",".to_string());
                                    let a = arr.borrow();
                                    let parts: Vec<String> = a
                                        .elements
                                        .iter()
                                        .map(|v| match v {
                                            Value::Undefined | Value::Null => String::new(),
                                            other => other.to_string(),
                                        })
                                        .collect();
                                    Ok(Value::string(parts.join(&sep)))
                                },
                            )))));
                        }
                        "pop" => {
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                                move |_it, _t, _args| {
                                    let mut a = arr.borrow_mut();
                                    Ok(a.elements.pop().unwrap_or(Value::Undefined))
                                },
                            )))));
                        }
                        "shift" => {
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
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
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                                move |_it, _t, args| {
                                    let needle = args.first().cloned().unwrap_or(Value::Undefined);
                                    let a = arr.borrow();
                                    let idx = a.elements.iter().position(|v| v.strict_eq(&needle));
                                    Ok(Value::Number(idx.map(|i| i as f64).unwrap_or(-1.0)))
                                },
                            )))));
                        }
                        "forEach" => {
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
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
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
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
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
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
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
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
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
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
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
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
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                                move |_it, _t, _args| {
                                    let mut a = arr.borrow_mut();
                                    a.elements.reverse();
                                    Ok(Value::Object(arr.clone()))
                                },
                            )))));
                        }
                        "sort" => {
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                                move |it, _t, args| {
                                    let cmp = args.first().cloned().unwrap_or(Value::Undefined);
                                    let mut items = { arr.borrow().elements.clone() };
                                    for i in 0..items.len() {
                                        for j in (i + 1)..items.len() {
                                            let ord = if matches!(cmp, Value::Undefined) {
                                                items[i].to_string().cmp(&items[j].to_string()) as i8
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
                        "join" => {
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                                move |_it, _t, args| {
                                    let sep = args.first().map(|v| v.to_string()).unwrap_or(",".to_string());
                                    let parts: Vec<String> = arr.borrow().elements.iter().map(|v| match v {
                                        Value::Undefined | Value::Null => String::new(),
                                        other => other.to_string(),
                                    }).collect();
                                    Ok(Value::string(parts.join(&sep)))
                                },
                            )))));
                        }
                        "splice" => {
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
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
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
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
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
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
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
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
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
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
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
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
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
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
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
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
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                                move |_it, _t, _args| {
                                    let mut out = arr.borrow().elements.clone();
                                    out.reverse();
                                    Ok(Value::array(out))
                                },
                            )))));
                        }
                        "with" => {
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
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
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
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
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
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
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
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
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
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
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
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
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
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
                            return Ok(Value::Function(Rc::new(Function::Native(Box::new(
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
                let ptr = Rc::as_ptr(obj) as usize;
                // Fast path: monomorphic inline cache hit.
                if let Some((p, k, v)) = &self.ic {
                    if *p == ptr && k == key {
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
                    let mut cur = obj_ref.proto.clone();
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
                self.ic = Some((ptr, key.to_string(), val.clone()));
                Ok(val)
            }
            _ => Ok(Value::Undefined),
        }
    }

    /// Invoke a getter with a recursion guard. A getter that (directly or via a
    /// chain) re-enters itself would otherwise exhaust the native stack; bail
    /// with a catchable RangeError instead, naming the offending key.
    pub(crate)     fn invoke_getter(&mut self, this: Value, g: Value, key: &str) -> Result<Value> {
        let depth = GETTER_DEPTH.with(|c| {
            let d = c.get() + 1;
            c.set(d);
            d
        });
        if depth > 64 {
            GETTER_DEPTH.with(|c| c.set(c.get() - 1));
            if std::env::var("SF_DEBUG_GETTER").is_ok() {
                eprintln!("GETTER-RECURSION key={key} depth={depth}");
            }
            return Err(Error::new(format!("RangeError: getter '{key}' recursion")));
        }
        let r = self.invoke(this, g, Vec::new());
        GETTER_DEPTH.with(|c| c.set(c.get() - 1));
        r
    }

    pub(crate)     fn drain_mutation_callbacks(&mut self) {
        for obs in take_pending_mutation_callbacks() {
            let Value::Object(obj) = &obs else { continue };
            let cb = obj.borrow().get("_cb").cloned().unwrap_or(Value::Undefined);
            if matches!(cb, Value::Undefined) {
                continue;
            }
            self.enqueue(Box::new(move |it| {
                let records = take_observer_records(&obs);
                if records.is_empty() {
                    // `takeRecords()` or `disconnect()` emptied the queue.
                    return Ok(());
                }
                let recs = Value::array(records);
                it.invoke(Value::Undefined, cb, vec![recs, obs])?;
                Ok(())
            }));
        }
    }

    pub(crate)     fn set_member(&mut self, o: &Value, key: &str, v: Value) -> Result<()> {
        self.profile.member_sets += 1;
        if self.ctx.set_prop(o, key, v.clone()) {
            // Passe 2: property writes can emit mutation records.
            self.drain_mutation_callbacks();
            return Ok(());
        }
        if let Value::Promise(p) = o {
            p.borrow_mut().props.insert(key.to_string(), v);
            return Ok(());
        }
        if let Value::Function(f) = o {
            let ptr = Rc::as_ptr(f) as usize;
            FN_PROPS.with(|m| {
                let mut m = m.borrow_mut();
                let entry = m.entry(ptr).or_insert_with(|| Rc::new(std::cell::RefCell::new(std::collections::HashMap::new())));
                entry.borrow_mut().insert(key.to_string(), v);
            });
            return Ok(());
        }
        if let Value::Object(obj) = o {
            // Invalidate the inline cache for this object (write barrier).
            if let Some((p, _, _)) = &self.ic {
                if *p == Rc::as_ptr(obj) as usize {
                    self.ic = None;
                }
            }
            let mut obj_ref = obj.borrow_mut();
            if obj_ref.is_array {
                if key == "length" {
                    let n = v.to_number().max(0.0) as usize;
                    obj_ref.elements.resize(n, Value::Undefined);
                    return Ok(());
                }
                if let Ok(idx) = key.parse::<usize>() {
                    if idx >= obj_ref.elements.len() {
                        obj_ref.elements.resize(idx + 1, Value::Undefined);
                    }
                    obj_ref.elements[idx] = v;
                    return Ok(());
                }
            }
            if key == "__proto__" {
                obj_ref.proto = if matches!(v, Value::Null | Value::Undefined) { None } else { Some(v.clone()) };
                return Ok(());
            }
            let is_window = obj_ref.get("__isWindow").map(|w| matches!(w, Value::Bool(true))).unwrap_or(false);
            obj_ref.set(key, v.clone());
            drop(obj_ref);
            if is_window {
                self.global.borrow_mut().define(key.to_string(), v);
            }
            return Ok(());
        }
        Ok(())
    }
}
