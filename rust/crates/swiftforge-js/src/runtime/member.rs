//! Property get/set (member access).
//!
//! Split out of runtime.rs. `Interpreter` methods; `pub(crate)` so sibling
//! submodules and the parent can call them. Access the parent's private free
//! helpers, thread_locals, and `Interpreter` fields via `use crate::runtime::*`.

use std::cell::RefCell;
use std::rc::Rc;
use crate::value::*;
use crate::runtime::*;

impl<'a> Interpreter<'a> {

    /// A property read through the interpreter, so a getter runs. Public
    /// because the host-installed WebAssembly layer (`swiftforge-wasm`) reads a
    /// descriptor's fields the way page code does.
    pub fn get_member(&mut self, o: &Value, key: &str) -> Result<Value> {
        self.profile.member_gets += 1;
        // Proxy: the `get` trap decides; with no trap, forward to the target.
        if let Some((target, handler)) = crate::runtime::proxy::proxy_of(o) {
            if let Some(trap) = self.proxy_trap(&handler, "get")? {
                return self.invoke(
                    Value::Undefined,
                    trap,
                    vec![target, Value::string(key), o.clone()],
                );
            }
            return self.get_member(&target, key);
        }
        // Lenient: undefined/null .call/.apply -> no-op (framework bundles call
        // .call on a temporarily-undefined superclass during circular init).
        if matches!(o, Value::Undefined | Value::Null) && (key == "call" || key == "apply" || key == "remove") {
            return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, _a| Ok(Value::Undefined))))));
        }
        // Host objects first: `None` means "not found, keep looking" (e.g. on
        // the prototype chain), and an explicit null is a value — a cross-origin
        // frame's `contentDocument` is null, so `x === null` must hold.        // Host objects first: `None` means "not found, keep looking" (e.g. on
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
                    let obj = obj.clone();
                    return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                        move |it, _this, args| {
                            // `RegExp.prototype.exec`/`test` run ToString on the
                            // argument. A `String` object answers its boxed
                            // primitive, not `[object Object]`: d3-format passes
                            // a boxed specifier and the regex must still match.
                            let s = match args.first() {
                                Some(v) => it.to_primitive(v, true)?.to_string(),
                                None => String::new(),
                            };
                            Ok(crate::runtime::strings::regex_exec(
                                &obj, &src, &flags, &s, is_test,
                            ))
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
            if let Some(v) = fn_prop(f, key) { return Ok(v); }
            // `Object.prototype.hasOwnProperty` on a function: a class asks
            // `this.hasOwnProperty("finalized")` about its own statics, which
            // live in the function table, not in an object.
            if key == "hasOwnProperty" {
                let f = f.clone();
                return Ok(Value::Function(crate::runtime::gc::function(Function::Native(
                    Box::new(move |_it, _t, a| {
                        let k = a.first().map(|v| v.to_string()).unwrap_or_default();
                        let own = fn_prop(&f, &k).is_some()
                            || fn_getter(&f, &k).is_some()
                            || matches!(k.as_str(), "length" | "name")
                            || (k == "prototype"
                                && crate::runtime::proto::fn_proto_get(
                                    &Value::Function(f.clone()),
                                )
                                .is_some());
                        Ok(Value::Bool(own))
                    }),
                ))));
            }
            // Statics inherited from the parent class
            // (`Object.setPrototypeOf(Child, Parent)`), as in a browser. The
            // walk is bounded so a broken link can never hang a lookup.
            let mut parent = fn_static_parent(f);
            for _ in 0..100 {
                let Value::Function(p) = parent.clone().unwrap_or(Value::Undefined) else {
                    break;
                };
                if let Some(g) = fn_getter(&p, key) {
                    return self.invoke_getter(o.clone(), g, key);
                }
                if let Some(v) = fn_prop(&p, key) {
                    return Ok(v);
                }
                parent = fn_static_parent(&p);
            }
            // Function.prototype.toString (native functions have no source text).
            if key == "toString" {
                return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                    move |_i, _t, _a| Ok(Value::string("function () { [native code] }")),
                )))));
            }
        }
        match o {
            Value::Bool(b) => {
                let bv = *b;
                if key == "toString" {
                    return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                        move |_i, _t, _a| Ok(Value::string(if bv { "true" } else { "false" })),
                    )))));
                }
                if key == "valueOf" {
                    return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                        move |_i, _t, _a| Ok(Value::Bool(bv)),
                    )))));
                }
                return Ok(Value::Undefined);
            }
            Value::Number(n) => {
                let num = *n;
                match key {
                    "valueOf" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |_i, _t, _a| Ok(Value::Number(num)),
                        )))));
                    }
                    "toString" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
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
                    "toExponential" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |_i, _t, a| {
                                if num.is_nan() {
                                    return Ok(Value::string("NaN".to_string()));
                                }
                                if num.is_infinite() {
                                    let s = if num > 0.0 { "Infinity" } else { "-Infinity" };
                                    return Ok(Value::string(s.to_string()));
                                }
                                let s = match a.first() {
                                    Some(v) => {
                                        let d = (v.to_number() as usize).min(20);
                                        format!("{:.*e}", d, num)
                                    }
                                    None => format!("{:e}", num),
                                };
                                // Rust prints `1.588e3`; JS prints `1.588e+3`.
                                let s = match s.split_once('e') {
                                    Some((m, e)) if !e.starts_with('-') && !e.starts_with('+') => {
                                        format!("{}e+{}", m, e)
                                    }
                                    _ => s,
                                };
                                Ok(Value::string(s))
                            },
                        )))));
                    }
                    "toFixed" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |_i, _t, a| {
                                let digits = a.first().map(|v| v.to_number() as usize).unwrap_or(0).min(10);
                                Ok(Value::string(format!("{:.1$}", num, digits)))
                            },
                        )))));
                    }
                    "toPrecision" => {
                        return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                            move |_i, _t, a| {
                                let digits = a.first().map(|v| v.to_number() as usize).unwrap_or(6).max(1);
                                Ok(Value::string(format!("{:.1$}", num, digits.saturating_sub(1))))
                            },
                        )))));
                    }
                    _ => return Ok(Value::Undefined),
                }
            }
            Value::BigInt(big) => {
                let big = big.clone();
                match key {
                    "valueOf" => Ok(Value::Function(crate::runtime::gc::function(
                        Function::Native(Box::new(move |_i, _t, _a| {
                            Ok(Value::BigInt(big.clone()))
                        })),
                    ))),
                    // `toString(radix)`: the digits of the value in that radix,
                    // decimal when none is asked for.
                    "toString" | "toLocaleString" => {
                        Ok(Value::Function(crate::runtime::gc::function(Function::Native(
                            Box::new(move |_i, _t, a| {
                                let radix = a.first().map(|v| v.to_number()).unwrap_or(10.0);
                                if !(2.0..=36.0).contains(&radix) || radix.fract() != 0.0 {
                                    return Err(crate::error::Error::new(
                                        "RangeError: toString() radix must be between 2 and 36",
                                    ));
                                }
                                Ok(Value::string(
                                    big.to_string_radix(radix as u32)
                                        .unwrap_or_else(|| String::from("0")),
                                ))
                            }),
                        ))))
                    }
                    _ => Ok(Value::Undefined),
                }
            }
            Value::String(_) => {
                // The wrapper cache is consulted first: a method read in a loop
                // (`s.slice(1, 3)` over the same string) then neither builds the
                // bound implementation nor hashes a key.
                if let Some(cached) = cached_wrapper(o, key) {
                    return Ok(cached);
                }
                let v = self.member_string(o, key)?;
                Ok(self.rebind_receiver_method(v, o, key))
            }
            Value::Promise(p) => self.promise_member(p, key),
            Value::Symbol(id, desc) => {
                let id = *id;
                let desc = desc.clone();
                match key {
                    "description" => Ok(desc.map(Value::String).unwrap_or(Value::Undefined)),
                    "toString" => Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, _t, _a| {
                        Ok(Value::string(format!("Symbol({})", desc.as_deref().unwrap_or(""))))
                    }))))),
                    "valueOf" => Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, _t, _a| {
                        Ok(Value::Symbol(id, desc.clone()))
                    }))))),
                    _ => Ok(Value::Undefined),
                }
            }
            Value::Function(_) => self.member_function(o, key),
            Value::Object(_) => {
                let v = self.member_object(o, key)?;
                Ok(self.rebind_receiver_method(v, o, key))
            }
            _ => Ok(Value::Undefined),
        }
    }

    /// Serve a builtin method so it honours the receiver it is *called* with.
    ///
    /// Only the string family is bound this way: `'  x  '.trim` closes over the
    /// string it was read from, while `String.prototype.trim.call(s)` and a
    /// stored `var trim = ''.trim; trim.call(s)` must operate on `s`. Arrays do
    /// not need this: `Array.prototype` methods are generic functions of
    /// `this` (see `objects::proto_array_method`), the same value on every
    /// receiver, so `[].push === Array.prototype.push` and extracting one is
    /// safe — which is exactly what jQuery does (`var push = arr.push`).
    ///
    /// The wrapper re-dispatches on the call-time receiver. When that receiver
    /// *is* the one the method was read from, the closed-over implementation
    /// runs directly, so the common path costs one branch. Wrappers are cached
    /// per `(receiver, method)` — a Weak entry, so a cached wrapper never keeps
    /// a receiver alive — which gives method identity (`s.slice === s.slice`)
    /// and keeps repeated reads allocation-free.
    fn rebind_receiver_method(&mut self, method: Value, owner: &Value, key: &str) -> Value {
        if !matches!(owner, Value::String(_)) || !matches!(method, Value::Function(_)) {
            return method;
        }
        if let Some(cached) = cached_wrapper(owner, key) {
            return cached;
        }
        let owner = owner.clone();
        let name = key.to_string();
        let bound_owner = owner.clone();
        let bound_name = name.clone();
        let wrapper = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
            move |it, this, args| {
                if same_receiver(&this, &bound_owner) {
                    return it.invoke(this, method.clone(), args);
                }
                let Some(key) = receiver_key(&this) else {
                    // A receiver that is neither an object nor a string has no
                    // builtin method of this family: keep the closed-over
                    // implementation.
                    return it.invoke(this, method.clone(), args);
                };
                // Re-dispatching on a receiver already re-dispatching this
                // method higher up the stack: the value it resolves to is this
                // same wrapper (a stored `var trim = ''.trim`, re-read through
                // the receiver), so run the implementation instead of
                // recursing forever.
                let active = REBIND_ACTIVE.with(|s| {
                    s.borrow()
                        .iter()
                        .any(|(k, n)| k == &key && n.as_ref() == bound_name)
                });
                if active {
                    return it.invoke(this, method.clone(), args);
                }
                if REBIND_ACTIVE.with(|s| s.borrow().len()) > 256 {
                    return Err(Error::new(format!(
                        "RangeError: receiver re-dispatch recursion ({bound_name})"
                    )));
                }
                REBIND_ACTIVE.with(|s| {
                    s.borrow_mut()
                        .push((key, bound_name.clone().into_boxed_str()))
                });
                let _guard = RebindGuard(true);
                let rebuilt = it.get_member(&this, &bound_name)?;
                if matches!(rebuilt, Value::Function(_)) {
                    it.invoke(this, rebuilt, args)
                } else {
                    it.invoke(Value::Undefined, method.clone(), args)
                }
            },
        ))));
        cache_wrapper(&owner, &name, &wrapper);
        wrapper
    }
}

/// A receiver's identity for the wrapper cache and the re-dispatch guard.
///
/// Objects are their allocation address (a wrapper holds the receiver alive, so
/// the address cannot be recycled while an entry is live); strings are
/// primitives, so their *content* is the identity — a length alone made two
/// different strings of the same length look like one receiver.
#[derive(Clone, PartialEq, Eq, Hash)]
enum ReceiverKey {
    Object(usize),
    String(Rc<str>),
}

fn receiver_key(v: &Value) -> Option<ReceiverKey> {
    match v {
        Value::Object(o) => Some(ReceiverKey::Object(Rc::as_ptr(o) as *const () as usize)),
        Value::String(s) => Some(ReceiverKey::String(s.clone())),
        _ => None,
    }
}

thread_local! {
    /// Re-dispatch wrappers by receiver and method. `Weak`, and pruned on
    /// insertion, so the cache never keeps a receiver or its method alive.
    static WRAPPERS: std::cell::RefCell<
        std::collections::HashMap<ReceiverKey, Vec<(Box<str>, std::rc::Weak<Function>)>>,
    > = std::cell::RefCell::new(std::collections::HashMap::new());
    /// The `(receiver, method)` pairs a re-dispatch is currently running for,
    /// innermost last. Bounds the re-dispatch to a catchable error instead of
    /// an unbounded recursion.
    static REBIND_ACTIVE: std::cell::RefCell<Vec<(ReceiverKey, Box<str>)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// The most recently cached `(receiver, method, wrapper)`.
    static LAST_WRAPPER: std::cell::RefCell<
        Option<(ReceiverKey, Box<str>, std::rc::Weak<Function>)>,
    > = const { std::cell::RefCell::new(None) };
}

/// Bound on cached wrappers; dead entries are pruned before the cache refuses
/// to grow, and a live wrapper is never evicted (identity stays stable).
const WRAPPER_CACHE_LIMIT: usize = 512;

/// Longest string whose method wrappers are cached. A string's cache key is
/// its content, so consulting the cache hashes and compares the whole string:
/// noise on a short one, O(n) per member read on a bundle or a CSV file —
/// which turns a parse loop over such a string into O(n²). A long string still
/// gets a working wrapper; it is just built per read instead of cached.
const WRAPPER_CACHE_MAX_STRING: usize = 256;

/// Pops the guard entry however the re-dispatch ends, including an error.
struct RebindGuard(bool);

impl Drop for RebindGuard {
    fn drop(&mut self) {
        if self.0 {
            REBIND_ACTIVE.with(|s| {
                s.borrow_mut().pop();
            });
        }
    }
}

fn cached_wrapper(owner: &Value, name: &str) -> Option<Value> {
    if let Value::String(s) = owner {
        if s.len() > WRAPPER_CACHE_MAX_STRING {
            return None;
        }
    }
    let key = receiver_key(owner)?;
    // Monomorphic last hit: the usual case is the same string and method over
    // and over, which then costs a content compare instead of a map lookup.
    let hit = LAST_WRAPPER.with(|last| {
        let last = last.borrow();
        match &*last {
            Some((k, n, w)) if k == &key && &**n == name => w.upgrade(),
            _ => None,
        }
    });
    if let Some(rc) = hit {
        return Some(Value::Function(rc));
    }
    WRAPPERS.with(|c| {
        let mut map = c.borrow_mut();
        let entries = map.get_mut(&key)?;
        let pos = entries.iter().position(|(n, _)| &**n == name)?;
        if let Some(rc) = entries[pos].1.upgrade() {
            return Some(Value::Function(rc));
        }
        entries.remove(pos);
        if entries.is_empty() {
            map.remove(&key);
        }
        None
    })
}

fn cache_wrapper(owner: &Value, name: &str, wrapper: &Value) {
    if let Value::String(s) = owner {
        if s.len() > WRAPPER_CACHE_MAX_STRING {
            return;
        }
    }
    let (Some(key), Value::Function(rc)) = (receiver_key(owner), wrapper) else {
        return;
    };
    WRAPPERS.with(|c| {
        let mut map = c.borrow_mut();
        let live = |m: &std::collections::HashMap<
            ReceiverKey,
            Vec<(Box<str>, std::rc::Weak<Function>)>,
        >| m.values().map(Vec::len).sum::<usize>();
        if live(&map) >= WRAPPER_CACHE_LIMIT {
            map.retain(|_, entries| {
                entries.retain(|(_, w)| w.strong_count() > 0);
                !entries.is_empty()
            });
            if live(&map) >= WRAPPER_CACHE_LIMIT {
                return;
            }
        }
        let entry: (Box<str>, std::rc::Weak<Function>) = (name.into(), Rc::downgrade(rc));
        LAST_WRAPPER.with(|last| {
            *last.borrow_mut() = Some((key.clone(), entry.0.clone(), entry.1.clone()));
        });
        map.entry(key).or_default().push(entry);
    });
}

/// Whether two receivers are the same object (or the same string primitive),
/// which is what decides between the closed-over implementation and a
/// re-dispatch.
fn same_receiver(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => Rc::ptr_eq(x, y),
        // A string is a primitive, so equal content is the same receiver — but
        // compare the allocation first: the common case is the very string the
        // method was read from (`text.charCodeAt(i)` in a parse loop), and a
        // content compare of a multi-kilobyte string per access is O(n²).
        (Value::String(x), Value::String(y)) => Rc::ptr_eq(x, y) || x == y,
        _ => false,
    }
}

pub(crate) mod array_methods;
mod string;
mod function;
mod object;
mod set;

