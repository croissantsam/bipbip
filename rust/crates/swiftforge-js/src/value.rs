//! The runtime value model.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use swiftforge_js_bigint::BigInt;

use crate::ast::{BinaryOp, UnaryOp};
use crate::error::{Error, Result};

/// A property key (string, number-ish, or encoded symbol key).
pub type PropertyKey = String;

/// A multiply-rotate hasher (the one rustc uses). Object property maps are
/// looked up millions of times while a page's scripts run; SipHash over short
/// property names was a measurable part of that.
#[derive(Default)]
pub struct FxHasher {
    hash: u64,
}

impl std::hash::Hasher for FxHasher {
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.hash = (self.hash.rotate_left(5) ^ *b as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }
    fn finish(&self) -> u64 {
        self.hash
    }
}

/// Property storage: `HashMap` with the cheap hasher above.
pub type PropMap = std::collections::HashMap<
    PropertyKey,
    Value,
    std::hash::BuildHasherDefault<FxHasher>,
>;

/// Internal prefix used to store Symbol-keyed properties in `Object` maps
/// without colliding with string property names.
pub const SYMBOL_KEY_PREFIX: &str = "\u{0}sym:";

/// Parse the symbol id from an encoded symbol property key, if it is one.
pub fn symbol_key_id(k: &str) -> Option<u64> {
    k.strip_prefix(SYMBOL_KEY_PREFIX)
        .and_then(|rest| rest.parse::<u64>().ok())
}

/// A JavaScript value.
#[derive(Clone)]
pub enum Value {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    /// A `BigInt`: an integer of any size, shared so a copy is a refcount bump.
    BigInt(Rc<BigInt>),
    String(Rc<str>),
    Symbol(u64, Option<Rc<str>>),
    Object(Rc<RefCell<Object>>),
    /// A function object (native or user-defined).
    Function(Rc<Function>),
    /// A promise.
    Promise(Rc<RefCell<Promise>>),
}

/// Promise state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PromiseState {
    Pending,
    Fulfilled,
    Rejected,
}

/// A promise with settle state and reaction lists.
pub struct Promise {
    pub state: PromiseState,
    pub value: Value,
    /// Reactions: (on_fulfilled, on_rejected, chained_promise).
    pub reactions: Vec<(Value, Value, Option<Value>)>,
    /// Own properties attached to the promise object (e.g. React 19 `status`/`value`/`reason`).
    pub props: PropMap,
    /// The rejection already reached the host as an uncaught error. A promise
    /// reported once is not reported again, and one that gains a handler
    /// before the queue drains is never reported at all.
    pub reported: bool,
}

impl Promise {
    pub fn pending() -> Self {
        Promise {
            state: PromiseState::Pending,
            value: Value::Undefined,
            reactions: Vec::new(),
            props: PropMap::default(),
            reported: false,
        }
    }
}

/// The bytes behind a `SharedArrayBuffer`.
///
/// A `Mutex` and not a `RefCell`: the same allocation is read by a second
/// interpreter (a worker), and `Atomics` promises each operation is
/// indivisible. The lock is also what makes a plain element read safe while
/// another interpreter writes, which JS leaves unordered but Rust does not
/// allow.
pub struct SharedBuffer {
    pub bytes: std::sync::Mutex<Vec<u8>>,
}

impl SharedBuffer {
    pub fn new(len: usize) -> Self {
        SharedBuffer {
            bytes: std::sync::Mutex::new(vec![0; len]),
        }
    }

    /// Lock the bytes, ignoring poisoning: a panic in one view's operation
    /// must not make the buffer unreadable for every other view.
    pub fn lock(&self) -> std::sync::MutexGuard<'_, Vec<u8>> {
        self.bytes.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// An object with insertion-ordered properties and an optional prototype reference.
pub struct Object {
    pub props: PropMap,
    /// Accessor properties: an own `get` function keyed by property name.
    /// Populated by `Object.defineProperty(obj, k, { get: fn })`.
    pub getters: PropMap,
    /// The `set` half of an accessor, keyed the same way. An assignment to
    /// such a key calls it instead of writing a data property.
    pub setters: PropMap,
    /// Property keys in insertion order (the order `Object.keys` /
    /// `for..in` / `JSON.stringify` must enumerate them in).
    pub order: Vec<PropertyKey>,
    /// Native "class" tag, e.g. "Array", "Object", or a DOM element tag.
    pub class: String,
    /// Prototype (for arrays' length, etc. handled specially).
    pub proto: Option<Value>,
    /// For arrays: dense elements. Holes are Undefined.
    pub elements: Vec<Value>,
    pub is_array: bool,
    /// Set by `Object.freeze`: property writes, element writes and deletes are
    /// then ignored (sloppy mode: no TypeError).
    pub frozen: bool,
    /// Bumped by every property write. The interpreter's inline cache checks it
    /// so a host-side write (`Object::set` from native code) cannot leave a
    /// stale value cached.
    pub version: u64,
    /// Identity assigned at creation, instead of the object's address: the
    /// allocator hands a freed address to the next object, and the inline cache
    /// keyed on it would then serve the dead object's property.
    pub uid: u64,
    /// Optional hook invoked when an own data property is assigned. Used by
    /// host objects such as `CSSStyleDeclaration` to mirror writes into the
    /// real DOM (e.g. `el.style.width = "10px"`).
    pub assign_hook: Option<Rc<dyn Fn(&str, &Value)>>,
    /// `[[PrimitiveValue]]` of a `new Number`/`String`/`Boolean` wrapper: the
    /// primitive it boxes, read by the `valueOf`/`toString` its prototype
    /// carries. `None` for every other object.
    pub boxed: Option<Value>,
    /// `Some((target, handler))` when this object is a `Proxy` wrapper. The
    /// pair belongs to the object, so a member access on an ordinary object
    /// pays one `None` check and no state is keyed by an address the allocator
    /// can hand to the next object.
    pub proxy: Option<(Value, Value)>,
    /// The bytes of a `SharedArrayBuffer` (`class == "SharedArrayBuffer"`) or
    /// of a typed array that views one. Such an object keeps no elements in
    /// `elements`: the shared bytes are the only copy, so every view and every
    /// interpreter that holds the buffer sees one store. `None` for every
    /// ordinary object and every unshared buffer.
    pub shared: Option<std::sync::Arc<SharedBuffer>>,
}

/// The primitive a `new Number`/`String`/`Boolean` wrapper boxes.
#[derive(Clone, Copy)]
pub enum Wrapper {
    Number,
    String,
    Boolean,
}

impl Wrapper {
    pub fn name(self) -> &'static str {
        match self {
            Wrapper::Number => "Number",
            Wrapper::String => "String",
            Wrapper::Boolean => "Boolean",
        }
    }

    pub fn all() -> [Wrapper; 3] {
        [Wrapper::Number, Wrapper::String, Wrapper::Boolean]
    }

    /// Whether `v` is the primitive this kind wraps (the receiver check its
    /// `valueOf`/`toString` must make).
    pub fn holds(self, v: &Value) -> bool {
        matches!(
            (self, v),
            (Wrapper::Number, Value::Number(_))
                | (Wrapper::String, Value::String(_))
                | (Wrapper::Boolean, Value::Bool(_))
        )
    }
}

fn next_uid() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Object {
    pub fn new(class: &str) -> Self {
        Object {
            props: PropMap::default(),
            getters: PropMap::default(),
            setters: PropMap::default(),
            order: Vec::new(),
            class: class.to_string(),
            proto: None,
            elements: Vec::new(),
            is_array: false,
            frozen: false,
            version: 0,
            uid: next_uid(),
            assign_hook: None,
            boxed: None,
            proxy: None,
            shared: None,
        }
    }

    /// Turn this object into a `Proxy` wrapper of `target`: copy the target's
    /// class, array-ness and prototype (so `Array.isArray` and `instanceof`
    /// still answer for it) and record the pair the traps run against.
    pub fn become_proxy(&mut self, target: Value, handler: Value) {
        if let Value::Object(t) = &target {
            let t = t.borrow();
            self.class = t.class.clone();
            self.is_array = t.is_array;
            self.proto = t.proto.clone();
        }
        self.proxy = Some((target, handler));
    }

    pub fn array() -> Self {
        Object {
            props: PropMap::default(),
            getters: PropMap::default(),
            setters: PropMap::default(),
            order: Vec::new(),
            class: "Array".to_string(),
            proto: None,
            elements: Vec::new(),
            is_array: true,
            frozen: false,
            version: 0,
            uid: next_uid(),
            assign_hook: None,
            boxed: None,
            proxy: None,
            shared: None,
        }
    }

    /// The own accessor (setter) function for `key`, if any.
    pub fn get_setter(&self, key: &str) -> Option<&Value> {
        self.setters.get(key)
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.props.get(key)
    }

    /// The own accessor (getter) function for `key`, if any.
    pub fn get_accessor(&self, key: &str) -> Option<&Value> {
        self.getters.get(key)
    }

    pub fn set(&mut self, key: &str, v: Value) {
        if self.frozen {
            return;
        }
        self.version = self.version.wrapping_add(1);
        // A data assignment overrides any existing accessor.
        self.getters.remove(key);
        self.setters.remove(key);
        if let Some(hook) = &self.assign_hook {
            hook(key, &v);
        }
        if !self.has_own(key) {
            self.order.push(key.to_string());
        }
        self.props.insert(key.to_string(), v);
    }

    /// Install a hook that observes own-property assignments.
    pub fn set_assign_hook(&mut self, hook: Rc<dyn Fn(&str, &Value)>) {
        self.assign_hook = Some(hook);
    }

    /// Define an own accessor (getter) property, taking precedence over data.
    pub fn set_accessor(&mut self, key: &str, getter: Value) {
        self.version = self.version.wrapping_add(1);
        self.props.remove(key);
        if !self.has_own(key) {
            self.order.push(key.to_string());
        }
        self.getters.insert(key.to_string(), getter);
    }

    /// Define the `set` half of an own accessor property.
    pub fn set_setter(&mut self, key: &str, setter: Value) {
        self.version = self.version.wrapping_add(1);
        if !self.has_own(key) {
            self.order.push(key.to_string());
        }
        self.setters.insert(key.to_string(), setter);
    }

    /// Whether `key` is an own property (data or accessor).
    pub fn has_own(&self, key: &str) -> bool {
        self.order.iter().any(|k| k == key)
    }

    /// Remove a property, keeping `order` consistent.
    pub fn delete(&mut self, key: &str) {
        if self.frozen {
            return;
        }
        let had = self.getters.remove(key).is_some()
            | self.setters.remove(key).is_some()
            | self.props.remove(key).is_some();
        if had {
            self.order.retain(|k| k != key);
        }
    }

    /// The object's own enumerable properties in insertion order.
    /// Accessor properties are yielded with an `Undefined` value (the object
    /// model has no interpreter to invoke the getter).
    pub fn ordered(&self) -> Vec<(String, Value)> {
        self.order
            .iter()
            .filter_map(|k| {
                if let Some(v) = self.props.get(k) {
                    Some((k.clone(), v.clone()))
                } else if self.getters.contains_key(k) || self.setters.contains_key(k) {
                    Some((k.clone(), Value::Undefined))
                } else {
                    None
                }
            })
            .collect()
    }

    /// The object's own property keys (data + accessor) in insertion order.
    pub fn keys(&self) -> Vec<String> {
        self.order
            .iter()
            .filter(|k| {
                self.props.contains_key(*k)
                    || self.getters.contains_key(*k)
                    || self.setters.contains_key(*k)
            })
            .cloned()
            .collect()
    }
}

/// A function: native (Rust) or user-defined.
pub enum Function {
    Native(NativeFn),
    User {
        name: Option<std::rc::Rc<str>>,
        params: std::rc::Rc<Vec<String>>,
        body: std::rc::Rc<Vec<crate::ast::Stmt>>,
        closure: crate::runtime::Env,
        this: Option<Value>,
        async_: bool,
        /// `function*`: calling it builds a resumable generator object instead
        /// of running the body (see `runtime/generator.rs`).
        generator: bool,
        /// The function is strict (`"use strict"` or defined in a module), so
        /// a call with no receiver keeps `this` undefined instead of replacing
        /// it with the global object.
        strict: bool,
    },
    /// A function whose body is bytecode (ADR 0050 step 1). Calling it pushes
    /// a frame on the VM; `closure` is the environment it was built in and is
    /// where every free name is looked up.
    Bytecode {
        chunk: std::rc::Rc<crate::runtime::bytecode::Chunk>,
        closure: crate::runtime::Env,
        name: Option<std::rc::Rc<str>>,
        /// Leading slots that hold the parameters.
        params: u16,
        strict: bool,
    },
    /// `Function.prototype.bind`: the target, the `this` it is bound to and the
    /// leading arguments. A plain call uses the bound `this`; `new` ignores it
    /// and constructs the target, so `new Bound()` is an instance of the target
    /// and its prototype chain is the target's.
    Bound {
        target: Value,
        this: Value,
        args: Vec<Value>,
    },
}

/// A native function: a closure over the engine contract, not over
/// `Interpreter` (ADR 0076). A family that builds one names no interpreter type,
/// so it can live in its own crate.
pub type NativeFn = Box<
    dyn Fn(&mut dyn crate::runtime::native::NativeHost, Value, Vec<Value>) -> Result<Value>,
>;

impl Drop for Function {
    /// A function owns its entries in the prototype, static and accessor tables.
    /// Dropping it takes them with it, so a dead function's entry never waits for
    /// the table to grow or for the next interpreter (see `runtime/proto.rs`).
    fn drop(&mut self) {
        crate::runtime::forget_function(self as *const Function as usize);
    }
}

impl std::fmt::Debug for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Value::Undefined => write!(f, "undefined"),
            Value::Null => write!(f, "null"),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Number(n) => write!(f, "{n}"),
            Value::BigInt(b) => write!(f, "{b:?}n"),
            Value::String(s) => write!(f, "{s:?}"),
            Value::Symbol(id, desc) => write!(f, "Symbol({}#{id})", desc.as_deref().unwrap_or("")),
            Value::Object(_) => write!(f, "[object]"),
            Value::Function(_) => write!(f, "[function]"),
            Value::Promise(_) => write!(f, "[promise]"),
        }
    }
}

impl Value {
    pub fn string(s: impl Into<String>) -> Value {
        Value::String(Rc::from(s.into()))
    }

    /// A `BigInt` from its decimal digits, for a host that carries one as
    /// text (the structured clone of a worker message does).
    pub fn bigint(decimal: &str) -> Value {
        let value = BigInt::parse(decimal, 10).unwrap_or_else(BigInt::zero);
        Value::BigInt(Rc::new(value))
    }

    pub fn object() -> Value {
        Value::Object(crate::runtime::gc::object(Object::new("Object")))
    }

    pub fn array(elements: Vec<Value>) -> Value {
        Value::Object(crate::runtime::gc::object(Object {
            props: PropMap::default(),
            getters: PropMap::default(),
            setters: PropMap::default(),
            order: Vec::new(),
            class: "Array".to_string(),
            frozen: false,
            proto: None,
            elements,
            is_array: true,
            version: 0,
            uid: next_uid(),
            assign_hook: None,
            boxed: None,
            proxy: None,
            shared: None,
        }))
    }

    pub fn is_truthy(&self) -> bool {
        match self {
            Value::Undefined | Value::Null => false,
            Value::Bool(b) => *b,
            Value::Number(n) => *n != 0.0 && !n.is_nan(),
            Value::BigInt(b) => !b.is_zero(),
            Value::String(s) => !s.is_empty(),
            _ => true,
        }
    }

    pub fn to_number(&self) -> f64 {
        match self {
            Value::Undefined => f64::NAN,
            Value::Null => 0.0,
            Value::Bool(b) => {
                if *b {
                    1.0
                } else {
                    0.0
                }
            }
            Value::Number(n) => *n,
            // JS makes an implicit conversion of a BigInt a TypeError; the
            // operator paths raise it (see `runtime::bigint`), and this arm is
            // the explicit `Number(bigint)` conversion.
            Value::BigInt(b) => b.to_f64(),
            Value::String(s) => s.trim().parse().unwrap_or(f64::NAN),
            _ => f64::NAN,
        }
    }

    pub fn to_string(&self) -> String {
        match self {
            Value::Undefined => "undefined".into(),
            Value::Null => "null".into(),
            Value::Bool(b) => b.to_string(),
            Value::Number(n) => fmt_number(*n),
            Value::BigInt(b) => b
                .to_string_radix(10)
                .unwrap_or_else(|| String::from("0")),
            Value::String(s) => s.to_string(),
            Value::Symbol(_, desc) => format!("Symbol({})", desc.as_deref().unwrap_or("")),
            Value::Object(o) => {
                let o = o.borrow();
                if o.is_array {
                    let parts: Vec<String> = o
                        .elements
                        .iter()
                        .map(|v| match v {
                            Value::Undefined | Value::Null => String::new(),
                            other => other.to_string(),
                        })
                        .collect();
                    parts.join(",")
                } else {
                    "[object Object]".into()
                }
            }
            // `String(fn)` is the function's source text. A built-in has none,
            // so it prints as `[native code]`, as every browser does: core-js
            // reads it to decide whether the engine's Promise is native, and a
            // bare `"function"` made it replace Promise with its polyfill.
            Value::Function(f) => match f.as_ref() {
                Function::Native(_) => "function () { [native code] }".into(),
                Function::User { .. } => "function".into(),
                Function::Bytecode { .. } => "function".into(),
                Function::Bound { .. } => "function () { [native code] }".into(),
            },
            Value::Promise(_) => "[object Promise]".into(),
        }
    }

    pub fn type_of(&self) -> &'static str {
        match self {
            Value::Undefined => "undefined",
            Value::Null => "object",
            Value::Bool(_) => "boolean",
            Value::Number(_) => "number",
            Value::BigInt(_) => "bigint",
            Value::String(_) => "string",
            Value::Symbol(_, _) => "symbol",
            Value::Function(_) => "function",
            Value::Object(_) => "object",
            Value::Promise(_) => "object",
        }
    }

    /// Strict equality (===).
    pub fn strict_eq(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Undefined, Value::Undefined) => true,
            (Value::Null, Value::Null) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Number(a), Value::Number(b)) => a == b,
            (Value::BigInt(a), Value::BigInt(b)) => a == b,
            (Value::String(a), Value::String(b)) => a == b,
            (Value::Symbol(a, _), Value::Symbol(b, _)) => a == b,
            (Value::Object(a), Value::Object(b)) => {
                if Rc::ptr_eq(a, b) { return true; }
                // DOM nodes are wrapped anew by every query; identity is the
                // underlying (docKey, nodeId), not the JS wrapper object.
                let ia = a.borrow();
                let ib = b.borrow();
                match (ia.get("__nodeId"), ia.get("__docKey"), ib.get("__nodeId"), ib.get("__docKey")) {
                    (Some(Value::Number(na)), Some(Value::Number(da)), Some(Value::Number(nb)), Some(Value::Number(db))) => na == nb && da == db,
                    _ => false,
                }
            }
            (Value::Function(a), Value::Function(b)) => Rc::ptr_eq(a, b),
            (Value::Promise(a), Value::Promise(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }

    /// Loose equality (==) for the common cases.
    pub fn loose_eq(&self, other: &Value) -> bool {
        if self.strict_eq(other) {
            return true;
        }
        match (self, other) {
            (Value::Null, Value::Undefined) | (Value::Undefined, Value::Null) => true,
            (Value::Number(_), Value::String(_)) => self.to_number() == other.to_number(),
            (Value::String(_), Value::Number(_)) => self.to_number() == other.to_number(),
            // A BigInt equals the number with the same value, and no other.
            (Value::BigInt(_), Value::Number(_)) | (Value::Number(_), Value::BigInt(_)) => {
                crate::runtime::bigint::bigint_equals_number(self, other)
            }
            (Value::Bool(_), _) => self.to_number() == other.to_number(),
            (_, Value::Bool(_)) => self.to_number() == other.to_number(),
            _ => false,
        }
    }
}

fn fmt_number(n: f64) -> String {
    if n.is_nan() {
        "NaN".into()
    } else if n.is_infinite() {
        if n > 0.0 { "Infinity".into() } else { "-Infinity".into() }
    } else if n == n.trunc() && n.abs() < 1e21 {
        format!("{}", n as i64)
    } else {
        n.to_string()
    }
}

/// Apply a binary operator to two values.
/// Relational comparison (`<`, `>`, `<=`, `>=`). Both strings compare
/// lexicographically; otherwise the operands are compared numerically.
/// Returns `None` for unordered results (e.g. NaN), making every relational
/// comparison false.
fn cmp_rel(l: &Value, r: &Value) -> Option<std::cmp::Ordering> {
    match (l, r) {
        (Value::String(a), Value::String(b)) => Some((&**a).cmp(&**b)),
        _ => l.to_number().partial_cmp(&r.to_number()),
    }
}

/// JS's ToInt32: truncate towards zero, then wrap the result into 32 bits (NaN
/// and the infinities become 0).
///
/// `rem_euclid` gives a non-negative remainder below 2^32, and the pair of
/// casts reinterprets it: a plain `as i32` is not enough, because Rust's
/// float-to-int casts saturate (so 2^32 would clamp to `i32::MAX` instead of
/// wrapping to 0, and `-1.0 as u32` would be 0, making `-1 >>> 0` zero).
fn to_int32(n: f64) -> i32 {
    if !n.is_finite() {
        return 0;
    }
    (n.trunc().rem_euclid(4_294_967_296.0) as u32) as i32
}

/// A shift count is the operand's low 5 bits, so `1 << 33` is `1 << 1`.
fn shift_count(r: &Value) -> u32 {
    (to_int32(r.to_number()) as u32) & 31
}

pub fn apply_binary(op: BinaryOp, l: &Value, r: &Value) -> Result<Value> {
    // A BigInt operand follows the BigInt rules for every operator, including
    // the TypeError a mix with a Number raises (see `runtime::bigint`).
    if let Some(answer) = crate::runtime::bigint::binary(op, l, r) {
        return answer;
    }
    Ok(match op {
        BinaryOp::Add => {
            if matches!(l, Value::String(_)) || matches!(r, Value::String(_)) {
                Value::string(format!("{}{}", l.to_string(), r.to_string()))
            } else {
                Value::Number(l.to_number() + r.to_number())
            }
        }
        BinaryOp::Sub => Value::Number(l.to_number() - r.to_number()),
        BinaryOp::Mul => Value::Number(l.to_number() * r.to_number()),
        BinaryOp::Div => Value::Number(l.to_number() / r.to_number()),
        BinaryOp::Mod => Value::Number(l.to_number() % r.to_number()),
        BinaryOp::EqEq => Value::Bool(l.loose_eq(r)),
        BinaryOp::EqEqEq => Value::Bool(l.strict_eq(r)),
        BinaryOp::NotEq => Value::Bool(!l.loose_eq(r)),
        BinaryOp::NotEqEq => Value::Bool(!l.strict_eq(r)),
        BinaryOp::Lt => Value::Bool(matches!(cmp_rel(l, r), Some(std::cmp::Ordering::Less))),
        BinaryOp::Gt => Value::Bool(matches!(cmp_rel(l, r), Some(std::cmp::Ordering::Greater))),
        BinaryOp::LtEq => Value::Bool(matches!(cmp_rel(l, r), Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal))),
        BinaryOp::GtEq => Value::Bool(matches!(cmp_rel(l, r), Some(std::cmp::Ordering::Greater | std::cmp::Ordering::Equal))),
        BinaryOp::BitAnd => Value::Number((to_int32(l.to_number()) & to_int32(r.to_number())) as f64),
        BinaryOp::BitOr => Value::Number((to_int32(l.to_number()) | to_int32(r.to_number())) as f64),
        BinaryOp::BitXor => Value::Number((to_int32(l.to_number()) ^ to_int32(r.to_number())) as f64),
        BinaryOp::Shl => Value::Number(to_int32(l.to_number()).wrapping_shl(shift_count(r)) as f64),
        BinaryOp::Shr => Value::Number(to_int32(l.to_number()).wrapping_shr(shift_count(r)) as f64),
        BinaryOp::Pow => Value::Number(l.to_number().powf(r.to_number())),
        // `>>>` shifts the left operand's bits as unsigned: `-1 >>> 0` is 2^32 - 1.
        BinaryOp::UShr => Value::Number(((to_int32(l.to_number()) as u32) >> shift_count(r)) as f64),
        BinaryOp::InstanceOf => Value::Bool(false),
        BinaryOp::In => Value::Bool(has_in(r, &to_property_key(l))),
    })
}

/// `key in target`: an own property, an array element or `length`, or anything
/// on the prototype chain it stores. A non-object target is `false`, as in JS
/// (no TypeError). This is the chain half of the `in` operator and `Reflect.has`
/// — `property_in` adds the class prototype and the proxy trap around it.
pub(crate) fn has_in(target: &Value, key: &str) -> bool {
    // Array elements and `length` are not in `props`, so they are checked here.
    // Only a canonical index counts: "0" yes, "01" no.
    let index = key.parse::<usize>().ok();
    let present = |ob: &Object| {
        ob.has_own(key)
            || (ob.is_array
                && (key == "length"
                    || index.map_or(false, |i| i.to_string() == key && i < ob.elements.len())))
    };
    let mut cur = match target {
        Value::Object(o) => Some(o.clone()),
        _ => None,
    };
    while let Some(o) = cur {
        // The borrow is confined to this block so the chain can advance below.
        let next = {
            let ob = o.borrow();
            if present(&ob) {
                return true;
            }
            ob.proto.clone()
        };
        cur = match next {
            Some(Value::Object(p)) => Some(p),
            _ => None,
        };
    }
    false
}

/// Apply a unary operator.
pub fn apply_unary(op: UnaryOp, v: &Value) -> Result<Value> {
    if let Some(answer) = crate::runtime::bigint::unary(op, v) {
        return answer;
    }
    Ok(match op {
        UnaryOp::Neg => Value::Number(-v.to_number()),
        UnaryOp::Plus => Value::Number(v.to_number()),
        UnaryOp::Not => Value::Bool(!v.is_truthy()),
        UnaryOp::BitNot => Value::Number(!to_int32(v.to_number()) as f64),
        UnaryOp::Typeof => Value::string(v.type_of()),
        UnaryOp::Void | UnaryOp::Delete => Value::Undefined,
    })
}

/// Convert a value used as a property key.
pub fn to_property_key(v: &Value) -> PropertyKey {
    match v {
        Value::String(s) => s.to_string(),
        Value::Number(n) => fmt_number(*n),
        Value::BigInt(b) => b
            .to_string_radix(10)
            .unwrap_or_else(|| String::from("0")),
        Value::Symbol(id, _) => format!("{SYMBOL_KEY_PREFIX}{id}"),
        other => other.to_string(),
    }
}

/// Helper to build a runtime error from a message.
pub fn type_error(msg: impl Into<String>) -> Error {
    Error::new(format!("TypeError: {}", msg.into()))
}