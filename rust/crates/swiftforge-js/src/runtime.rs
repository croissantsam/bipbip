//! Tree-walking interpreter: environments, evaluation, function calls, and a
//! host context for DOM bindings.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::ast::*;
use crate::error::{Error, Result};
use crate::value::{
    apply_binary, apply_unary, to_property_key, Function, Object, Promise, PromiseState, Value,
};

/// A lexical environment: a scope with a parent.
pub type Env = Rc<RefCell<Scope>>;

/// A single scope.
pub struct Scope {
    vars: HashMap<String, Value>,
    parent: Option<Env>,
}

impl Scope {
    pub fn new(parent: Option<Env>) -> Env {
        Rc::new(RefCell::new(Scope { vars: HashMap::new(), parent }))
    }

    pub fn define(&mut self, name: String, v: Value) {
        self.vars.insert(name, v);
    }

    pub fn get(&self, name: &str) -> Option<Value> {
        if let Some(v) = self.vars.get(name) {
            return Some(v.clone());
        }
        match &self.parent {
            Some(p) => p.borrow().get(name),
            None => None,
        }
    }

    pub fn assign(&mut self, name: &str, v: Value) -> bool {
        if self.vars.contains_key(name) {
            self.vars.insert(name.to_string(), v);
            return true;
        }
        match &self.parent {
            Some(p) => p.borrow_mut().assign(name, v),
            None => false,
        }
    }
}

/// A host context: callbacks the embedder (DOM layer) provides.
pub trait Context {
    /// Get a global by name (e.g. "document", "window", "console").
    fn get_global(&self, name: &str) -> Option<Value>;
    /// Get a property on a host object (DOM nodes, etc.).
    fn get_prop(&self, object: &Value, key: &str) -> Option<Value>;
    /// Set a property on a host object.
    fn set_prop(&self, object: &Value, key: &str, value: Value) -> bool;
    /// Call a method on a host object.
    fn call_method(&self, this: &Value, method: &str, args: Vec<Value>) -> Option<Result<Value>>;
    /// Resolve a module specifier to its source text (ES modules).
    fn get_module_source(&self, spec: &str) -> Option<String> {
        let _ = spec;
        None
    }
    /// Pump the host event loop one step, returning a callback for the
    /// interpreter to invoke (timer/rAF), or None if nothing is pending.
    fn pump_event_loop(&self) -> Option<Value> {
        None
    }
    /// Return the handlers registered for (node, event_type) for dispatchEvent.
    /// Host factory used by `new` on a registered custom element class.
    fn create_element(&self, _tag: &str) -> Option<Value> { None }
    fn node_event_handlers(&self, node: &Value, event_type: &str) -> Vec<Value> {
        let _ = (node, event_type);
        Vec::new()
    }
}

/// A completion signal from executing a statement.
enum Completion {
    Normal,
    Return(Value),
    Throw(Value),
    Break,
    Continue,
}

/// A microtask: a thunk to run after the current script, before rendering.
pub type Microtask = Box<dyn FnOnce(&mut Interpreter) -> Result<()>>;

/// The interpreter.
pub struct Interpreter<'a> {
    pub ctx: &'a dyn Context,
    global: Env,
    /// Current `this` binding.
    this: Option<Value>,
    /// Call depth guard against unbounded recursion.
    depth: usize,
    /// Microtask queue (promises). Drained between tasks.
    microtasks: Vec<Microtask>,
    /// Current module's export object, when evaluating a module.
    module_exports: Option<Value>,
    /// M9 profiling counters.
    profile: Profile,
    /// M9 monomorphic inline cache: last (object, key) -> value.
    ic: Option<(usize, String, Value)>,
    /// Current module URL for relative import resolution.
    current_module: Option<String>,
    /// Line of the most recent call expression (for error reporting).
    last_call_line: u32,
    /// Simple JS call stack for error reporting.
    call_stack: Vec<String>,
    /// Remaining interpreter steps (synchronous-loop watchdog).
    step_budget: u64,
    /// A rejected promise awaiting resurfaces here so `try/catch` can see it.
    pending_throw: Option<Value>,
}

/// Lightweight interpreter telemetry (M9). Cheap counters, no allocation.
#[derive(Default, Clone)]
pub struct Profile {
    pub evals: u64,
    pub calls: u64,
    pub member_gets: u64,
    pub member_sets: u64,
    /// Property-access inline-cache hits (monomorphic fast path).
    pub ic_hits: u64,
    /// Property-access inline-cache misses.
    pub ic_misses: u64,
}

impl Profile {
    pub fn report(&self) -> String {
        format!(
            "evals={} calls={} gets={} sets={} ic_hits={} ic_misses={}",
            self.evals, self.calls, self.member_gets, self.member_sets, self.ic_hits, self.ic_misses
        )
    }
}

thread_local! {
    static FN_PROPS: std::cell::RefCell<std::collections::HashMap<usize, Rc<std::cell::RefCell<std::collections::HashMap<String, Value>>>>> = std::cell::RefCell::new(std::collections::HashMap::new());
    static MUTATION_OBSERVERS: std::cell::RefCell<Vec<Value>> = std::cell::RefCell::new(Vec::new());
    static PENDING_MUTATION_OBSERVERS: std::cell::RefCell<Vec<Value>> = std::cell::RefCell::new(Vec::new());
    static SYMBOL_COUNTER: std::cell::Cell<u64> = std::cell::Cell::new(0);
    static SYMBOL_CTOR: std::cell::Cell<usize> = std::cell::Cell::new(0);
}

const MAX_DEPTH: usize = 32;

impl<'a> Interpreter<'a> {
    pub fn new(ctx: &'a dyn Context) -> Self {
        let mut interp = Interpreter {
            ctx,
            global: Scope::new(None),
            this: None,
            depth: 0,
            microtasks: Vec::new(),
            module_exports: None,
            profile: Profile::default(),
            ic: None,
            current_module: None,
            last_call_line: 0,
            call_stack: Vec::new(),
            step_budget: u64::MAX,
            pending_throw: None,
        };
        interp.install_builtins();
        interp
    }

    /// Install core language built-ins (Promise, etc.) into the global env.
    fn install_builtins(&mut self) {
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
                let _ = it.invoke(Value::Undefined, executor, vec![resolve, reject]);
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
        // Error constructors: used by real suite code for validation errors.
        let error_ctor = Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
            let message = a.first().map(|v| v.to_string()).unwrap_or_default();
            let obj = Value::object();
            if let Value::Object(o) = &obj {
                o.borrow_mut().set("name", Value::string("Error"));
                o.borrow_mut().set("message", Value::string(message));
            }
            Ok(obj)
        }))));
        for name in ["Error", "TypeError", "ReferenceError", "RangeError", "SyntaxError"] {
            self.global.borrow_mut().define(name.to_string(), error_ctor.clone());
        }
        // Symbol: modern bundles use Symbol.iterator / toStringTag / species.
        // A unique string value is sufficient for this engine's purposes.
        let symbol_ctor = Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
            let desc = a.first().map(|v| v.to_string()).unwrap_or_default();
            Ok(SYMBOL_COUNTER.with(|c| {
                let n = c.get() + 1;
                c.set(n);
                Value::string(format!("Symbol({desc})#{n}"))
            }))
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
        // Error.captureStackTrace: no-op stub.
        if let Value::Object(eo) = &error_ctor {
            eo.borrow_mut().set("captureStackTrace", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined))))));
        }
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

    fn install_set_map(&mut self) {
        // Minimal Set
        let set_ctor = Value::Function(Rc::new(Function::Native(Box::new(|_it, _t, args| {
            let obj = Value::object();
            let store = Value::array(Vec::new());
            obj.as_object().borrow_mut().set("__store", store.clone());
            // seed from iterable array
            if let Some(Value::Object(o)) = args.first() {
                let items = o.borrow().elements.clone();
                for v in items { store_set_add(&store, v); }
            }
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
            let s = store.clone();
            obj.as_object().borrow_mut().set("size", Value::Number(store_set_size(&s) as f64));
            Ok(obj)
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

    fn install_url_search_params(&mut self) {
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
    }

    fn install_math(&mut self) {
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
        self.global.borrow_mut().define("Math".to_string(), math);
    }

    fn install_json(&mut self) {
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

    fn install_date(&mut self) {
        // Date constructor: new Date() | new Date(value) | new Date(year, month, day, hours, minutes, seconds, ms)
        // Date() as function returns string representation of current time
        let date_ctor = Value::Function(Rc::new(Function::Native(Box::new(|_it, _this, args| {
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

    fn install_object(&mut self) {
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
                if let Value::Object(dst) = &target {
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
                Ok(target)
            })))),
        );
        object.as_object().borrow_mut().set(
            "hasOwn",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
                let target = a.first().cloned().unwrap_or(Value::Undefined);
                let key = a.get(1).map(|v| v.to_string()).unwrap_or_default();
                if let Value::Object(o) = &target {
                    Ok(Value::Bool(o.borrow().get(&key).is_some()))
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
                let key = a.get(1).map(|v| v.to_string()).unwrap_or_default();
                let desc = a.get(2).cloned().unwrap_or(Value::Undefined);
                if let Value::Object(o) = &obj {
                    let mut o = o.borrow_mut();
                    if let Value::Object(d) = &desc {
                        let d = d.borrow();
                        if let Some(v) = d.get("value") { o.set(&key, v.clone()); }
                        else if d.get("get").is_some() || d.get("set").is_some() { /* accessor not modeled; ignore */ }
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
                let key = a.get(1).map(|v| v.to_string()).unwrap_or_default();
                if let Value::Object(o) = &obj { if let Some(v) = o.borrow().get(&key).cloned() { let d=Value::object(); d.as_object().borrow_mut().set("value",v); d.as_object().borrow_mut().set("writable",Value::Bool(true)); d.as_object().borrow_mut().set("enumerable",Value::Bool(true)); d.as_object().borrow_mut().set("configurable",Value::Bool(true)); return Ok(d); } }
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

    /// Drain the microtask queue (run all queued promise reactions).
    pub fn drain_microtasks(&mut self) -> Result<()> {
        // Bounded to avoid infinite microtask loops.
        let mut guard = 0;
        while !self.microtasks.is_empty() {
            guard += 1;
            if guard > 1_000_000 {
                return Err(Error::new("microtask limit exceeded"));
            }
            let task = self.microtasks.remove(0);
            task(self)?;
        }
        Ok(())
    }

    fn enqueue(&mut self, task: Microtask) {
        self.microtasks.push(task);
    }

    /// Create a new pending promise.
    pub fn new_promise(&self) -> Rc<RefCell<Promise>> {
        Rc::new(RefCell::new(Promise::pending()))
    }

    /// Resolve a promise with a value, fulfilling or adopting thenables.
    pub fn resolve_promise(&mut self, promise: Rc<RefCell<Promise>>, value: Value) -> Result<()> {
        // Already settled?
        if promise.borrow().state != PromiseState::Pending {
            return Ok(());
        }
        // Adopt a thenable. Register a reaction on the inner promise so the
        // adoption resumes when it settles — checking once in a microtask left
        // async functions that `return anotherPromise` pending forever.
        if let Value::Promise(inner) = &value {
            let inner = inner.clone();
            if Rc::ptr_eq(&promise, &inner) {
                // Self-resolution; reject with a TypeError-like error.
                promise.borrow_mut().state = PromiseState::Rejected;
                promise.borrow_mut().value = Value::string("TypeError: chained cycle");
                return self.notify(promise);
            }
            let (state, val) = {
                let p = inner.borrow();
                (p.state, p.value.clone())
            };
            match state {
                PromiseState::Fulfilled => return self.resolve_promise(promise, val),
                PromiseState::Rejected => {
                    promise.borrow_mut().state = PromiseState::Rejected;
                    promise.borrow_mut().value = val;
                    return self.notify(promise);
                }
                PromiseState::Pending => {
                    let p_ok = promise.clone();
                    let on_fulfilled = Value::Function(Rc::new(Function::Native(Box::new(
                        move |it, _t, a| {
                            let v = a.first().cloned().unwrap_or(Value::Undefined);
                            it.resolve_promise(p_ok.clone(), v).map(|_| Value::Undefined)
                        },
                    ))));
                    let p_err = promise.clone();
                    let on_rejected = Value::Function(Rc::new(Function::Native(Box::new(
                        move |it, _t, a| {
                            let v = a.first().cloned().unwrap_or(Value::Undefined);
                            it.reject_promise(p_err.clone(), v).map(|_| Value::Undefined)
                        },
                    ))));
                    inner
                        .borrow_mut()
                        .reactions
                        .push((on_fulfilled, on_rejected, None));
                }
            }
            return Ok(());
        }
        promise.borrow_mut().state = PromiseState::Fulfilled;
        promise.borrow_mut().value = value;
        self.notify(promise)
    }

    /// Reject a promise.
    pub fn reject_promise(&mut self, promise: Rc<RefCell<Promise>>, value: Value) -> Result<()> {
        if promise.borrow().state != PromiseState::Pending {
            return Ok(());
        }
        promise.borrow_mut().state = PromiseState::Rejected;
        promise.borrow_mut().value = value;
        self.notify(promise)
    }

    /// Attach handlers to a promise, handling the already-settled case.
    fn attach_reaction(
        &mut self,
        promise: Rc<RefCell<Promise>>,
        on_fulfilled: Value,
        on_rejected: Value,
    ) {
        let (state, value) = {
            let p = promise.borrow();
            (p.state, p.value.clone())
        };
        match state {
            PromiseState::Pending => promise
                .borrow_mut()
                .reactions
                .push((on_fulfilled, on_rejected, None)),
            PromiseState::Fulfilled | PromiseState::Rejected => {
                let handler = if state == PromiseState::Fulfilled {
                    on_fulfilled
                } else {
                    on_rejected
                };
                self.enqueue(Box::new(move |it| {
                    it.invoke(Value::Undefined, handler, vec![value])?;
                    Ok(())
                }));
            }
        }
    }

    /// Enqueue reactions for a now-settled promise.
    fn notify(&mut self, promise: Rc<RefCell<Promise>>) -> Result<()> {
        let (state, value, reactions) = {
            let mut p = promise.borrow_mut();
            (
                p.state,
                p.value.clone(),
                std::mem::take(&mut p.reactions),
            )
        };
        for (on_fulfilled, on_rejected, chained) in reactions {
            let handler = match state {
                PromiseState::Fulfilled => on_fulfilled,
                PromiseState::Rejected => on_rejected,
                PromiseState::Pending => continue,
            };
            let value = value.clone();
            self.enqueue(Box::new(move |it| {
                // Settle the chained promise (if any) based on the handler.
                let chained = chained.clone().filter(|c| matches!(c, Value::Promise(_)));
                if matches!(handler, Value::Undefined) {
                    // Pass-through: propagate settlement to chained.
                    if let Some(Value::Promise(ch)) = chained {
                        return match state {
                            PromiseState::Fulfilled => it.resolve_promise(ch, value),
                            PromiseState::Rejected => it.reject_promise(ch, value),
                            PromiseState::Pending => Ok(()),
                        };
                    }
                    return Ok(());
                }
                let target = chained.and_then(|c| match c {
                    Value::Promise(p) => Some(p),
                    _ => None,
                });
                match it.invoke(value.clone(), handler, vec![value]) {
                    Ok(result) => match target {
                        Some(ch) => it.resolve_promise(ch, result),
                        None => Ok(()),
                    },
                    Err(e) => match target {
                        Some(ch) => it.reject_promise(ch, Value::string(e.to_string())),
                        None => Ok(()),
                    },
                }
            }));
        }
        Ok(())
    }

    /// The global environment (for defining globals from the host).
    pub fn global(&self) -> Env {
        self.global.clone()
    }

    /// Immutable access to profiling counters.
    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    /// Invoke a callable value with an explicit `this` and arguments. Used by
    /// the host (event dispatch, timers) to call JS callbacks.
    pub fn invoke(&mut self, this: Value, f: Value, args: Vec<Value>) -> Result<Value> {
        self.call_with_this(this, f, args)
    }

    /// Run a program in the global scope, returning the last expression value.
    /// Microtasks (promise reactions) are drained before returning, and a
    /// trailing expression statement is re-read afterward so `run` observes
    /// post-microtask state (a REPL convenience, not core JS semantics).
    pub fn run(&mut self, program: &Program) -> Result<Value> {
        let env = self.global.clone();
        let mut last: Option<&Expr> = None;
        let mut last_val = Value::Undefined;
        for stmt in &program.body {
            match self.exec_stmt(stmt, &env)? {
                Completion::Normal => {}
                Completion::Return(v) => return Ok(v),
                Completion::Throw(v) => return Err(self.throw_to_error(v)),
                Completion::Break | Completion::Continue => {}
            }
            if let Some(v) = Self::LAST.with(|l| l.borrow().clone()) {
                last_val = v;
            }
            last = match stmt {
                Stmt::Expr(e) => Some(e),
                _ => None,
            };
        }
        self.drain_microtasks()?;
        // Re-read a trailing *pure* expression (identifier/member) so `run`
        // observes post-microtask state without re-running side effects.
        if let Some(e @ (Expr::Ident(_) | Expr::IdentAt(_, _) | Expr::Member { .. })) = last {
            return self.eval(e, &env);
        }
        Ok(last_val)
    }

    thread_local! {
        static LAST: RefCell<Option<Value>> = const { RefCell::new(None) };
    }

    fn throw_to_error(&self, v: Value) -> Error {
        if let Value::Object(o) = &v {
            if let Some(Value::String(m)) = o.borrow().get("message") {
                return Error::new(m.to_string());
            }
        }
        Error::new(v.to_string())
    }

    fn exec_stmt(&mut self, stmt: &Stmt, env: &Env) -> Result<Completion> {
        self.tick()?;
        if let Some(v) = self.pending_throw.take() {
            return Ok(Completion::Throw(v));
        }
        match stmt {
            Stmt::Empty => Ok(Completion::Normal),
            Stmt::Expr(e) => {
                let v = self.eval(e, env)?;
                if let Some(v) = self.pending_throw.take() {
                    return Ok(Completion::Throw(v));
                }
                self.set_last(v);
                Ok(Completion::Normal)
            }
            Stmt::VarDecl { name, init } => {
                let v = match init {
                    Some(e) => self.eval(e, env)?,
                    None => Value::Undefined,
                };
                if let Some(v) = self.pending_throw.take() {
                    return Ok(Completion::Throw(v));
                }
                env.borrow_mut().define(name.clone(), v);
                Ok(Completion::Normal)
            }
            Stmt::Block(body) => {
                let scope = Scope::new(Some(env.clone()));
                for s in body {
                    match self.exec_stmt(s, &scope)? {
                        Completion::Normal => {}
                        other => return Ok(other),
                    }
                }
                Ok(Completion::Normal)
            }
            Stmt::NoScopeBlock(body) => {
                // Desugared for-loop update lives after the body here; a
                // `continue` in the body must still run the update, so keep
                // executing the remaining statements and propagate it up.
                let mut pending_continue = false;
                for s in body {
                    match self.exec_stmt(s, env)? {
                        Completion::Normal => {}
                        Completion::Continue => pending_continue = true,
                        other => return Ok(other),
                    }
                }
                if pending_continue { Ok(Completion::Continue) } else { Ok(Completion::Normal) }
            }
            Stmt::Return(e) => {
                let v = match e {
                    Some(e) => self.eval(e, env)?,
                    None => Value::Undefined,
                };
                if let Some(v) = self.pending_throw.take() {
                    return Ok(Completion::Throw(v));
                }
                Ok(Completion::Return(v))
            }
            Stmt::Throw(e) => {
                let v = self.eval(e, env)?;
                Ok(Completion::Throw(v))
            }
            Stmt::Break => Ok(Completion::Break),
            Stmt::Continue => Ok(Completion::Continue),
            Stmt::Try {
                try_block,
                catch_param,
                catch_block,
                finally_block,
            } => {
                // Execute try block. Native (Rust) errors surface as catchable
                // JS errors rather than aborting the whole script.
                let mut result: Completion = Completion::Normal;
                let mut thrown: Option<Value> = None;
                for s in try_block {
                    match self.exec_stmt(s, env) {
                        Ok(Completion::Normal) => {}
                        Ok(Completion::Return(v)) => { result = Completion::Return(v); break; }
                        Ok(Completion::Throw(v)) => { thrown = Some(v); break; }
                        Ok(Completion::Break | Completion::Continue) => { result = Completion::Normal; break; }
                        Err(e) => { thrown = Some(error_as_value(&e)); break; }
                    }
                }
                // If thrown, run catch.
                if let Some(v) = thrown.take() {
                    if let Some(cb) = catch_block {
                        // Create scope with catch param bound.
                        let scope = Scope::new(Some(env.clone()));
                        if let Some(p) = catch_param {
                            scope.borrow_mut().define(p.clone(), v.clone());
                        }
                        let mut catch_result: Completion = Completion::Normal;
                        for s in cb {
                            match self.exec_stmt(s, &scope) {
                                Ok(Completion::Normal) => {}
                                Ok(Completion::Return(rv)) => { catch_result = Completion::Return(rv); break; }
                                Ok(Completion::Throw(rv)) => { catch_result = Completion::Throw(rv); break; }
                                Ok(Completion::Break | Completion::Continue) => { catch_result = Completion::Normal; break; }
                                Err(e) => { catch_result = Completion::Throw(error_as_value(&e)); break; }
                            }
                        }
                        result = catch_result;
                    } else {
                        // No catch: rethrow.
                        result = Completion::Throw(v);
                    }
                }
                // Finally.
                if let Some(fb) = finally_block {
                    for s in fb {
                        match self.exec_stmt(s, env).unwrap_or_else(|e| Completion::Throw(error_as_value(&e))) {
                            Completion::Normal => {}
                            Completion::Return(rv) => { result = Completion::Return(rv); break; }
                            Completion::Throw(rv) => { result = Completion::Throw(rv); break; }
                            Completion::Break | Completion::Continue => { result = Completion::Normal; break; }
                        }
                    }
                }
                Ok(result)
            }
            Stmt::If {
                test,
                consequent,
                alternate,
            } => {
                let t = self.eval(test, env)?;
                if t.is_truthy() {
                    self.exec_stmt(consequent, env)
                } else if let Some(alt) = alternate {
                    self.exec_stmt(alt, env)
                } else {
                    Ok(Completion::Normal)
                }
            }
            Stmt::While { test, body } => {
                let mut guard = 0;
                while self.eval(test, env)?.is_truthy() {
                    guard += 1;
                    if guard > 1_000_000 {
                        return Err(Error::new("loop limit exceeded"));
                    }
                    match self.exec_stmt(body, env)? {
                        Completion::Normal | Completion::Continue => {}
                        Completion::Break => break,
                        Completion::Return(v) => return Ok(Completion::Return(v)),
                        Completion::Throw(v) => return Ok(Completion::Throw(v)),
                    }
                }
                Ok(Completion::Normal)
            }
            Stmt::DoWhile { body, test } => {
                let mut guard = 0;
                loop {
                    guard += 1;
                    if guard > 1_000_000 { return Err(Error::new("loop limit exceeded")); }
                    match self.exec_stmt(body, env)? {
                        Completion::Normal | Completion::Continue => {}
                        Completion::Break => break,
                        other => return Ok(other),
                    }
                    if !self.eval(test, env)?.is_truthy() { break; }
                }
                Ok(Completion::Normal)
            }
            Stmt::Switch { discriminant, cases } => {
                let value = self.eval(discriminant, env)?;
                let mut start = None;
                for (i, (label, _)) in cases.iter().enumerate() {
                    if let Some(e) = label {
                        if self.eval(e, env)?.strict_eq(&value) {
                            start = Some(i);
                            break;
                        }
                    }
                }
                if start.is_none() {
                    start = cases.iter().position(|(label, _)| label.is_none());
                }
                if let Some(i) = start {
                    for (_, body) in cases.iter().skip(i) {
                        for s in body {
                            match self.exec_stmt(s, env)? {
                                Completion::Normal => {}
                                Completion::Break => return Ok(Completion::Normal),
                                other => return Ok(other),
                            }
                        }
                    }
                }
                Ok(Completion::Normal)
            }
            Stmt::FunctionDecl {
                name,
                params,
                body,
                async_,
            } => {
                let f = Value::Function(Rc::new(Function::User {
                    name: Some(name.clone()),
                    params: params.clone(),
                    body: Rc::new(body.clone()),
                    closure: env.clone(),
                    this: None,
                    async_: *async_,
                }));
                env.borrow_mut().define(name.clone(), f);
                Ok(Completion::Normal)
            }
            Stmt::ForOf { var, iterable, body } => {
                let it = self.eval(iterable, env)?;
                let items: Vec<Value> = match &it {
                    Value::Object(o) if o.borrow().is_array => o.borrow().elements.clone(),
                    Value::String(s) => s.chars().map(|c| Value::string(c.to_string())).collect(),
                    _ => Vec::new(),
                };
                for item in items {
                    let scope = Scope::new(Some(env.clone()));
                    scope.borrow_mut().define(var.clone(), item);
                    match self.exec_stmt(body, &scope)? {
                        Completion::Normal | Completion::Continue => {}
                        Completion::Break => break,
                        Completion::Return(v) => return Ok(Completion::Return(v)),
                        Completion::Throw(v) => return Ok(Completion::Throw(v)),
                    }
                }
                Ok(Completion::Normal)
            }
            Stmt::ForIn { var, object, body } => {
                let obj = self.eval(object, env)?;
                let keys: Vec<String> = match &obj {
                    Value::Object(o) => {
                        let o = o.borrow();
                        if o.is_array {
                            (0..o.elements.len()).map(|i| i.to_string()).collect()
                        } else {
                            o.keys()
                        }
                    }
                    _ => Vec::new(),
                };
                for k in keys {
                    let scope = Scope::new(Some(env.clone()));
                    scope.borrow_mut().define(var.clone(), Value::string(k));
                    match self.exec_stmt(body, &scope)? {
                        Completion::Normal | Completion::Continue => {}
                        Completion::Break => break,
                        Completion::Return(v) => return Ok(Completion::Return(v)),
                        Completion::Throw(v) => return Ok(Completion::Throw(v)),
                    }
                }
                Ok(Completion::Normal)
            }
            Stmt::Import { spec, bindings } => {
                self.exec_import(spec, bindings, env)?;
                Ok(Completion::Normal)
            }
            Stmt::Export(kind) => {
                self.exec_export(kind, env)?;
                Ok(Completion::Normal)
            }
        }
    }

    /// Set a watchdog budget for synchronous interpreter steps. Used by the
    /// embedding page to bound a misbehaving script instead of hanging.
    pub fn set_step_budget(&mut self, budget: u64) {
        self.step_budget = budget;
    }

    fn tick(&mut self) -> Result<()> {
        if self.step_budget == 0 {
            return Err(Error::new("StepLimit: script exceeded its execution budget"));
        }
        self.step_budget -= 1;
        Ok(())
    }

    fn eval(&mut self, expr: &Expr, env: &Env) -> Result<Value> {
        self.tick()?;
        self.profile.evals += 1;
        match expr {
            Expr::Number(n) => Ok(Value::Number(*n)),
            Expr::String(s) => Ok(Value::string(s.clone())),
            Expr::Bool(b) => Ok(Value::Bool(*b)),
            Expr::Null => Ok(Value::Null),
            Expr::Undefined => Ok(Value::Undefined),
            Expr::This => Ok(self.this.clone().unwrap_or(Value::Undefined)),
            Expr::Ident(name) => self.eval_ident(name, 0, env),
            Expr::IdentAt(name, off) => self.eval_ident(name, *off, env),
            Expr::Array(elems) => {
                let mut out = Vec::new();
                for e in elems {
                    match e {
                        Some(Expr::Spread(inner)) => {
                            let v = self.eval(inner, env)?;
                            if let Value::Object(o) = &v {
                                if o.borrow().is_array {
                                    out.extend(o.borrow().elements.clone());
                                    continue;
                                }
                            }
                            out.push(v);
                        }
                        Some(e) => out.push(self.eval(e, env)?),
                        None => out.push(Value::Undefined),
                    }
                }
                Ok(Value::array(out))
            }
            Expr::Object(props) => {
                let obj = Value::object();
                for (k, v) in props {
                    let val = self.eval(v, env)?;
                    if k == "\u{0}spread" {
                        // Object spread: merge source properties.
                        if let Value::Object(src) = &val {
                            let src = src.borrow();
                            let mut dst = obj.as_object().borrow_mut();
                            for (sk, sv) in src.ordered() {
                                dst.set(&sk, sv);
                            }
                            if src.is_array {
                                for (i, el) in src.elements.iter().enumerate() {
                                    dst.set(&i.to_string(), el.clone());
                                }
                            }
                        }
                    } else if k == "\u{0}computed" {
                        if let Value::Object(pair) = &val {
                            let elems = pair.borrow().elements.clone();
                            if elems.len() == 2 {
                                let key = crate::value::to_property_key(&elems[0]);
                                obj.as_object().borrow_mut().set(&key, elems[1].clone());
                            }
                        }
                    } else if k == "__proto__" {
                        obj.as_object().borrow_mut().proto = if matches!(val, Value::Null | Value::Undefined) { None } else { Some(val) };
                    } else {
                        obj.as_object().borrow_mut().set(k, val);
                    }
                }
                Ok(obj)
            }
            Expr::Function {
                name,
                params,
                body,
                async_,
            } => Ok(Value::Function(Rc::new(Function::User {
                name: name.clone(),
                params: params.clone(),
                body: Rc::new(body.clone()),
                closure: env.clone(),
                // Regular function expressions have dynamic `this` (determined
                // by the call site), like declarations. Only arrows capture
                // lexical `this`.
                this: None,
                async_: *async_,
            }))),
            Expr::Arrow {
                params,
                body,
                async_,
            } => {
                let body_stmts = match body.as_ref() {
                    ArrowBody::Expr(e) => vec![Stmt::Return(Some(e.clone()))],
                    ArrowBody::Block(b) => b.clone(),
                };
                Ok(Value::Function(Rc::new(Function::User {
                    name: None,
                    params: params.clone(),
                    body: Rc::new(body_stmts),
                    closure: env.clone(),
                    this: self.this.clone(),
                    async_: *async_,
                })))
            }
            Expr::Yield(inner) => self.eval(inner, env),
            Expr::Await(inner) => {
                let v = self.eval(inner, env)?;
                self.await_value(v)
            }
            Expr::Template(parts) => {
                let mut s = String::new();
                for part in parts {
                    match part {
                        TemplatePart::Literal(t) => s.push_str(t),
                        TemplatePart::Expr(e) => {
                            let v = self.eval(e, env)?;
                            s.push_str(&v.to_string());
                        }
                    }
                }
                Ok(Value::string(s))
            }
            Expr::Spread(_) => Ok(Value::Undefined),
            Expr::Unary { op, expr } => {
                // typeof must not throw on undefined identifiers.
                if *op == UnaryOp::Typeof {
                    let v = match expr.as_ref() {
                        Expr::Ident(name) | Expr::IdentAt(name, _) => env
                            .borrow()
                            .get(name)
                            .or_else(|| self.ctx.get_global(name))
                            .unwrap_or(Value::Undefined),
                        other => self.eval(other, env)?,
                    };
                    return Ok(Value::string(v.type_of()));
                }
                // `delete obj.prop` / `delete obj[key]` must actually remove
                // the property; deleting anything else is a no-op returning true.
                if *op == UnaryOp::Delete {
                    if let Expr::Member { object, property, computed } = expr.as_ref() {
                        let o = self.eval(object, env)?;
                        let key = self.member_key(property, *computed, env)?;
                        if let Value::Object(obj) = &o {
                            obj.borrow_mut().delete(&key);
                        }
                        return Ok(Value::Bool(true));
                    }
                    return Ok(Value::Bool(true));
                }
                let v = self.eval(expr, env)?;
                apply_unary(*op, &v)
            }
            Expr::Update { op, prefix, expr } => self.eval_update(*op, *prefix, expr, env),
            Expr::Binary { op, left, right } => {
                let l = self.eval(left, env)?;
                let r = self.eval(right, env)?;
                if *op == BinaryOp::InstanceOf {
                    return Ok(Value::Bool(self.instanceof_value(&l, &r)));
                }
                Ok(apply_binary(*op, &l, &r))
            }
            Expr::Comma(left, right) => {
                self.eval(left, env)?;
                self.eval(right, env)
            }
            Expr::Logical { op, left, right } => {
                let l = self.eval(left, env)?;
                match op {
                    LogicalOp::And => {
                        if l.is_truthy() {
                            self.eval(right, env)
                        } else {
                            Ok(l)
                        }
                    }
                    LogicalOp::Or => {
                        if l.is_truthy() {
                            Ok(l)
                        } else {
                            self.eval(right, env)
                        }
                    }
                    LogicalOp::Coalesce => {
                        if matches!(l, Value::Undefined | Value::Null) {
                            self.eval(right, env)
                        } else {
                            Ok(l)
                        }
                    }
                }
            }
            Expr::Assign { op, target, value } => self.eval_assign(*op, target, value, env),
            Expr::Conditional {
                test,
                consequent,
                alternate,
            } => {
                if self.eval(test, env)?.is_truthy() {
                    self.eval(consequent, env)
                } else {
                    self.eval(alternate, env)
                }
            }
            Expr::Call { callee, args, line } => {
                self.last_call_line = *line;
                // Optional chaining call: obj?.method(...) short-circuits to
                // undefined when obj is null/undefined.
                if let Expr::OptionalChain {
                    object,
                    property,
                    computed,
                } = callee.as_ref()
                {
                    let base = self.eval(object, env)?;
                    if matches!(base, Value::Undefined | Value::Null) {
                        return Ok(Value::Undefined);
                    }
                    let key = self.member_key(property, *computed, env)?;
                    let mut argv = Vec::new();
                    for a in args {
                        self.eval_arg(a, env, &mut argv)?;
                    }
                    let f = self.get_member(&base, &key)?;
                    if matches!(f, Value::Undefined | Value::Null) {
                        return Ok(Value::Undefined);
                    }
                    return self.call_with_this(base, f, argv);
                }
                // Method call: obj.method(...) binds `this` to obj.
                if let Expr::Member {
                    object,
                    property,
                    computed,
                } = callee.as_ref()
                {
                    let this = self.eval(object, env)?;
                    let key = self.member_key(property, *computed, env)?;
                    let mut argv = Vec::new();
                    for a in args {
                        self.eval_arg(a, env, &mut argv)?;
                    }
                    // dispatchEvent on a *host DOM node*: run registered
                    // handlers synchronously. Plain JS objects (e.g. a
                    // PageElement wrapper with its own dispatchEvent method)
                    // must still use their JS method.
                    if key == "dispatchEvent" && self.ctx.get_prop(&this, "__nodeId").is_some() {
                        let ev = argv.first().cloned().unwrap_or(Value::Undefined);
                        let ty = self
                            .ctx
                            .get_prop(&ev, "type")
                            .map(|v| v.to_string())
                            .or_else(|| match &ev {
                                Value::Object(o) => o.borrow().get("type").map(|v| v.to_string()),
                                _ => None,
                            })
                            .unwrap_or_default();
                        // event.target = dispatch target; currentTarget set per handler.
                        if let Value::Object(o) = &ev {
                            o.borrow_mut().set("target", this.clone());
                        }
                        for h in self.ctx.node_event_handlers(&this, &ty) {
                            if let Value::Object(o) = &ev { o.borrow_mut().set("currentTarget", this.clone()); }
                            let _ = self.invoke(this.clone(), h, vec![ev.clone()]);
                        }
                        return Ok(Value::Bool(true));
                    }
                    // `.click()` on a host node: run the host side effect
                    // (checkbox toggle) and dispatch a bubbling `click` event
                    // to registered listeners / delegated handlers.
                    if key == "click" && self.ctx.get_prop(&this, "__nodeId").is_some() {
                        let _ = self.ctx.call_method(&this, "click", argv.clone());
                        let ev = Value::object();
                        if let Value::Object(o) = &ev {
                            o.borrow_mut().set("type", Value::string("click"));
                            o.borrow_mut().set("bubbles", Value::Bool(true));
                            o.borrow_mut().set("cancelable", Value::Bool(true));
                            o.borrow_mut().set("target", this.clone());
                        }
                        for h in self.ctx.node_event_handlers(&this, "click") {
                            if let Value::Object(o) = &ev { o.borrow_mut().set("currentTarget", this.clone()); }
                            let _ = self.invoke(this.clone(), h, vec![ev.clone()]);
                        }
                        return Ok(Value::Undefined);
                    }
                    // attachShadow: expose the host shadow root as the
                    // standard `shadowRoot` property too.
                    if key == "attachShadow" && self.ctx.get_prop(&this, "__nodeId").is_some() {
                        let r = self.ctx.call_method(&this, &key, argv.clone());
                        if let Some(Ok(shadow)) = &r {
                            let _ = self.set_member(&this, "shadowRoot", shadow.clone());
                        }
                        return r.unwrap_or(Ok(Value::Undefined));
                    }
                    // Host method fast path.
                    if let Some(r) = self.ctx.call_method(&this, &key, argv.clone()) {
                        // Passe 2: run queued mutation callbacks.
                        self.drain_mutation_callbacks();
                        return r;
                    }
                    let f = self.get_member(&this, &key)?;
                    if std::env::var("SF_DEBUG_CALL").is_ok() { eprintln!("CALL key={} argc={} this_is_obj={}", key, argv.len(), matches!(this, Value::Object(_))); }
                    if matches!(f, Value::Undefined) && std::env::var("SF_DEBUG_UNDEF").is_ok() {
                        let stack = self.call_stack.iter().rev().take(6).cloned().collect::<Vec<_>>().join(" <- ");
                        eprintln!("UNDEF-MEMBER key={} this={} argc={} line={} stack=[{}]", key, this.to_string(), argv.len(), self.last_call_line, stack);
                    }
                    return self.call_with_this(this, f, argv);
                }
                let f = self.eval(callee, env)?;
                if matches!(f, Value::Undefined) && std::env::var("SF_DEBUG_UNDEF").is_ok() {
                    eprintln!("UNDEF-CALLEE argc={}", args.len());
                }
                let mut argv = Vec::new();
                for a in args {
                    self.eval_arg(a, env, &mut argv)?;
                }
                self.call(f, argv)
            }
            Expr::Member {
                object,
                property,
                computed,
            } => {
                let o = self.eval(object, env)?;
                let key = self.member_key(property, *computed, env)?;
                self.get_member(&o, &key)
            }
            Expr::OptionalChain {
                object,
                property,
                computed,
            } => {
                let o = self.eval(object, env)?;
                if matches!(o, Value::Undefined | Value::Null) {
                    return Ok(Value::Undefined);
                }
                let key = self.member_key(property, *computed, env)?;
                let v = self.get_member(&o, &key);
                v
            }
            Expr::OptionalCall { callee, args, .. } => {
                let f = self.eval(callee, env)?;
                if matches!(f, Value::Undefined | Value::Null) {
                    return Ok(Value::Undefined);
                }
                let mut argv = Vec::new();
                for a in args { self.eval_arg(a, env, &mut argv)?; }
                self.call(f, argv)
            }
            Expr::New { callee, args } => {
                let f = self.eval(callee, env)?;
                let mut argv = Vec::new();
                for a in args {
                    argv.push(self.eval(a, env)?);
                }
                self.construct(f, argv)
            }
        }
    }

    fn eval_ident(&mut self, name: &str, off: usize, env: &Env) -> Result<Value> {
        if let Some(v) = env.borrow().get(name) {
            return Ok(v);
        }
        if let Some(v) = self.ctx.get_global(name) {
            return Ok(v);
        }
        // `window` is the global object: a property set on it is also a global
        // binding (browser semantics).
        if let Some(win) = self.global.borrow().get("window") {
            if let Value::Object(wo) = &win {
                if let Some(v) = wo.borrow().get(name) {
                    return Ok(v.clone());
                }
            }
        }
        if off > 0 {
            Err(Error::new(format!("ReferenceError: {name} is not defined (offset {off})")))
        } else {
            Err(Error::new(format!("ReferenceError: {name} is not defined")))
        }
    }

    /// Evaluate a call argument, expanding spread of arrays into the arg list.
    fn eval_arg(&mut self, a: &Expr, env: &Env, out: &mut Vec<Value>) -> Result<()> {
        if let Expr::Spread(inner) = a {
            let v = self.eval(inner, env)?;
            if let Value::Object(o) = &v {
                if o.borrow().is_array {
                    out.extend(o.borrow().elements.iter().cloned());
                    return Ok(());
                }
            }
            out.push(v);
        } else {
            out.push(self.eval(a, env)?);
        }
        Ok(())
    }

    fn member_key(&mut self, property: &Expr, computed: bool, env: &Env) -> Result<String> {
        if computed {
            let p = self.eval(property, env)?;
            Ok(to_property_key(&p))
        } else {
            match property {
                Expr::String(s) => Ok(s.clone()),
                _ => Ok(self.eval(property, env)?.to_string()),
            }
        }
    }

    fn eval_update(&mut self, op: UpdateOp, prefix: bool, target: &Expr, env: &Env) -> Result<Value> {
        let old = self.eval(target, env)?;
        let n = old.to_number();
        let new = match op {
            UpdateOp::Inc => n + 1.0,
            UpdateOp::Dec => n - 1.0,
        };
        self.assign_to(target, Value::Number(new), env)?;
        Ok(if prefix { Value::Number(new) } else { Value::Number(n) })
    }

    fn instanceof_value(&self, l: &Value, r: &Value) -> bool {
        let target = match r {
            Value::Function(f) => fn_proto_get_or_create(f),
            other => other.clone(),
        };
        let Value::Object(obj) = l else { return false };
        let mut cur = obj.borrow().proto.clone();
        while let Some(Value::Object(p)) = cur {
            if Value::Object(p.clone()).strict_eq(&target) { return true; }
            cur = p.borrow().proto.clone();
        }
        false
    }

    fn eval_assign(&mut self, op: AssignOp, target: &Expr, value: &Expr, env: &Env) -> Result<Value> {
        let rhs = self.eval(value, env)?;
        let new = match op {
            AssignOp::Assign => rhs,
            AssignOp::Add => {
                let cur = self.eval(target, env)?;
                apply_binary(BinaryOp::Add, &cur, &rhs)
            }
            AssignOp::Sub => {
                let cur = self.eval(target, env)?;
                apply_binary(BinaryOp::Sub, &cur, &rhs)
            }
            AssignOp::Mul => {
                let cur = self.eval(target, env)?;
                apply_binary(BinaryOp::Mul, &cur, &rhs)
            }
            AssignOp::Xor => {
                let cur = self.eval(target, env)?;
                apply_binary(BinaryOp::BitXor, &cur, &rhs)
            }
            AssignOp::BitOr | AssignOp::BitAnd | AssignOp::Shl | AssignOp::Shr | AssignOp::UShr
            | AssignOp::Div | AssignOp::Mod | AssignOp::Pow => {
                let cur = self.eval(target, env)?;
                let bop = match op {
                    AssignOp::BitOr => BinaryOp::BitOr,
                    AssignOp::BitAnd => BinaryOp::BitAnd,
                    AssignOp::Shl => BinaryOp::Shl,
                    AssignOp::Shr => BinaryOp::Shr,
                    AssignOp::UShr => BinaryOp::UShr,
                    AssignOp::Div => BinaryOp::Div,
                    AssignOp::Mod => BinaryOp::Mod,
                    _ => BinaryOp::Pow,
                };
                apply_binary(bop, &cur, &rhs)
            }
            AssignOp::Coalesce => {
                let cur = self.eval(target, env)?;
                if matches!(cur, Value::Null | Value::Undefined) { rhs } else { cur }
            }
            AssignOp::Or => {
                let cur = self.eval(target, env)?;
                if cur.is_truthy() { cur } else { rhs }
            }
            AssignOp::And => {
                let cur = self.eval(target, env)?;
                if cur.is_truthy() { rhs } else { cur }
            }
        };
        self.assign_to(target, new.clone(), env)?;
        Ok(new)
    }

    fn assign_to(&mut self, target: &Expr, v: Value, env: &Env) -> Result<()> {
        match target {
            Expr::Ident(name) | Expr::IdentAt(name, _) => {
                if !env.borrow_mut().assign(name, v.clone()) {
                    // Define on global if missing (sloppy mode).
                    env.borrow_mut().define(name.clone(), v);
                }
                Ok(())
            }
            Expr::Member {
                object,
                property,
                computed,
            } => {
                let o = self.eval(object, env)?;
                let key = self.member_key(property, *computed, env)?;
                self.set_member(&o, &key, v)
            }
            _ => Err(Error::new("Invalid assignment target")),
        }
    }

    // ----- Member access -----

    fn get_member(&mut self, o: &Value, key: &str) -> Result<Value> {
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
                    let is_test = key == "test";
                    return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                        move |_it, _this, args| {
                            let s = args.first().map(|v| v.to_string()).unwrap_or_default();
                            let ms = crate::regex::find_matches(&src, &s);
                            if is_test {
                                return Ok(Value::Bool(!ms.is_empty()));
                            }
                            match ms.into_iter().next() {
                                Some((start, end)) => {
                                    let matched = s[start..end].to_string();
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
                if key == "indexOf" {
                    let s = s.clone();
                    return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                        move |_it, _t, args| {
                            let needle = args.first().map(|v| v.to_string()).unwrap_or_default();
                            let idx: i64 = s.find(&needle).map(|i| s[..i].chars().count() as i64).unwrap_or(-1);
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
                    let src = if let Value::Object(o) = &pat { o.borrow().get("source").map(|v| v.to_string()).unwrap_or_default() } else { pat.to_string() };
                    let idx = crate::regex::find_matches(&src, &s).into_iter().next().map(|(i,_)| i as f64).unwrap_or(-1.0);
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
                            let src = if let Value::Object(o) = &pattern { o.borrow().get("source").map(|v| v.to_string()).unwrap_or_default() } else { String::new() };
                            match &to {
                                Value::Function(_) => {
                                    let groups = regex_group_patterns(&src);
                                    let out = crate::regex::replace_with(&src, &s, |m| {
                                        let mut argv = vec![Value::string(m)];
                                        for g in &groups {
                                            let span = crate::regex::find_matches(g, m).into_iter().next();
                                            argv.push(Value::string(match span {
                                                Some((a, b)) => m.chars().skip(a).take(b - a).collect(),
                                                None => String::new(),
                                            }));
                                        }
                                        match it.invoke(Value::Undefined, to.clone(), vec![Value::array(argv)]) {
                                            Ok(v) => v.to_string(),
                                            Err(_) => String::new(),
                                        }
                                    });
                                    Ok(Value::string(out))
                                }
                                _ => {
                                    let rep = to.to_string();
                                    Ok(Value::string(crate::regex::replace_with(&src, &s, |_| rep.clone())))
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
                if key == "split" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| { let sep=a.first().map(|v|v.to_string()).unwrap_or_default(); let parts: Vec<Value> = s.split(&sep).map(|p| Value::string(p.to_string())).collect(); Ok(Value::array(parts)) }))))); }
                if key == "match" {
                    let s = s.clone();
                    return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
                        let pattern = a.first().cloned().unwrap_or(Value::Undefined);
                        let src = if let Value::Object(o) = &pattern {
                            if matches!(o.borrow().get("__isRegExp"), Some(Value::Bool(true))) {
                                o.borrow().get("source").map(|v| v.to_string()).unwrap_or_default()
                            } else {
                                pattern.to_string()
                            }
                        } else {
                            pattern.to_string()
                        };
                        let ms = crate::regex::find_matches(&src, &s);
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
                    let mut src = if let Value::Object(o) = &pattern { o.borrow().get("source").map(|v| v.to_string()).unwrap_or_default() } else { String::new() };
                    // The lexer appends flags to the source string; strip trailing flag chars.
                    while let Some(c) = src.chars().last() {
                        if matches!(c, 'g' | 'i' | 'm' | 's' | 'u' | 'y') { src.pop(); } else { break; }
                    }
                    let matches = crate::regex::find_matches(&src, &s);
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
                    let desc = a.first().map(|v| v.to_string()).unwrap_or_default();
                    Ok(Value::string(format!("Symbol.for({desc})")))
                })))))
            }
            Value::Function(f)
                if SYMBOL_CTOR.with(|c| c.get() == Rc::as_ptr(f) as usize)
                    && matches!(key, "iterator" | "asyncIterator" | "toStringTag" | "species" | "hasInstance" | "toPrimitive" | "unscopables" | "match" | "replace" | "search" | "split") =>
            {
                Ok(Value::string(format!("Symbol.{key}")))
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
                                let _ = it.invoke(Value::Undefined, cb.clone(), vec![v, Value::Number(i as f64)]);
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
                if key == "hasOwnProperty" && obj_ref.get(key).is_none() {
                    let src = obj.clone();
                    drop(obj_ref);
                    return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                        move |_i, _t, a| {
                            let k = a.first().map(|v| v.to_string()).unwrap_or_default();
                            Ok(Value::Bool(src.borrow().get(&k).is_some()))
                        },
                    )))));
                }
                if key == "propertyIsEnumerable" && obj_ref.get(key).is_none() {
                    let src = obj.clone();
                    drop(obj_ref);
                    return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                        move |_i, _t, a| {
                            let k = a.first().map(|v| v.to_string()).unwrap_or_default();
                            Ok(Value::Bool(src.borrow().get(&k).is_some()))
                        },
                    )))));
                }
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
                                        let _ = it.invoke(Value::Undefined, cb.clone(), vec![v, Value::Number(i as f64)]);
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
                                        out.push(it.invoke(Value::Undefined, cb.clone(), vec![v, Value::Number(i as f64)])?);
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
                                        let keep = it.invoke(Value::Undefined, cb.clone(), vec![v.clone(), Value::Number(i as f64)])?;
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
                                        let r = it.invoke(Value::Undefined, cb.clone(), vec![v, Value::Number(i as f64)])?;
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
                                        if it.invoke(Value::Undefined, cb.clone(), vec![v.clone(), Value::Number(i as f64)])?.is_truthy() { return Ok(v); }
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
                                        if it.invoke(Value::Undefined, cb.clone(), vec![v.clone(), Value::Number(i as f64)])?.is_truthy() { return Ok(Value::Number(i as f64)); }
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
                                        if it.invoke(Value::Undefined, cb.clone(), vec![v.clone(), Value::Number(i as f64)])?.is_truthy() { return Ok(v); }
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
                                        if it.invoke(Value::Undefined, cb.clone(), vec![v, Value::Number(i as f64)])?.is_truthy() { return Ok(Value::Number(i as f64)); }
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
                                        if it.invoke(Value::Undefined, cb.clone(), vec![v, Value::Number(i as f64)])?.is_truthy() { return Ok(Value::Bool(true)); }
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
                                        if !it.invoke(Value::Undefined, cb.clone(), vec![v, Value::Number(i as f64)])?.is_truthy() { return Ok(Value::Bool(false)); }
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
                                        acc = it.invoke(Value::Undefined, cb.clone(), vec![acc, v, Value::Number(i as f64)])?;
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
                let val = obj_ref.get(key).cloned();
                // Walk the prototype chain if not found on the instance.
                let val = match val {
                    Some(v) => Some(v),
                    None => walk_proto(&obj_ref, key),
                };
                drop(obj_ref);
                let val = val.unwrap_or(Value::Undefined);
                self.ic = Some((ptr, key.to_string(), val.clone()));
                Ok(val)
            }
            _ => Ok(Value::Undefined),
        }
    }



    /// Schedule queued MutationObserver callbacks as microtasks.
    ///
    /// The observer's record queue is *not* drained here: the spec only queues
    /// a single "notify" microtask per observer, and the queue is read (and
    /// emptied) when that microtask actually runs. That way a synchronous
    /// `takeRecords()`/`disconnect()` before the microtask still observes and
    /// clears the records.
    fn drain_mutation_callbacks(&mut self) {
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

    fn set_member(&mut self, o: &Value, key: &str, v: Value) -> Result<()> {
        self.profile.member_sets += 1;
        if self.ctx.set_prop(o, key, v.clone()) {
            // Passe 2: property writes can emit mutation records.
            self.drain_mutation_callbacks();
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

    // ----- Calls -----

    fn call(&mut self, f: Value, args: Vec<Value>) -> Result<Value> {
        self.call_with_this(Value::Undefined, f, args)
    }

    fn call_with_this(&mut self, this: Value, f: Value, args: Vec<Value>) -> Result<Value> {
        self.profile.calls += 1;
        // Host method on a non-function value?
        match &f {
            Value::Function(func) => match func.as_ref() {
                Function::Native(nf) => nf(self, this, args),
                Function::User {
                    name,
                    params,
                    body,
                    closure,
                    this: bound_this,
                    async_,
                    ..
                } => {
                    if std::env::var("SF_DEBUG_CALL").is_ok() { eprintln!("USERCALL2 name={:?} async={:?} argc={} this={}", name, async_, params.len(), this.to_string()); }
                    self.depth += 1;
                    if self.depth > MAX_DEPTH {
                        self.depth -= 1;
                        return Err(Error::new("RangeError: call stack exceeded"));
                    }
                    // A class constructor invoked with an existing host element
                    // as `this` (custom-element upgrade) needs the prototype
                    // link that `new` would normally install.
                    if let Value::Object(obj) = &this {
                        let is_host = obj.borrow().get("__nodeId").is_some();
                        let has_proto = obj.borrow().proto.is_some();
                        if is_host && !has_proto {
                            let proto = fn_proto_get_or_create(func);
                            obj.borrow_mut().proto = Some(proto);
                        }
                    }
                    let call_env = Scope::new(Some(closure.clone()));
                    for (i, p) in params.iter().enumerate() {
                        let v = args.get(i).cloned().unwrap_or(Value::Undefined);
                        call_env.borrow_mut().define(p.clone(), v);
                    }
                    call_env.borrow_mut().define("arguments".to_string(), Value::array(args.clone()));
                    let prev_this = self.this.replace(bound_this.clone().unwrap_or(this));
                    self.call_stack.push(format!("{}@{}", name.clone().unwrap_or_else(|| "<anon>".into()), self.current_module.clone().unwrap_or_default()));
                    let result = self.exec_body(body, &call_env);
                    self.call_stack.pop();
                    self.this = prev_this;
                    self.depth -= 1;
                    let value = match result? {
                        Completion::Return(v) => v,
                        Completion::Throw(v) => {
                            if *async_ {
                                let p = self.new_promise();
                                self.reject_promise(p.clone(), v)?;
                                return Ok(Value::Promise(p));
                            }
                            return Err(self.throw_to_error(v));
                        }
                        Completion::Normal | Completion::Break | Completion::Continue => Value::Undefined,
                    };
                    if *async_ {
                        // M4: async runs synchronously; wrap the result in a
                        // fulfilled promise (await of pending is not suspended).
                        let p = self.new_promise();
                        self.resolve_promise(p.clone(), value)?;
                        Ok(Value::Promise(p))
                    } else {
                        Ok(value)
                    }
                }
            },
            _ => {
                if let Value::Object(o) = &f {
                    let trap = o.borrow().get("__call").cloned();
                    if let Some(t) = trap {
                        return self.call_with_this(this, t, args);
                    }
                }
                let module = self.current_module.clone().unwrap_or_default();
                let line = self.last_call_line;
                let stack = self.call_stack.iter().rev().take(8).cloned().collect::<Vec<_>>().join(" <- ");
                // Maybe a host object with a call trap; otherwise error.
                Err(Error::new(format!(
                    "TypeError: {} is not a function (module {} line {} stack [{}])",
                    f.to_string(),
                    module,
                    line,
                    stack
                )))
            }
        }
    }

    /// Hoist function declarations and `var` names to the top of a scope.
    fn hoist(&mut self, body: &[Stmt], env: &Env) {
        for stmt in body {
            match stmt {
                Stmt::FunctionDecl { name, params, body, async_ } => {
                    let f = Value::Function(Rc::new(Function::User {
                        name: Some(name.clone()),
                        params: params.clone(),
                        body: Rc::new(body.clone()),
                        closure: env.clone(),
                        this: None,
                        async_: *async_,
                    }));
                    env.borrow_mut().define(name.clone(), f);
                }
                Stmt::VarDecl { name, .. } => {
                    if env.borrow().get(name).is_none() {
                        env.borrow_mut().define(name.clone(), Value::Undefined);
                    }
                }
                Stmt::NoScopeBlock(inner) => self.hoist(inner, env),
                _ => {}
            }
        }
    }

    fn exec_body(&mut self, body: &[Stmt], env: &Env) -> Result<Completion> {
        self.hoist(body, env);
        for s in body {
            match self.exec_stmt(s, env)? {
                Completion::Normal => {}
                other => return Ok(other),
            }
        }
        Ok(Completion::Normal)
    }

    fn construct(&mut self, f: Value, args: Vec<Value>) -> Result<Value> {
        // `new` on a user function: fresh `this` object linked to the
        // constructor's `.prototype` (prototype chain for methods).
        if let Value::Function(func) = &f {
            if let Function::User { .. } = func.as_ref() {
                let obj = match fn_proto_get_or_create(func) {
                    Value::Object(proto) => match proto.borrow().get("__customTag") {
                        Some(Value::String(tag)) => {
                            self.ctx.create_element(&tag).unwrap_or_else(Value::object)
                        }
                        _ => Value::object(),
                    },
                    _ => Value::object(),
                };
                // Ensure prototype exists so methods assigned inside the
                // constructor body (and class methods) are visible on `this`.
                let proto = fn_proto_get_or_create(func);
                if let Value::Object(oo) = &obj {
                    oo.borrow_mut().proto = Some(proto);
                }
                let r = self.call_with_this(obj.clone(), f, args)?;
                return Ok(match r {
                    Value::Object(_) | Value::Promise(_) => r,
                    _ => obj,
                });
            }
        }
        self.call(f, args)
    }

    fn set_last(&self, v: Value) {
        Self::LAST.with(|l| *l.borrow_mut() = Some(v));
    }

    // ----- Promises -----

    fn promise_member(&mut self, p: &Rc<RefCell<Promise>>, key: &str) -> Result<Value> {
        let p = p.clone();
        match key {
            "then" => Ok(Value::Function(Rc::new(Function::Native(Box::new(
                move |it, _this, args| {
                    let on_f = args.first().cloned().unwrap_or(Value::Undefined);
                    let on_r = args.get(1).cloned().unwrap_or(Value::Undefined);
                    let chained = it.new_promise();
                    it.promise_then_chain(p.clone(), on_f, on_r, chained.clone());
                    Ok(Value::Promise(chained))
                },
            ))))),
            "catch" => Ok(Value::Function(Rc::new(Function::Native(Box::new(
                move |it, _this, args| {
                    let on_r = args.first().cloned().unwrap_or(Value::Undefined);
                    let chained = it.new_promise();
                    it.promise_then_chain(p.clone(), Value::Undefined, on_r, chained.clone());
                    Ok(Value::Promise(chained))
                },
            ))))),
            _ => Ok(Value::Undefined),
        }
    }

    /// Register reactions on a promise and wire the chained promise (the
    /// `then` primitive). When `p` settles, run the handler and settle
    /// `chained` with its result (or the rejection reason).
    fn promise_then_chain(
        &mut self,
        p: Rc<RefCell<Promise>>,
        on_f: Value,
        on_r: Value,
        chained: Rc<RefCell<Promise>>,
    ) {
        let state = p.borrow().state;
        let chained_val = Value::Promise(chained.clone());
        match state {
            PromiseState::Pending => {
                p.borrow_mut()
                    .reactions
                    .push((on_f, on_r, Some(chained_val)));
            }
            PromiseState::Fulfilled | PromiseState::Rejected => {
                let value = p.borrow().value.clone();
                let handler = if state == PromiseState::Fulfilled {
                    on_f
                } else {
                    on_r
                };
                self.enqueue(Box::new(move |it| {
                    it.run_reaction(handler, value, chained);
                    Ok(())
                }));
            }
        }
    }

    /// Run a reaction handler and settle the chained promise.
    fn run_reaction(&mut self, handler: Value, value: Value, chained: Rc<RefCell<Promise>>) {
        if matches!(handler, Value::Undefined) {
            // Pass-through: propagate value/rejection.
            return;
        }
        match self.invoke(value.clone(), handler, vec![value]) {
            Ok(result) => {
                let _ = self.resolve_promise(chained, result);
            }
            Err(e) => {
                let _ = self.reject_promise(chained, Value::string(e.to_string()));
            }
        }
    }

    /// Await a value: if it's a fulfilled promise, return its value; if
    /// rejected, propagate as an error; pending is treated as undefined (M4
    /// does not suspend).
    fn await_value(&mut self, v: Value) -> Result<Value> {
        match v {
            Value::Promise(p) => {
                let mut guard = 0;
                loop {
                    self.drain_microtasks()?;
                    let state = p.borrow().state;
                    let inner = p.borrow().value.clone();
                    match state {
                        PromiseState::Fulfilled => return Ok(inner),
                        PromiseState::Rejected => {
                            // Surface as a JS throw so the enclosing
                            // try/catch (Promise.race timeouts, etc.) works.
                            self.pending_throw = Some(inner);
                            return Ok(Value::Undefined);
                        }
                        PromiseState::Pending => {
                            guard += 1;
                            if guard > 100_000 {
                                return Ok(Value::Undefined);
                            }
                            // Drive the host loop (timers/rAF) to settle it.
                            match self.ctx.pump_event_loop() {
                                Some(cb) => {
                                    if let Err(e) = self.invoke(Value::Undefined, cb, Vec::new()) {
                                        // An uncaught error in a pumped timer/rAF
                                        // callback must not silently break the
                                        // await chain; surface it as a JS throw.
                                        if self.pending_throw.is_none() {
                                            self.pending_throw = Some(Value::string(e.to_string()));
                                        }
                                    }
                                }
                                None => return Ok(Value::Undefined),
                            }
                        }
                    }
                }
            }
            other => Ok(other),
        }
    }

    // ----- Modules (M4 subset) -----

    fn exec_import(&mut self, spec: &str, bindings: &ImportBindings, env: &Env) -> Result<()> {
        // Resolve relative specifiers against the current module URL.
        let resolved = self.resolve_specifier(spec);
        let source = self
            .ctx
            .get_module_source(&resolved)
            .or_else(|| self.ctx.get_module_source(spec))
            .ok_or_else(|| Error::new(format!("module not found: {spec} (resolved {resolved})")))?;
        // Evaluate the imported module with its own URL as the base so its
        // relative imports resolve correctly.
        let prev = self.current_module.replace(resolved.clone());
        let exports = self.eval_module(&source);
        self.current_module = prev;
        let exports = exports?;
        match bindings {
            ImportBindings::None => {}
            ImportBindings::Default(name) => {
                let def = module_get(&exports, "default");
                env.borrow_mut().define(name.clone(), def);
            }
            ImportBindings::Namespace(ns) => {
                env.borrow_mut().define(ns.clone(), exports);
            }
            ImportBindings::Named(list) => {
                for (imported, local) in list {
                    let v = module_get(&exports, imported);
                    env.borrow_mut().define(local.clone(), v);
                }
            }
        }
        Ok(())
    }

    fn exec_export(&mut self, kind: &ExportKind, env: &Env) -> Result<()> {
        match kind {
            ExportKind::Decl(stmt) => {
                // Execute the declaration, then export its binding name.
                self.exec_stmt(stmt, env)?;
                let name = match stmt.as_ref() {
                    Stmt::FunctionDecl { name, .. } => Some(name.clone()),
                    Stmt::VarDecl { name, .. } => Some(name.clone()),
                    // A class with static members desugars to a NoScopeBlock
                    // whose first statement is the class FunctionDecl.
                    Stmt::NoScopeBlock(stmts) => stmts.iter().find_map(|s| match s {
                        Stmt::FunctionDecl { name, .. } => Some(name.clone()),
                        Stmt::VarDecl { name, .. } => Some(name.clone()),
                        _ => None,
                    }),
                    _ => None,
                };
                if let Some(name) = name {
                    let v = env.borrow().get(&name).unwrap_or(Value::Undefined);
                    self.record_export(name, v);
                }
                Ok(())
            }
            ExportKind::Named(list) => {
                for (local, exported, _off) in list {
                    let v = env.borrow().get(local).unwrap_or(Value::Undefined);
                    self.record_export(exported.clone(), v);
                }
                Ok(())
            }
            ExportKind::Default(expr) => {
                let v = self.eval(expr, env)?;
                self.record_export("default".to_string(), v);
                Ok(())
            }
        }
    }

    fn eval_module(&mut self, source: &str) -> Result<Value> {
        let program = crate::parser::parse(source)?;
        let exports = Value::object();
        let prev = self.module_exports.replace(exports.clone());
        let env = Scope::new(Some(self.global.clone()));
        self.hoist(&program.body, &env);
        for stmt in &program.body {
            self.exec_stmt(stmt, &env)?;
        }
        self.module_exports = prev;
        Ok(exports)
    }

    /// Evaluate a module source with `url` as the current module (for relative
    /// import resolution), returning its exports object.
    pub fn eval_module_at(&mut self, source: &str, url: &str) -> Result<Value> {
        let prev = self.current_module.replace(url.to_string());
        let r = self.eval_module(source);
        self.current_module = prev;
        r
    }

    /// Resolve a module specifier relative to the current module URL.
    fn resolve_specifier(&self, spec: &str) -> String {
        if spec.starts_with("http") || spec.starts_with("file:") || !spec.starts_with('.') {
            return spec.to_string();
        }
        match &self.current_module {
            Some(base) => resolve_url(base, spec),
            None => spec.to_string(),
        }
    }

    /// Set the current module URL (for relative imports).
    /// Public member lookup for hosts driving custom-element lifecycle.
    pub fn host_get_member(&mut self, o: &Value, key: &str) -> Result<Value> {
        self.get_member(o, key)
    }

    /// Mark a constructor as a registered custom element class.
    pub fn mark_custom_element(&mut self, ctor: &Value, tag: &str) {
        if let Ok(proto) = self.get_member(ctor, "prototype") {
            if let Value::Object(o) = proto {
                o.borrow_mut().set("__customTag", Value::string(tag));
            }
        }
    }

    pub fn set_current_module(&mut self, url: Option<String>) {
        self.current_module = url;
    }

    /// Get the current module URL.
    pub fn current_module_url(&self) -> Option<String> {
        self.current_module.clone()
    }

    fn record_export(&mut self, name: String, v: Value) {
        if let Some(exp) = &self.module_exports {
            exp.as_object().borrow_mut().set(&name, v);
        }
    }
}

/// Resolve a relative specifier against a base URL (RFC 3986-ish join).
fn resolve_url(base: &str, spec: &str) -> String {
    // Split base into dir + last segment.
    let (dir, _) = match base.rfind('/') {
        Some(i) => (&base[..=i], &base[i + 1..]),
        None => ("", base),
    };
    let joined = format!("{dir}{spec}");
    // Normalize ./ and ../ segments.
    let mut parts: Vec<&str> = Vec::new();
    for seg in joined.split('/') {
        match seg {
            "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

thread_local! {
    /// Function prototypes: function pointer -> prototype object.
    static FN_PROTOS: std::cell::RefCell<std::collections::HashMap<usize, Value>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

fn fn_proto_get(f: &Value) -> Option<Value> {
    if let Value::Function(rc) = f {
        let ptr = Rc::as_ptr(rc) as usize;
        return FN_PROTOS.with(|m| m.borrow().get(&ptr).cloned());
    }
    None
}

/// Set a static property on a function value (stored in `FN_PROPS`, which
/// `get_member` consults for functions).
fn set_fn_prop(f: &Rc<Function>, key: &str, v: Value) {
    let ptr = Rc::as_ptr(f) as usize;
    FN_PROPS.with(|m| {
        m.borrow_mut().entry(ptr).or_default().borrow_mut().insert(key.to_string(), v);
    });
}

fn fn_proto_get_or_create(f: &Rc<Function>) -> Value {
    let ptr = Rc::as_ptr(f) as usize;
    FN_PROTOS.with(|m| {
        let mut m = m.borrow_mut();
        m.entry(ptr).or_insert_with(|| Value::object()).clone()
    })
}

/// Walk an object's prototype chain looking for `key`.
fn walk_proto(o: &Object, key: &str) -> Option<Value> {
    let mut cur = o.proto.clone();
    while let Some(p) = cur {
        if let Value::Object(po) = &p {
            let po = po.borrow();
            if let Some(v) = po.get(key) {
                return Some(v.clone());
            }
            cur = po.proto.clone();
        } else {
            break;
        }
    }
    None
}

fn module_get(exports: &Value, name: &str) -> Value {
    if let Value::Object(o) = exports {
        if let Some(v) = o.borrow().get(name) {
            return v.clone();
        }
        // CJS interop: `import X from '...'` with no default -> the namespace.
        if name == "default" {
            return exports.clone();
        }
    }
    Value::Undefined
}

/// Minimal JSON.stringify for numbers, strings, arrays, and plain objects.
fn json_stringify(v: &Value) -> String {
    match v {
        Value::Undefined | Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => {
            if n.is_finite() {
                fmt_number_pub(*n)
            } else {
                "null".to_string()
            }
        }
        Value::String(s) => json_quote(s),
        Value::Object(o) => {
            let o = o.borrow();
            if o.is_array {
                let parts: Vec<String> = o.elements.iter().map(json_stringify).collect();
                format!("[{}]", parts.join(","))
            } else {
                let parts: Vec<String> = o
                    .ordered()
                    .into_iter()
                    .map(|(k, val)| format!("{}:{}", json_quote(&k), json_stringify(&val)))
                    .collect();
                format!("{{{}}}", parts.join(","))
            }
        }
        _ => "null".to_string(),
    }
}

/// Extract parenthesized subpatterns from a regex source for callback args.
fn regex_group_patterns(src: &str) -> Vec<String> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\\' {
            i += 2;
            continue;
        }
        if chars[i] == '(' {
            let start = i + 1;
            let mut depth = 1;
            i += 1;
            while i < chars.len() && depth > 0 {
                if chars[i] == '\\' { i += 2; continue; }
                if chars[i] == '(' { depth += 1; }
                if chars[i] == ')' { depth -= 1; }
                if depth > 0 { i += 1; }
            }
            out.push(chars[start..i.min(chars.len())].iter().collect());
        }
        i += 1;
    }
    out
}

/// Minimal JSON.parse: objects, arrays, strings, numbers, bools, null.
fn json_parse(s: &str) -> Value {
    let b: Vec<char> = s.chars().collect();
    let mut i = 0;
    let v = parse_json_value(&b, &mut i);
    v.unwrap_or(Value::Null)
}

fn skip_ws(b: &[char], i: &mut usize) {
    while *i < b.len() && b[*i].is_whitespace() { *i += 1; }
}

fn parse_json_value(b: &[char], i: &mut usize) -> Option<Value> {
    skip_ws(b, i);
    match b.get(*i)? {
        '{' => {
            *i += 1;
            let o = Value::object();
            loop {
                skip_ws(b, i);
                if b.get(*i) == Some(&'}') { *i += 1; break; }
                let key = parse_json_string(b, i)?;
                skip_ws(b, i);
                if b.get(*i) == Some(&':') { *i += 1; }
                let val = parse_json_value(b, i)?;
                o.as_object().borrow_mut().set(&key, val);
                skip_ws(b, i);
                if b.get(*i) == Some(&',') { *i += 1; }
            }
            Some(o)
        }
        '[' => {
            *i += 1;
            let mut arr = Vec::new();
            loop {
                skip_ws(b, i);
                if b.get(*i) == Some(&']') { *i += 1; break; }
                arr.push(parse_json_value(b, i)?);
                skip_ws(b, i);
                if b.get(*i) == Some(&',') { *i += 1; }
            }
            Some(Value::array(arr))
        }
        '"' => parse_json_string(b, i).map(Value::string),
        't' | 'f' | 'n' => {
            let rest: String = b[*i..].iter().collect();
            if rest.starts_with("true") { *i += 4; Some(Value::Bool(true)) }
            else if rest.starts_with("false") { *i += 5; Some(Value::Bool(false)) }
            else if rest.starts_with("null") { *i += 4; Some(Value::Null) }
            else { None }
        }
        _ => {
            let start = *i;
            while *i < b.len() && (b[*i].is_ascii_digit() || b[*i]=='-'||b[*i]=='+'||b[*i]=='.'||b[*i]=='e'||b[*i]=='E') { *i += 1; }
            let n: String = b[start..*i].iter().collect();
            n.parse().ok().map(Value::Number)
        }
    }
}

fn parse_json_string(b: &[char], i: &mut usize) -> Option<String> {
    if b.get(*i) != Some(&'"') { return None; }
    *i += 1;
    let mut s = String::new();
    while let Some(&c) = b.get(*i) {
        *i += 1;
        match c {
            '"' => return Some(s),
            '\\' => { if let Some(&e)=b.get(*i){ *i+=1; s.push(match e {'n'=>'\n','t'=>'\t','r'=>'\r',o=>o}); } }
            c => s.push(c),
        }
    }
    None
}

fn json_quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// Array constructor with a prototype carrying generic methods that operate on
/// `this` (so Array.prototype.indexOf.call(arr, x) works).
fn array_ctor() -> Value {
    let proto = Value::object();
    proto.as_object().borrow_mut().set(
        "indexOf",
        Value::Function(Rc::new(Function::Native(Box::new(|_i, this, args| {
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
        Value::Function(Rc::new(Function::Native(Box::new(|it, this, args| {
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
    let f = Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::array(Vec::new()))))));
    if let Value::Function(fun) = &f {
        set_fn_prop(fun, "prototype", proto.clone());
        // Array.from(iterable)
        set_fn_prop(fun, "from", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
            let src = a.first().cloned().unwrap_or(Value::Undefined);
            if let Value::Object(o) = &src {
                let o = o.borrow();
                if o.is_array { return Ok(Value::array(o.elements.clone())); }
                // array-like / keys
                if !o.elements.is_empty() { return Ok(Value::array(o.elements.clone())); }
            }
            Ok(Value::array(Vec::new()))
        })))));
        set_fn_prop(fun, "isArray", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
            let is_array = matches!(a.first(), Some(Value::Object(o)) if o.borrow().is_array);
            Ok(Value::Bool(is_array))
        })))));
    }
    // `Array.prototype` is materialised by `get_member` from FN_PROTOS, not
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

/// `String(x)` / `Number(x)` / `Boolean(x)` global constructors. Called as
/// functions they must return the primitive conversion (the old stub returned
/// `undefined`, which broke string coercion in real suite code).
fn primitive_ctor(kind: &str) -> Value {
    let kind = kind.to_string();
    Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, a| {
        let v = a.first().cloned().unwrap_or(Value::Undefined);
        Ok(match kind.as_str() {
            "String" => Value::string(v.to_string()),
            "Number" => Value::Number(v.to_number()),
            "Boolean" => Value::Bool(v.is_truthy()),
            _ => Value::Undefined,
        })
    }))))
}

/// Object.keys for plain objects and arrays.
fn object_keys(v: &Value) -> Vec<Value> {
    match v {
        Value::Object(o) => {
            let o = o.borrow();
            if o.is_array {
                (0..o.elements.len())
                    .map(|i| Value::string(i.to_string()))
                    .collect()
            } else {
                o.keys().into_iter().map(Value::string).collect()
            }
        }
        _ => Vec::new(),
    }
}

fn object_values(v: &Value) -> Vec<Value> {
    match v {
        Value::Object(o) => {
            let o = o.borrow();
            if o.is_array {
                o.elements.clone()
            } else {
                o.ordered().into_iter().map(|(_, v)| v).collect()
            }
        }
        _ => Vec::new(),
    }
}

fn format_radix(n: f64, radix: u32) -> String {
    let mut v = n.trunc() as i64;
    if v == 0 { return "0".to_string(); }
    let neg = v < 0;
    if neg { v = -v; }
    let digits = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut out = Vec::new();
    while v > 0 {
        out.push(digits[(v % radix as i64) as usize] as char);
        v /= radix as i64;
    }
    if neg { out.push('-'); }
    out.iter().rev().collect()
}

fn fmt_number_pub(n: f64) -> String {
    if n == n.trunc() && n.abs() < 1e21 {
        format!("{}", n as i64)
    } else {
        n.to_string()
    }
}

fn string_prop(s: &Rc<str>, key: &str) -> Value {
    match key {
        "length" => Value::Number(s.chars().count() as f64),
        _ => Value::Undefined,
    }
}

impl Value {
    pub fn as_object(&self) -> &Rc<RefCell<Object>> {
        match self {
            Value::Object(o) => o,
            _ => panic!("not an object"),
        }
    }
}

fn percent_decode(s: &str) -> String {
    // Minimal application/x-www-form-urlencoded decoding.
    let mut out = String::new();
    let bytes = s.replace('+', " ");
    let mut chars = bytes.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' {
            let h = chars.next();
            let l = chars.next();
            if let (Some(h), Some(l)) = (h, l) {
                if let Ok(n) = u8::from_str_radix(&format!("{}{}", h, l), 16) { out.push(n as char); continue; }
            }
        }
        out.push(c);
    }
    out
}

fn value_eq(a: &Value, b: &Value) -> bool { a.strict_eq(b) }

fn store_set_add(store: &Value, v: Value) {
    if let Value::Object(o) = store {
        let mut o = o.borrow_mut();
        if !o.elements.iter().any(|x| value_eq(x, &v)) { o.elements.push(v); }
    }
}
fn store_set_has(store: &Value, v: &Value) -> bool {
    if let Value::Object(o) = store { return o.borrow().elements.iter().any(|x| value_eq(x, v)); }
    false
}
fn store_set_delete(store: &Value, v: &Value) {
    if let Value::Object(o) = store { let mut o=o.borrow_mut(); o.elements.retain(|x| !value_eq(x, v)); }
}
fn store_set_size(store: &Value) -> usize {
    if let Value::Object(o) = store { return o.borrow().elements.len(); }
    0
}
fn map_pos(keys: &Value, key: &Value) -> Option<usize> {
    if let Value::Object(o) = keys { return o.borrow().elements.iter().position(|x| value_eq(x, key)); }
    None
}
fn map_set(keys: &Value, vals: &Value, key: Value, val: Value) {
    match map_pos(keys, &key) {
        Some(i) => { if let Value::Object(o)=vals { let mut o=o.borrow_mut(); if i<o.elements.len() { o.elements[i]=val; } } }
        None => {
            if let Value::Object(k)=keys { k.borrow_mut().elements.push(key); }
            if let Value::Object(v)=vals { v.borrow_mut().elements.push(val); }
        }
    }
}
fn map_get(keys: &Value, vals: &Value, key: &Value) -> Option<Value> {
    map_pos(keys, key).and_then(|i| { if let Value::Object(o)=vals { return o.borrow().elements.get(i).cloned(); } None })
}

// ===== Date helper functions =====

/// Parse a date string and return milliseconds since epoch.
// Simplified implementation - handles common ISO 8601 formats and RFC 2822
fn parse_date_string(s: &str) -> f64 {
    let s = s.trim();
    if s.is_empty() {
        return f64::NAN;
    }
    
    // Try parsing as a number first (timestamp)
    if let Ok(n) = s.parse::<f64>() {
        return n;
    }
    
    // Try ISO 8601 format: YYYY-MM-DDTHH:mm:ss.sssZ or similar
    // This is a simplified parser for common cases
    if let Some(ms) = parse_iso8601(s) {
        return ms;
    }
    
    // Try RFC 2822 / common format: "Mon, 25 Dec 2023 12:34:56 GMT"
    if let Some(ms) = parse_rfc2822(s) {
        return ms;
    }
    
    f64::NAN
}

/// Parse ISO 8601 date string (simplified)
fn parse_iso8601(s: &str) -> Option<f64> {
    // Format: YYYY-MM-DDTHH:mm:ss.sssZ or YYYY-MM-DD or YYYY-MM
    let s = s.trim();
    
    // Split date and time parts
    let (date_part, time_part) = if let Some(idx) = s.find('T') {
        (&s[..idx], &s[idx+1..])
    } else {
        (s, "")
    };
    
    // Parse date: YYYY-MM-DD
    let date_parts: Vec<&str> = date_part.split('-').collect();
    if date_parts.len() < 3 {
        return None;
    }
    
    let year = date_parts[0].parse::<i64>().ok()?;
    let month = date_parts[1].parse::<i64>().ok()?; // 1-12
    let day = date_parts[2].parse::<i64>().ok()?; // 1-31
    
    // Default time values
    let mut hours = 0;
    let mut minutes = 0;
    let mut seconds = 0;
    let mut milliseconds = 0;
    let mut is_utc = false;
    
    if !time_part.is_empty() {
        // Check for Z suffix
        let time_part = if time_part.ends_with('Z') {
            is_utc = true;
            &time_part[..time_part.len()-1]
        } else {
            time_part
        };
        
        // Parse time: HH:mm:ss.sss
        let time_parts: Vec<&str> = time_part.split(':').collect();
        if time_parts.len() >= 2 {
            hours = time_parts[0].parse::<i64>().ok()?;
            minutes = time_parts[1].parse::<i64>().ok()?;
            
            if time_parts.len() >= 3 {
                let sec_parts: Vec<&str> = time_parts[2].split('.').collect();
                seconds = sec_parts[0].parse::<i64>().ok()?;
                if sec_parts.len() >= 2 {
                    // Parse milliseconds (pad/truncate to 3 digits)
                    let ms_str = sec_parts[1];
                    let ms_val = if ms_str.len() >= 3 {
                        &ms_str[..3]
                    } else {
                        ms_str
                    };
                    milliseconds = ms_val.parse::<i64>().ok()?;
                    // Adjust for precision
                    if ms_str.len() == 1 { milliseconds *= 100; }
                    else if ms_str.len() == 2 { milliseconds *= 10; }
                    else if ms_str.len() > 3 {
                        // Already handled by truncation
                    }
                }
            }
        }
        
        // Handle timezone offset like +HH:mm or -HH:mm
        if !is_utc {
            // Simplified: ignore timezone offset for now, treat as local
        }
    }
    
    // Convert to UTC milliseconds
    let ms = if is_utc {
        utc_date_to_ms(year as f64, (month - 1) as f64, day as f64, hours as f64, minutes as f64, seconds as f64, milliseconds as f64)
    } else {
        // For local time, we'll treat as UTC for simplicity (no timezone support)
        local_date_to_ms(year as f64, (month - 1) as f64, day as f64, hours as f64, minutes as f64, seconds as f64, milliseconds as f64)
    };
    
    Some(ms)
}

/// Parse RFC 2822 date string (simplified)
fn parse_rfc2822(s: &str) -> Option<f64> {
    // Format: "Mon, 25 Dec 2023 12:34:56 GMT"
    // This is a very simplified parser
    let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let parts: Vec<&str> = s.split_whitespace().collect();
    if parts.len() < 5 {
        return None;
    }
    
    // Skip day of week (parts[0])
    let day = parts[1].trim_end_matches(',').parse::<i64>().ok()?;
    let month_str = parts[2];
    let year = parts[3].parse::<i64>().ok()?;
    let time_parts: Vec<&str> = parts[4].split(':').collect();
    if time_parts.len() < 3 {
        return None;
    }
    let hours = time_parts[0].parse::<i64>().ok()?;
    let minutes = time_parts[1].parse::<i64>().ok()?;
    let seconds = time_parts[2].parse::<i64>().ok()?;
    
    let month = months.iter().position(|&m| m == month_str)? as i64;
    
    // Assume UTC for RFC 2822
    Some(utc_date_to_ms(year as f64, month as f64, day as f64, hours as f64, minutes as f64, seconds as f64, 0.0))
}

/// Convert UTC date components to milliseconds since epoch
fn utc_date_to_ms(year: f64, month: f64, day: f64, hours: f64, minutes: f64, seconds: f64, ms: f64) -> f64 {
    // Use a simple day-count algorithm (days since 1970-01-01)
    let y = year as i64;
    let m = month as i64; // 0-11
    let d = day as i64; // 1-31
    
    // Adjust for month/year overflow
    let (y, m) = if m < 0 || m > 11 {
        let years = m.div_euclid(12);
        let months = m.rem_euclid(12);
        (y + years, months)
    } else {
        (y, m)
    };
    
    // Days since epoch (1970-01-01)
    let days = days_from_civil(y, m + 1, d) - days_from_civil(1970, 1, 1);
    
    let total_ms = days as f64 * 86400000.0
        + hours * 3600000.0
        + minutes * 60000.0
        + seconds * 1000.0
        + ms;
    
    total_ms
}

/// Convert local date components to milliseconds since epoch
// For simplicity, we treat local time as UTC (no timezone support)
fn local_date_to_ms(year: f64, month: f64, day: f64, hours: f64, minutes: f64, seconds: f64, ms: f64) -> f64 {
    utc_date_to_ms(year, month, day, hours, minutes, seconds, ms)
}

/// Days since civil 1970-01-01 (from Howard Hinnant's algorithm)
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    // Returns number of days since civil 1970-01-01. Negative for dates before.
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;      // [0, 399]
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;  // [0, 365]
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;         // [0, 146096]
    era * 146097 + doe - 719468
}

/// Convert milliseconds since epoch to civil date (UTC)
fn ms_to_civil_utc(ms: f64) -> (i64, i64, i64, i64, i64, i64, i64) {
    // Returns (year, month[1-12], day, hours, minutes, seconds, milliseconds)
    let days = (ms / 86400000.0).floor() as i64;
    let ms_of_day = (ms - days as f64 * 86400000.0) as i64;
    
    let (y, m, d) = civil_from_days(days + days_from_civil(1970, 1, 1));
    
    let hours = ms_of_day / 3600000;
    let minutes = (ms_of_day % 3600000) / 60000;
    let seconds = (ms_of_day % 60000) / 1000;
    let milliseconds = ms_of_day % 1000;
    
    (y, m, d, hours, minutes, seconds, milliseconds)
}

/// Convert days since epoch to civil date
fn civil_from_days(mut z: i64) -> (i64, i64, i64) {
    // Howard Hinnant's algorithm
    z += 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;          // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;  // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;        // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = mp + if mp < 10 { 3 } else { -9 }; // [1, 12]
    (y + if m <= 2 { 1 } else { 0 }, m, d)
}

/// Convert ms to ISO 8601 string (UTC)
fn ms_to_iso_string(ms: f64) -> String {
    let (y, m, d, h, min, s, ms_part) = ms_to_civil_utc(ms);
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z", y, m, d, h, min, s, ms_part)
}

/// Convert ms to UTC string (simplified)
fn ms_to_utc_string(ms: f64) -> String {
    let (y, m, d, h, min, s, _) = ms_to_civil_utc(ms);
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let day_of_week = (days_from_civil(y, m, d) + 4) % 7; // 1970-01-01 was Thursday
    format!("{}, {:02} {} {:04} {:02}:{:02}:{:02} GMT", DAYS[day_of_week as usize], d, MONTHS[(m-1) as usize], y, h, min, s)
}

/// Convert ms to local date string (simplified - same as UTC)
fn date_to_string(ms: f64) -> String {
    ms_to_utc_string(ms)
}

// UTC getters
fn ms_to_utc_year(ms: f64) -> f64 { ms_to_civil_utc(ms).0 as f64 }
fn ms_to_utc_month(ms: f64) -> f64 { (ms_to_civil_utc(ms).1 - 1) as f64 } // 0-11
fn ms_to_utc_date(ms: f64) -> f64 { ms_to_civil_utc(ms).2 as f64 }
fn ms_to_utc_day(ms: f64) -> f64 { (days_from_civil(ms_to_civil_utc(ms).0, ms_to_civil_utc(ms).1, ms_to_civil_utc(ms).2) + 4).rem_euclid(7) as f64 }
fn ms_to_utc_hours(ms: f64) -> f64 { ms_to_civil_utc(ms).3 as f64 }
fn ms_to_utc_minutes(ms: f64) -> f64 { ms_to_civil_utc(ms).4 as f64 }
fn ms_to_utc_seconds(ms: f64) -> f64 { ms_to_civil_utc(ms).5 as f64 }
fn ms_to_utc_milliseconds(ms: f64) -> f64 { ms_to_civil_utc(ms).6 as f64 }

// Local getters (same as UTC for now - no timezone support)
fn ms_to_local_year(ms: f64) -> f64 { ms_to_utc_year(ms) }
fn ms_to_local_month(ms: f64) -> f64 { ms_to_utc_month(ms) }
fn ms_to_local_date(ms: f64) -> f64 { ms_to_utc_date(ms) }
fn ms_to_local_day(ms: f64) -> f64 { ms_to_utc_day(ms) }
fn ms_to_local_hours(ms: f64) -> f64 { ms_to_utc_hours(ms) }
fn ms_to_local_minutes(ms: f64) -> f64 { ms_to_utc_minutes(ms) }
fn ms_to_local_seconds(ms: f64) -> f64 { ms_to_utc_seconds(ms) }
fn ms_to_local_milliseconds(ms: f64) -> f64 { ms_to_utc_milliseconds(ms) }

/// Recursively flatten an array up to `depth` levels into `out`.
fn flat_helper(items: &[Value], depth: usize, out: &mut Vec<Value>) {
    for v in items {
        if depth > 0 {
            if let Value::Object(o) = v {
                let o = o.borrow();
                if o.is_array {
                    flat_helper(&o.elements, depth - 1, out);
                    continue;
                }
            }
        }
        out.push(v.clone());
    }
}

/// Deep-clone a value for structuredClone (handles plain objects, arrays,
/// primitives, and promises by returning the same promise).
fn structured_clone_value(_it: &mut crate::runtime::Interpreter, v: &Value) -> Value {
    match v {
        Value::Undefined | Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => v.clone(),
        Value::Object(o) => {
            let o = o.borrow();
            if o.is_array {
                let mut out = Vec::new();
                for el in &o.elements {
                    out.push(structured_clone_value_dummy(el));
                }
                Value::array(out)
            } else {
                let mut obj = Value::object();
                if let Value::Object(o2) = &obj {
                    let mut o2 = o2.borrow_mut();
                    for (k, val) in o.ordered() {
                        o2.set(&k, structured_clone_value_dummy(&val));
                    }
                }
                obj
            }
        }
        Value::Function(_) | Value::Promise(_) => v.clone(),
    }
}

/// Shallow clone helper for structuredClone (primitives and known types only).
fn structured_clone_value_dummy(v: &Value) -> Value {
    match v {
        Value::Undefined | Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => v.clone(),
        Value::Object(o) => {
            let o = o.borrow();
            if o.is_array {
                let mut out = Vec::new();
                for el in &o.elements {
                    out.push(structured_clone_value_dummy(el));
                }
                Value::array(out)
            } else {
                let mut obj = Value::object();
                if let Value::Object(o2) = &obj {
                    let mut o2 = o2.borrow_mut();
                    for (k, val) in o.ordered() {
                        o2.set(&k, structured_clone_value_dummy(&val));
                    }
                }
                obj
            }
        }
        _ => v.clone(),
    }
}

/// Simple xorshift-based pseudo-random numbers for crypto.randomUUID.
thread_local! {
    static UUID_COUNTER: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn uuid_random_u64() -> u64 {
    UUID_COUNTER.with(|c| {
        let mut n = c.get().wrapping_add(0x9E3779B97F4A7C15);
        n ^= n >> 30;
        n = n.wrapping_mul(0xBF58476D1CE4E5B9);
        n ^= n >> 27;
        n = n.wrapping_mul(0x94D049BB133111EB);
        n ^= n >> 31;
        c.set(n);
        n
    })
}


/// Queue `record` on every registered MutationObserver whose `observe()`
/// options accept it, and mark those observers as needing a (batched) callback.
pub fn notify_mutation(record: Value) {
    let rtype = record_type(&record);
    let rec_target = record_target(&record);
    let attr_name = record_attr_name(&record);
    let ancestors = record_ancestors(&record);

    let obs: Vec<Value> = MUTATION_OBSERVERS.with(|m| m.borrow().clone());
    for o in obs {
        let Value::Object(obj) = &o else { continue };

        // Find the `observe()` entry that matches this record.
        let matched = {
            let borrowed = obj.borrow();
            let Some(Value::Object(observed)) = borrowed.get("_observed") else {
                continue;
            };
            let entries = observed.borrow().elements.clone();
            entries.into_iter().find(|e| entry_accepts(e, &rtype, &rec_target, &attr_name, &ancestors))
        };
        let Some(entry) = matched else { continue };

        let cb = obj.borrow().get("_cb").cloned().unwrap_or(Value::Undefined);
        if matches!(cb, Value::Undefined) {
            continue;
        }

        // `oldValue` is only populated for observers that asked for it.
        let wants_old = match rtype.as_str() {
            "attributes" => entry_flag(&entry, "attributeOldValue"),
            "characterData" => entry_flag(&entry, "characterDataOldValue"),
            _ => false,
        };
        let queued = record_for_observer(&record, wants_old);

        if let Some(Value::Object(r)) = obj.borrow().get("_records").cloned() {
            r.borrow_mut().elements.push(queued);
        }

        let ptr = Rc::as_ptr(obj) as usize;
        PENDING_MUTATION_OBSERVERS.with(|p| {
            let mut p = p.borrow_mut();
            let queued_already = p
                .iter()
                .any(|o| matches!(o, Value::Object(x) if Rc::as_ptr(x) as usize == ptr));
            if !queued_already {
                p.push(o.clone());
            }
        });
    }
}

/// `"childList" | "attributes" | "characterData"` for a record.
fn record_type(record: &Value) -> String {
    record
        .as_object()
        .borrow()
        .get("type")
        .map(|v| v.to_string())
        .unwrap_or_default()
}

/// The record's target node, if it carries one.
fn record_target(record: &Value) -> Option<Rc<std::cell::RefCell<crate::value::Object>>> {
    match record.as_object().borrow().get("target").cloned() {
        Some(Value::Object(o)) => Some(o),
        _ => None,
    }
}

fn record_attr_name(record: &Value) -> String {
    record
        .as_object()
        .borrow()
        .get("attributeName")
        .and_then(|v| match v {
            Value::Null => None,
            other => Some(other.to_string()),
        })
        .unwrap_or_default()
}

/// Ancestor node ids of the record's target (nearest first).
fn record_ancestors(record: &Value) -> Vec<String> {
    match record.as_object().borrow().get("ancestors").cloned() {
        Some(Value::Object(anc)) if anc.borrow().is_array => {
            anc.borrow().elements.iter().map(|x| x.to_string()).collect()
        }
        _ => Vec::new(),
    }
}

fn entry_flag(entry: &Value, key: &str) -> bool {
    match entry {
        Value::Object(o) => o.borrow().get(key).map(|v| v.is_truthy()).unwrap_or(false),
        _ => false,
    }
}

/// `(nodeId, docKey)` identity of a wrapped DOM node.
fn node_identity(o: &Rc<std::cell::RefCell<crate::value::Object>>) -> Option<(String, String)> {
    let b = o.borrow();
    let id = b.get("__nodeId")?.to_string();
    let doc = b.get("__docKey").map(|v| v.to_string()).unwrap_or_default();
    Some((id, doc))
}

fn same_node(a: &Rc<std::cell::RefCell<crate::value::Object>>, b: &Rc<std::cell::RefCell<crate::value::Object>>) -> bool {
    match (node_identity(a), node_identity(b)) {
        (Some(x), Some(y)) => x == y,
        _ => Rc::as_ptr(a) == Rc::as_ptr(b),
    }
}

/// Does a single `observe()` entry accept this record?
fn entry_accepts(
    entry: &Value,
    rtype: &str,
    rec_target: &Option<Rc<std::cell::RefCell<crate::value::Object>>>,
    attr_name: &str,
    ancestors: &[String],
) -> bool {
    let Value::Object(e) = entry else { return false };
    let e = e.borrow();

    // Record type must be enabled.
    let enabled = match rtype {
        "childList" => e.get("childList").map(|v| v.is_truthy()).unwrap_or(false),
        "attributes" => e.get("attributes").map(|v| v.is_truthy()).unwrap_or(false),
        "characterData" => e.get("characterData").map(|v| v.is_truthy()).unwrap_or(false),
        _ => false,
    };
    if !enabled {
        return false;
    }

    // Target must be the observed node, or a descendant of it when subtree.
    let Some(Value::Object(target)) = e.get("target").cloned() else {
        return false;
    };
    let Some(rec_target) = rec_target.clone() else { return false };
    if !same_node(&target, &rec_target) {
        if !e.get("subtree").map(|v| v.is_truthy()).unwrap_or(false) {
            return false;
        }
        let Some(target_id) = target.borrow().get("__nodeId").map(|v| v.to_string()) else {
            return false;
        };
        if !ancestors.iter().any(|a| *a == target_id) {
            return false;
        }
    }

    // `attributeFilter` narrows which attribute names are reported.
    if rtype == "attributes" {
        if let Some(Value::Object(filter)) = e.get("attributeFilter").cloned() {
            if filter.borrow().is_array && !filter.borrow().elements.is_empty() {
                let matched = filter
                    .borrow()
                    .elements
                    .iter()
                    .any(|x| x.to_string() == attr_name);
                if !matched {
                    return false;
                }
            }
        }
    }

    true
}

/// Copy `record` for one observer, blanking `oldValue` unless it was requested.
fn record_for_observer(record: &Value, wants_old: bool) -> Value {
    let Value::Object(src) = record else { return record.clone() };
    let out = Value::object();
    {
        let s = src.borrow();
        let mut d = out.as_object().borrow_mut();
        for (k, v) in s.ordered() {
            d.set(&k, v);
        }
        if !wants_old {
            d.set("oldValue", Value::Null);
        }
    }
    out
}

/// Drain the observers queued for a callback and return them.
pub fn take_pending_mutation_callbacks() -> Vec<Value> {
    PENDING_MUTATION_OBSERVERS.with(|p| p.borrow_mut().drain(..).collect())
}

/// Drain an observer's queued records into a fresh array (leaving it empty).
pub fn take_observer_records(obs: &Value) -> Vec<Value> {
    if let Value::Object(obj) = obs {
        if let Some(Value::Object(r)) = obj.borrow().get("_records").cloned() {
            return r.borrow_mut().elements.drain(..).collect();
        }
    }
    Vec::new()
}


/// Turn a Rust `Error` into a throwable JS error value (`e.name`, `e.message`).
fn error_as_value(e: &Error) -> Value {
    let (name, message) = match e.message.split_once(':') {
        Some((n, rest)) if matches!(n, "TypeError" | "RangeError" | "ReferenceError" | "SyntaxError" | "EvalError" | "URIError") => {
            (n.to_string(), rest.trim().to_string())
        }
        _ => ("Error".to_string(), e.message.clone()),
    };
    let o = Value::object();
    o.as_object().borrow_mut().set("name", Value::string(name));
    o.as_object().borrow_mut().set("message", Value::string(message));
    o.as_object().borrow_mut().set("class", Value::string("Error"));
    o
}

/// Percent-encode a string. When `component` is true, all reserved characters
/// are encoded (encodeURIComponent); otherwise only characters that are not
/// valid in a URI are encoded (encodeURI).
fn uri_encode(s: &str, component: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        let keep = b.is_ascii_alphanumeric()
            || matches!(b, b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')')
            || (!component && matches!(b, b';' | b',' | b'/' | b'?' | b':' | b'@' | b'&' | b'=' | b'+' | b'$' | b'#'));
        if keep {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// Percent-decode a string. When `component` is true, '+' is decoded to space.
fn uri_decode(s: &str, component: bool) -> String {
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                let hex = std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(v) => { out.push(v); i += 3; }
                    Err(_) => { out.push(b[i]); i += 1; }
                }
            }
            b'+' if component => { out.push(b' '); i += 1; }
            c => { out.push(c); i += 1; }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

const B64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn b64_encode(data: &[u8]) -> String {
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(B64[(n >> 18 & 63) as usize] as char);
        out.push(B64[(n >> 12 & 63) as usize] as char);
        out.push(if chunk.len() > 1 { B64[(n >> 6 & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { B64[(n & 63) as usize] as char } else { '=' });
    }
    out
}

fn b64_decode(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = 0u32;
    let mut bits = 0;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => continue,
        } as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 { bits -= 8; out.push((buf >> bits) as u8); }
    }
    out
}
