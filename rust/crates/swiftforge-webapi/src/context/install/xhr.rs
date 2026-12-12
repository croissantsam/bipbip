//! A group of page globals, installed by `WebContext::install_globals`.
//!
//! Split out of `context/install.rs` to keep every file under the size
//! limit (`AGENTS.md` rule 6). The code is the same; only where it lives
//! changed.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_js::{Function, Interpreter, Object, Value};

use crate::context::WebContext;

impl WebContext {
    /// Installed by `install_globals`.
    pub(crate) fn install_xhr(&self, interp: &mut dyn swiftforge_js::NativeHost, global: &swiftforge_js::runtime::Env) {
        // XMLHttpRequest (minimal, synchronous stub: completes with status 200
        // and an empty body; enough for feature detection and app init).
        global.borrow_mut().define(
            "XMLHttpRequest".to_string(),
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                let xhr = Value::object();
                {
                    let o = xhr.as_object();
                    let mut o = o.borrow_mut();
                    o.set("readyState", Value::Number(0.0));
                    o.set("status", Value::Number(0.0));
                    o.set("statusText", Value::string(""));
                    o.set("responseText", Value::string(""));
                    o.set("response", Value::string(""));
                    o.set("responseType", Value::string(""));
                    o.set("responseURL", Value::string(""));
                    o.set("timeout", Value::Number(0.0));
                    o.set("withCredentials", Value::Bool(false));
                    o.set("onreadystatechange", Value::Null);
                    o.set("onload", Value::Null);
                    o.set("onerror", Value::Null);
                    o.set("onloadend", Value::Null);
                    o.set("__h", Value::array(Vec::new()));
                }
                let set_state = |xhr: &Value, st: f64| {
                    if let Value::Object(o) = xhr {
                        o.borrow_mut().set("readyState", Value::Number(st));
                    }
                };
                xhr.as_object().borrow_mut().set(
                    "open",
                    Value::Function(Rc::new(Function::Native(Box::new(
                        move |_i, this, args| {
                            if let Value::Object(o) = &this {
                                let mut o = o.borrow_mut();
                                o.set(
                                    "__method",
                                    args.first().cloned().unwrap_or(Value::string("GET")),
                                );
                                o.set("__url", args.get(1).cloned().unwrap_or(Value::string("")));
                                o.set("readyState", Value::Number(1.0));
                            }
                            Ok(Value::Undefined)
                        },
                    )))),
                );
                xhr.as_object().borrow_mut().set(
                    "setRequestHeader",
                    Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                        Ok(Value::Undefined)
                    })))),
                );
                xhr.as_object().borrow_mut().set(
                    "overrideMimeType",
                    Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                        Ok(Value::Undefined)
                    })))),
                );
                xhr.as_object().borrow_mut().set(
                    "getResponseHeader",
                    Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                        Ok(Value::Null)
                    })))),
                );
                xhr.as_object().borrow_mut().set(
                    "getAllResponseHeaders",
                    Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                        Ok(Value::string(""))
                    })))),
                );
                xhr.as_object().borrow_mut().set(
                    "abort",
                    Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                        Ok(Value::Undefined)
                    })))),
                );
                xhr.as_object().borrow_mut().set(
                    "addEventListener",
                    Value::Function(Rc::new(Function::Native(Box::new(
                        move |_i, this, args| {
                            if let Value::Object(o) = &this {
                                let ty = args.first().map(|v| v.to_string()).unwrap_or_default();
                                let cb = args.get(1).cloned().unwrap_or(Value::Undefined);
                                let arr = o
                                    .borrow()
                                    .get("__h")
                                    .cloned()
                                    .unwrap_or_else(|| Value::array(Vec::new()));
                                if let Value::Object(a) = &arr {
                                    a.borrow_mut()
                                        .elements
                                        .push(Value::array(vec![Value::string(ty), cb]));
                                }
                                o.borrow_mut().set("__h", arr);
                            }
                            Ok(Value::Undefined)
                        },
                    )))),
                );
                xhr.as_object().borrow_mut().set(
                    "removeEventListener",
                    Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                        Ok(Value::Undefined)
                    })))),
                );
                xhr.as_object().borrow_mut().set(
                    "send",
                    Value::Function(Rc::new(Function::Native(Box::new(
                        move |it, this, _args| {
                            let fire = |it: &mut dyn swiftforge_js::NativeHost,
                                        ty: &str|
                             -> swiftforge_js::Result<()> {
                                let ev = Value::object();
                                if let Value::Object(o) = &ev {
                                    o.borrow_mut().set("type", Value::string(ty));
                                }
                                let handlers = if let Value::Object(o) = &this {
                                    o.borrow()
                                        .get("__h")
                                        .cloned()
                                        .unwrap_or_else(|| Value::array(Vec::new()))
                                } else {
                                    Value::array(Vec::new())
                                };
                                if let Value::Object(a) = &handlers {
                                    for h in a.borrow().elements.clone() {
                                        if let Value::Object(p) = &h {
                                            let (hty, cb) = {
                                                let b = p.borrow();
                                                (
                                                    b.elements
                                                        .first()
                                                        .map(|v| v.to_string())
                                                        .unwrap_or_default(),
                                                    b.elements
                                                        .get(1)
                                                        .cloned()
                                                        .unwrap_or(Value::Undefined),
                                                )
                                            };
                                            if hty == ty {
                                                let _ =
                                                    it.invoke(this.clone(), cb, vec![ev.clone()]);
                                            }
                                        }
                                    }
                                }
                                let onprop = format!("on{ty}");
                                if let Value::Object(o) = &this {
                                    if let Some(cb) = o.borrow().get(&onprop).cloned() {
                                        if !matches!(cb, Value::Null | Value::Undefined) {
                                            let _ = it.invoke(this.clone(), cb, vec![ev.clone()]);
                                        }
                                    }
                                }
                                Ok(())
                            };
                            set_state(&this, 2.0);
                            fire(it, "readystatechange")?;
                            set_state(&this, 3.0);
                            fire(it, "readystatechange")?;
                            set_state(&this, 4.0);
                            if let Value::Object(o) = &this {
                                let mut ob = o.borrow_mut();
                                ob.set("status", Value::Number(200.0));
                                ob.set("statusText", Value::string("OK"));
                                ob.set("responseText", Value::string(""));
                                ob.set("response", Value::string(""));
                            }
                            fire(it, "readystatechange")?;
                            fire(it, "load")?;
                            fire(it, "loadend")?;
                            Ok(Value::Undefined)
                        },
                    )))),
                );
                Ok(xhr)
            })))),
        );

    }
}
