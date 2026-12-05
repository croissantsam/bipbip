//! Property get/set (member access).
//!
//! Split out of runtime.rs. `Interpreter` methods; `pub(crate)` so sibling
//! submodules and the parent can call them. Access the parent's private free
//! helpers, thread_locals, and `Interpreter` fields via `use crate::runtime::*`.

use std::cell::RefCell;
use std::rc::Rc;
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
        // Host objects first: `None` means "not found, keep looking" (e.g. on
        // the prototype chain), and an explicit null is a value — a cross-origin
        // frame's `contentDocument` is null, so `x === null` must hold.
        if let Some(v) = self.ctx.get_prop(o, key) {
            return Ok(v);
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
                            let ms = crate::regex::find(&src, &flags, &s, false);
                            if is_test {
                                return Ok(Value::Bool(!ms.is_empty()));
                            }
                            match ms.into_iter().next() {
                                Some(m) => {
                                    let chars: Vec<char> = s.chars().collect();
                                    let slice = |a: usize, b: usize| {
                                        chars[a.min(chars.len())..b.min(chars.len())].iter().collect::<String>()
                                    };
                                    let mut items = vec![Value::string(slice(m.start, m.end))];
                                    for g in &m.groups {
                                        items.push(match g {
                                            Some((a, b)) => Value::string(slice(*a, *b)),
                                            None => Value::Undefined,
                                        });
                                    }
                                    let arr = Value::array(items);
                                    if let Value::Object(a) = &arr {
                                        let mut a = a.borrow_mut();
                                        a.set("index", Value::Number(m.start as f64));
                                        a.set("input", Value::string(s.clone()));
                                        if m.names.iter().any(|n| n.is_some()) {
                                            let groups = Value::object();
                                            if let Value::Object(g) = &groups {
                                                let mut g = g.borrow_mut();
                                                for (i, name) in m.names.iter().enumerate() {
                                                    let Some(name) = name else { continue };
                                                    let v = match m.groups.get(i).copied().flatten() {
                                                        Some((a, b)) => Value::string(slice(a, b)),
                                                        None => Value::Undefined,
                                                    };
                                                    g.set(name, v);
                                                }
                                            }
                                            a.set("groups", groups);
                                        }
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
            // An accessor installed on the function itself (`static get x(){}`
            // on a class is `Object.defineProperty(Class, 'x', {get})`) wins
            // over a data property of the same name.
            if let Some(g) = fn_getter(f, key) {
                return self.invoke_getter(o.clone(), g, key);
            }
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
            Value::String(_) => self.member_string(o, key),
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
            Value::Function(_) => self.member_function(o, key),
            Value::Object(_) => self.member_object(o, key),
            _ => Ok(Value::Undefined),
        }
    }
}

mod string;
mod function;
mod object;
mod set;

