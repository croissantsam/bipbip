//! `SharedArrayBuffer` and `Atomics`.
//!
//! The bytes of a `SharedArrayBuffer` live in one `SharedBuffer` that every
//! view holds through an `Arc`. A view over it is a typed array with no
//! elements of its own: every indexed read and write goes to the shared bytes
//! (`shared_element`/`shared_store`, called from `member_object` and
//! `set_member`), so two views — or two interpreters, one of them a worker —
//! see one store. An `Atomics` operation borrows the same lock for its read and
//! its write, so it is indivisible even against a plain element read.
//!
//! Limits (see `docs/standards/js.md`): the prototype methods of a shared view
//! (`join`, `map`, `set`, `subarray`) still read `elements`, which a shared view
//! does not keep, so they are absent rather than wrong; `Atomics.wait` and
//! `Atomics.notify` need a blocked worker and are absent; a `BigInt64Array` or
//! `BigUint64Array` over a shared buffer is refused, because an `Atomics`
//! operation on the bytes is written with `f64` values.

use std::cell::RefCell;
use std::rc::Rc;

use super::typedarray::{bits_from_number, bytes_per_element, element_from_bits, is_bigint_class};
use crate::error::{Error, Result};
use crate::runtime::Interpreter;
use crate::value::{type_error, Function, Object, Value};

/// A typed-array view over shared bytes.
struct View {
    buffer: std::sync::Arc<crate::value::SharedBuffer>,
    /// Byte offset of element 0 inside the buffer.
    base: usize,
    /// Width of one element in bytes.
    width: usize,
    /// Number of elements the view covers.
    len: usize,
}

/// The view `ob` describes, or `None` for an ordinary object or for the
/// `SharedArrayBuffer` itself (`byteOffset` is what tells a view from it).
fn view(ob: &Object) -> Option<View> {
    let buffer = ob.shared.clone()?;
    let width = bytes_per_element(&ob.class)?;
    let base = ob
        .get("byteOffset")
        .map(|v| v.to_number().max(0.0) as usize)?;
    let byte_len = ob.get("byteLength").map(|v| v.to_number().max(0.0) as usize)?;
    Some(View {
        buffer,
        base,
        width,
        len: byte_len / width,
    })
}

/// Elements a shared view covers, or `None` when `ob` is not one.
pub(crate) fn shared_length(ob: &Object) -> Option<usize> {
    view(ob).map(|v| v.len)
}

/// Read element `at` of the shared bytes. `None` past the end, or when `ob` is
/// not a shared view.
pub(crate) fn shared_element(ob: &Object, at: usize) -> Option<Value> {
    read_modify(ob, at, |old| (old, None)).map(|old| Value::Number(old))
}

/// Store `value` into element `at` of the shared bytes; false past the end.
pub(crate) fn shared_store(ob: &Object, at: usize, value: &Value) -> bool {
    let n = value.to_number();
    read_modify(ob, at, move |_old| (n, Some(n))).is_some()
}

/// Read element `at` under the buffer's lock, let `update` decide the value to
/// write, and write it before the lock is released. Returns the old value, so
/// an `Atomics` read-modify-write reports it and lands as one operation.
fn read_modify(ob: &Object, at: usize, update: impl FnOnce(f64) -> (f64, Option<f64>)) -> Option<f64> {
    let v = view(ob)?;
    if at >= v.len {
        return None;
    }
    let mut bytes = v.buffer.lock();
    let pos = v.base + at * v.width;
    if pos + v.width > bytes.len() {
        return None;
    }
    let mut raw = 0u64;
    for i in 0..v.width {
        raw |= (bytes[pos + i] as u64) << (8 * i);
    }
    let old = element_from_bits(&ob.class, raw);
    let (_, new) = update(old);
    if let Some(new) = new {
        let bits = bits_from_number(&ob.class, &Value::Number(new));
        for i in 0..v.width {
            bytes[pos + i] = ((bits >> (8 * i)) & 0xFF) as u8;
        }
    }
    Some(old)
}

/// The typed-array view `new Int32Array(sharedBuffer, byteOffset, length)`
/// builds: no copy, one shared allocation.
pub(crate) fn new_shared_view(
    kind: &str,
    buffer: &Rc<RefCell<Object>>,
    args: &[Value],
) -> Result<Value> {
    let width = bytes_per_element(kind)
        .ok_or_else(|| type_error("the constructor does not make a typed array"))?;
    if is_bigint_class(kind) {
        return Err(type_error(
            "a BigInt64Array over a SharedArrayBuffer is not implemented",
        ));
    }
    let (shared, total) = {
        let b = buffer.borrow();
        let total = b
            .get("byteLength")
            .map(|v| v.to_number().max(0.0) as usize)
            .unwrap_or(0);
        (b.shared.clone(), total)
    };
    let shared = shared.ok_or_else(|| type_error("SharedArrayBuffer has no bytes"))?;
    let base = args.get(1).map(|v| v.to_number().max(0.0) as usize).unwrap_or(0);
    let len = args
        .get(2)
        .map(|v| v.to_number().max(0.0) as usize)
        .unwrap_or_else(|| total.saturating_sub(base) / width);
    if base % width != 0 || base + len * width > total {
        return Err(Error::new(
            "RangeError: start offset is outside the bounds of the buffer",
        ));
    }
    let view = Value::object();
    {
        let obj = view.as_object().clone();
        let mut o = obj.borrow_mut();
        o.class = kind.to_string();
        // A typed array is not a JS array, but this engine's unshared typed
        // arrays are dense arrays. A shared view is not: its `length` and its
        // indices are answered from the bytes, so the array path must not see
        // it.
        o.is_array = false;
        o.shared = Some(shared);
        o.set("buffer", Value::Object(buffer.clone()));
        o.set("byteOffset", Value::Number(base as f64));
        o.set("byteLength", Value::Number((len * width) as f64));
    }
    Ok(view)
}

/// The `(view, index)` an `Atomics` call names, with the spec's TypeError for a
/// view that is not over shared memory and its RangeError for an index that
/// leaves the view.
fn atomics_target(args: &[Value]) -> Result<(Value, usize)> {
    let ta = args.first().cloned().unwrap_or(Value::Undefined);
    let Value::Object(o) = &ta else {
        return Err(type_error(
            "Atomics: the argument is not a typed array over a SharedArrayBuffer",
        ));
    };
    let index = args.get(1).map(|v| v.to_number()).unwrap_or(0.0);
    if !index.is_finite() || index < 0.0 {
        return Err(Error::new("RangeError: invalid Atomics index"));
    }
    let index = index as usize;
    let len = {
        let ob = o.borrow();
        shared_length(&ob).ok_or_else(|| {
            type_error("Atomics: the argument is not a typed array over a SharedArrayBuffer")
        })?
    };
    if index >= len {
        return Err(Error::new("RangeError: Atomics index is outside the view"));
    }
    Ok((ta, index))
}

/// Run an `Atomics` read-modify-write; `Err` when the view's bytes moved out
/// from under the index (only a zero-length view can do that).
fn modify(args: &[Value], f: impl FnOnce(f64, f64) -> Option<f64>) -> Result<Value> {
    let (ta, index) = atomics_target(args)?;
    let arg = args.get(2).map(|v| v.to_number()).unwrap_or(0.0);
    let Value::Object(o) = &ta else {
        unreachable!("atomics_target returned an object")
    };
    let ob = o.borrow();
    match read_modify(&ob, index, |old| (old, f(old, arg))) {
        Some(old) => Ok(Value::Number(old)),
        None => Err(Error::new("RangeError: Atomics index is outside the view")),
    }
}

/// Integer bit operation shared by `and`/`or`/`xor`: both sides go through
/// `i64`, and the store truncates to the view's width.
fn bit_op(args: &[Value], f: impl Fn(i64, i64) -> i64) -> Result<Value> {
    modify(args, move |old, arg| {
        Some(f(old as i64, arg as i64) as f64)
    })
}

impl<'a> Interpreter<'a> {
    pub(crate) fn install_shared_memory(&mut self) {
        let sab = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
            |_i, _t, args| {
                let len = match args.first() {
                    Some(Value::Number(n)) if n.is_finite() && *n >= 0.0 => *n as usize,
                    Some(_) => return Err(Error::new("RangeError: invalid SharedArrayBuffer length")),
                    None => 0,
                };
                let buf = Value::object();
                {
                    let obj = buf.as_object().clone();
                    let mut o = obj.borrow_mut();
                    o.class = "SharedArrayBuffer".to_string();
                    o.is_array = false;
                    o.shared = Some(std::sync::Arc::new(crate::value::SharedBuffer::new(len)));
                    // The bytes are in `shared`, not in `elements`. Keeping one
                    // zero per byte here as well would be a second, stale copy.
                    o.set("byteLength", Value::Number(len as f64));
                }
                Ok(buf)
            },
        ))));
        self.global
            .borrow_mut()
            .define("SharedArrayBuffer".to_string(), sab);

        let atomics = Value::object();
        {
            let obj = atomics.as_object().clone();
            let mut o = obj.borrow_mut();
            o.class = "Atomics".to_string();
            let native = |f: fn(&mut dyn crate::runtime::native::NativeHost, Value, Vec<Value>) -> Result<Value>| {
                Value::Function(crate::runtime::gc::function(Function::Native(Box::new(f))))
            };
            // The closure parameters are annotated: a closure coerced to the
            // `fn` pointer above is otherwise inferred from its body, and
            // `modify(&a, …)` would make `a` an unsized slice.
            type Args = Vec<Value>;
            o.set(
                "load",
                native(|_i: &mut dyn crate::runtime::native::NativeHost, _t: Value, a: Args| {
                    let (ta, index) = atomics_target(&a)?;
                    let Value::Object(view) = &ta else {
                        unreachable!("atomics_target returned an object")
                    };
                    let ob = view.borrow();
                    read_modify(&ob, index, |old| (old, None))
                        .map(Value::Number)
                        .ok_or_else(|| Error::new("RangeError: Atomics index is outside the view"))
                }),
            );
            o.set(
                "store",
                native(|_i: &mut dyn crate::runtime::native::NativeHost, _t: Value, a: Args| {
                    let (ta, index) = atomics_target(&a)?;
                    let value = a.get(2).map(|v| v.to_number()).unwrap_or(0.0);
                    let Value::Object(view) = &ta else {
                        unreachable!("atomics_target returned an object")
                    };
                    let ob = view.borrow();
                    read_modify(&ob, index, move |_old| (value, Some(value)))
                        .ok_or_else(|| Error::new("RangeError: Atomics index is outside the view"))?;
                    Ok(Value::Number(value))
                }),
            );
            o.set(
                "exchange",
                native(|_i: &mut dyn crate::runtime::native::NativeHost, _t: Value, a: Args| {
                    modify(&a, |_old, value| Some(value))
                }),
            );
            o.set(
                "compareExchange",
                native(|_i: &mut dyn crate::runtime::native::NativeHost, _t: Value, a: Args| {
                    let expected = a.get(2).map(|v| v.to_number()).unwrap_or(0.0);
                    let replacement = a.get(3).map(|v| v.to_number()).unwrap_or(0.0);
                    modify(&a, move |old, _arg| {
                        // The comparison is against the element as a number, on
                        // the same truncation the store would use: `undefined`
                        // and `null` both read as 0, as in a browser.
                        if old == expected {
                            Some(replacement)
                        } else {
                            None
                        }
                    })
                }),
            );
            o.set(
                "add",
                native(|_i: &mut dyn crate::runtime::native::NativeHost, _t: Value, a: Args| {
                    modify(&a, |old, arg| Some(old + arg))
                }),
            );
            o.set(
                "sub",
                native(|_i: &mut dyn crate::runtime::native::NativeHost, _t: Value, a: Args| {
                    modify(&a, |old, arg| Some(old - arg))
                }),
            );
            o.set(
                "and",
                native(|_i: &mut dyn crate::runtime::native::NativeHost, _t: Value, a: Args| bit_op(&a, |x, y| x & y)),
            );
            o.set(
                "or",
                native(|_i: &mut dyn crate::runtime::native::NativeHost, _t: Value, a: Args| bit_op(&a, |x, y| x | y)),
            );
            o.set(
                "xor",
                native(|_i: &mut dyn crate::runtime::native::NativeHost, _t: Value, a: Args| bit_op(&a, |x, y| x ^ y)),
            );
            o.set(
                "isLockFree",
                native(|_i: &mut dyn crate::runtime::native::NativeHost, _t: Value, a: Args| {
                    let n = a.first().map(|v| v.to_number()).unwrap_or(0.0);
                    Ok(Value::Bool(matches!(n as u64, 1 | 2 | 4 | 8) && n.fract() == 0.0))
                }),
            );
        }
        self.global.borrow_mut().define("Atomics".to_string(), atomics);
    }
}
