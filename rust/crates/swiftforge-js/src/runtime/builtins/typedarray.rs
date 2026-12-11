//! Typed arrays, `ArrayBuffer` and `DataView`.
//!
//! A typed array is a dense JS array with a typed class, so indexing, `length`
//! and the array methods keep working; stores are coerced through
//! `coerce_typed_element`, which `set_member` calls for indexed writes. An
//! `ArrayBuffer` keeps one byte per element, so several `DataView`s over the
//! same buffer really share memory. A typed array built from a buffer copies
//! the bytes instead of aliasing them (see the limits in `docs/standards/js.md`).

use swiftforge_js_bigint::BigInt;

use super::*;

const RANGE_ERR: &str = "RangeError: Offset is outside the bounds of the DataView";

const TO_BIGINT_ERR: &str = "TypeError: Cannot convert this value to a BigInt";

/// Array methods a typed array really has (`%TypedArray%.prototype`): the
/// generic ones that only read their receiver. Mutators such as `push` and
/// `concat` are deliberately absent, as on a real typed array.
const TYPED_ARRAY_METHODS: &[&str] = &[
    "slice", "join", "toString", "map", "filter", "forEach", "indexOf",
    "lastIndexOf", "includes", "reduce", "reduceRight", "some", "every",
    "find", "findIndex", "at", "flat", "flatMap",
];

/// Width in bytes of one element of `class`, or `None` when `class` is not a
/// typed-array class.
pub(crate) fn bytes_per_element(class: &str) -> Option<usize> {
    Some(match class {
        "Uint8Array" | "Int8Array" | "Uint8ClampedArray" => 1,
        "Uint16Array" | "Int16Array" => 2,
        "Uint32Array" | "Int32Array" | "Float32Array" => 4,
        "Float64Array" | "BigInt64Array" | "BigUint64Array" => 8,
        _ => return None,
    })
}

/// Whether `class` holds `BigInt` elements instead of numbers: the two
/// 64-bit classes, which read and write the same bits as a `DataView`.
pub(crate) fn is_bigint_class(class: &str) -> bool {
    matches!(class, "BigInt64Array" | "BigUint64Array")
}

/// The number `raw` decodes to when its bytes are read as `class`.
pub(crate) fn element_from_bits(class: &str, raw: u64) -> f64 {
    match class {
        "Int8Array" => raw as u8 as i8 as f64,
        "Uint16Array" => raw as u16 as f64,
        "Int16Array" => raw as u16 as i16 as f64,
        "Uint32Array" => raw as u32 as f64,
        "Int32Array" => raw as u32 as i32 as f64,
        "Float32Array" => f32::from_bits(raw as u32) as f64,
        "Float64Array" => f64::from_bits(raw),
        _ => (raw & 0xFF) as f64,
    }
}

/// The element `raw` decodes to, as a value: a `BigInt` for the two
/// big-integer classes, a number for the rest.
pub(crate) fn element_from_bits_value(class: &str, raw: u64) -> Value {
    match class {
        "BigInt64Array" => Value::BigInt(Rc::new(BigInt::from_i64(raw as i64))),
        "BigUint64Array" => Value::BigInt(Rc::new(BigInt::from_u64(raw))),
        _ => Value::Number(element_from_bits(class, raw)),
    }
}

/// The raw bits a store of `v` writes. A big-integer class takes only a
/// `BigInt` (`ToBigInt` refuses a number, as the spec does) and keeps its low
/// 64 bits; every other class coerces through `bits_from_number`.
pub(crate) fn bits_from_value(class: &str, v: &Value) -> crate::error::Result<u64> {
    if is_bigint_class(class) {
        let Value::BigInt(big) = v else {
            return Err(Error::new(TO_BIGINT_ERR));
        };
        let raw = if class == "BigInt64Array" {
            big.as_int_n(64).to_i64().map(|n| n as u64)
        } else {
            big.as_uint_n(64).to_u64()
        };
        return raw.ok_or_else(|| Error::new("RangeError: BigInt is too large"));
    }
    Ok(bits_from_number(class, v))
}

/// The raw bits a store of `v` writes: `class` decides truncation, wrapping
/// modulo the width and float precision.
pub(crate) fn bits_from_number(class: &str, v: &Value) -> u64 {
    let n = v.to_number();
    match class {
        "Int8Array" => n as i64 as i8 as u8 as u64,
        "Uint16Array" => n as i64 as u16 as u64,
        "Int16Array" => n as i64 as i16 as u16 as u64,
        "Uint32Array" => n as i64 as u32 as u64,
        "Int32Array" => n as i64 as i32 as u32 as u64,
        "Float32Array" => (n as f32).to_bits() as u64,
        "Float64Array" => n.to_bits(),
        _ => n as i64 as u64,
    }
}

/// Coerce a value the way a store into `class` does. Values written into
/// anything that is not a typed array are returned untouched.
pub(crate) fn coerce_typed_element(class: &str, v: Value) -> crate::error::Result<Value> {
    // Fast path: this runs on every indexed write of every array.
    if class == "Array" {
        return Ok(v);
    }
    if class == "Uint8ClampedArray" {
        // Round half to even, then clamp; non-finite values become 0.
        let n = v.to_number();
        let rounded = if n.is_finite() { n.round_ties_even() } else { 0.0 };
        return Ok(Value::Number(rounded.clamp(0.0, 255.0)));
    }
    if bytes_per_element(class).is_none() {
        return Ok(v);
    }
    // A store into a big-integer class truncates to the class width, so the
    // element a read answers is the wrapped value, not the operand.
    Ok(element_from_bits_value(class, bits_from_value(class, &v)?))
}

/// Read `width` bytes of a buffer at `offset`; `None` past the end.
fn read_value_bytes(buf: &Value, offset: usize, width: usize, le: bool) -> Option<u64> {
    let Value::Object(o) = buf else { return None };
    let o = o.borrow();
    if offset.checked_add(width)? > o.elements.len() {
        return None;
    }
    let mut raw = 0u64;
    for i in 0..width {
        let byte = o.elements[offset + i].to_number() as u64 & 0xFF;
        let shift = if le { 8 * i } else { 8 * (width - 1 - i) };
        raw |= byte << shift;
    }
    Some(raw)
}

/// Write `width` bytes of `raw` into a buffer at `offset`; false past the end.
fn write_value_bytes(buf: &Value, offset: usize, width: usize, le: bool, raw: u64) -> bool {
    let Value::Object(o) = buf else { return false };
    let mut o = o.borrow_mut();
    if offset + width > o.elements.len() {
        return false;
    }
    for i in 0..width {
        let shift = if le { 8 * i } else { 8 * (width - 1 - i) };
        o.elements[offset + i] = Value::Number(((raw >> shift) & 0xFF) as f64);
    }
    true
}

fn is_array_buffer(v: &Value) -> bool {
    matches!(v, Value::Object(o) if o.borrow().class == "ArrayBuffer")
}

/// Build a typed array of `kind` from already-coerced values.
fn make_typed(kind: &str, elems: Vec<Value>) -> Value {
    let arr = Value::array(elems);
    let me = arr.as_object().clone();
    let width = bytes_per_element(kind).unwrap_or(1);
    let len = me.borrow().elements.len();
    {
        let mut o = me.borrow_mut();
        o.class = kind.to_string();
        o.set("byteLength", Value::Number((len * width) as f64));
        o.set("byteOffset", Value::Number(0.0));
    }
    // `set`/`subarray` hold a weak reference so the array does not keep its own
    // methods alive forever.
    let weak = Rc::downgrade(&me);
    let kind_for_set = kind.to_string();
    me.borrow_mut().set(
        "set",
        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, _t, a| {
            let vals: Vec<Value> = match a.first() {
                Some(Value::Object(o)) => o.borrow().elements.clone(),
                _ => Vec::new(),
            };
            let at = a.get(1).map(|v| v.to_number()).unwrap_or(0.0).max(0.0) as usize;
            if let Some(me) = weak.upgrade() {
                let mut me = me.borrow_mut();
                for (i, v) in vals.into_iter().enumerate() {
                    if at + i >= me.elements.len() {
                        break;
                    }
                    me.elements[at + i] = coerce_typed_element(&kind_for_set, v)?;
                }
            }
            Ok(Value::Undefined)
        })))),
    );
    let weak = Rc::downgrade(&me);
    let kind_for_sub = kind.to_string();
    me.borrow_mut().set(
        "subarray",
        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, _t, a| {
            let Some(src) = weak.upgrade() else {
                return Ok(Value::array(Vec::new()));
            };
            let vals = src.borrow().elements.clone();
            let len = vals.len() as i64;
            let mut start = a.first().map(|v| v.to_number() as i64).unwrap_or(0);
            if start < 0 {
                start = (len + start).max(0);
            }
            let mut end = a.get(1).map(|v| v.to_number() as i64).unwrap_or(len);
            if end < 0 {
                end = (len + end).max(0);
            }
            let start = start.min(len) as usize;
            let end = end.min(len).max(start as i64) as usize;
            Ok(make_typed(&kind_for_sub, vals[start..end].to_vec()))
        })))),
    );
    arr
}

/// The buffer and absolute byte offset of a `width`-byte access at `at`, or
/// `None` when it leaves the view (JS throws `RangeError`).
fn view_slice(this: &Value, at: &Value, width: usize) -> Option<(Value, usize)> {
    let Value::Object(o) = this else { return None };
    let (buffer, base, len) = {
        let o = o.borrow();
        let buffer = o.get("buffer")?.clone();
        let base = o.get("byteOffset").map(|v| v.to_number()).unwrap_or(0.0).max(0.0) as usize;
        let len = o.get("byteLength").map(|v| v.to_number()).unwrap_or(0.0).max(0.0) as usize;
        (buffer, base, len)
    };
    let at = at.to_number();
    if !at.is_finite() || at < 0.0 {
        return None;
    }
    let at = at as usize;
    if at + width > len {
        return None;
    }
    Some((buffer, base + at))
}

impl<'a> Interpreter<'a> {
    pub(crate) fn install_typed_arrays(&mut self) {
        for kind in [
            "Uint8Array",
            "Int8Array",
            "Uint8ClampedArray",
            "Uint16Array",
            "Int16Array",
            "Uint32Array",
            "Int32Array",
            "Float32Array",
            "Float64Array",
            "BigInt64Array",
            "BigUint64Array",
        ] {
            let kind_name = kind.to_string();
            // The constructor, so a shared view can carry its prototype and
            // `view instanceof Int32Array` answers. Filled in below, after the
            // closure that reads it exists.
            let proto_slot: Rc<RefCell<Option<Value>>> = Rc::new(RefCell::new(None));
            let slot = proto_slot.clone();
            let kind_for_view = kind_name.clone();
            let ctor = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, _t, args| {
                let width = bytes_per_element(&kind_name).unwrap_or(1);
                // A view over shared bytes aliases them instead of copying: a
                // store from another view, or another interpreter, must be
                // visible here at once.
                if let Some(Value::Object(buf)) = args.first() {
                    if buf.borrow().class == "SharedArrayBuffer" {
                        let view = super::shared_memory::new_shared_view(&kind_for_view, buf, &args)?;
                        if let Some(Value::Function(f)) = &*slot.borrow() {
                            view.as_object().borrow_mut().proto = Some(fn_proto_get_or_create(f));
                        }
                        return Ok(view);
                    }
                }
                let elems: Vec<Value> = match args.first() {
                    Some(Value::Number(n)) => {
                        vec![element_from_bits_value(&kind_name, 0); (*n).max(0.0) as usize]
                    }
                    // A view over a buffer: reinterpret its bytes little-endian
                    // (platform order) instead of sharing them.
                    Some(Value::Object(o)) if o.borrow().class == "ArrayBuffer" => {
                        let bytes = Value::array(o.borrow().elements.clone());
                        let count = o.borrow().elements.len() / width;
                        (0..count)
                            .map(|i| {
                                let raw = read_value_bytes(&bytes, i * width, width, true).unwrap_or(0);
                                element_from_bits_value(&kind_name, raw)
                            })
                            .collect()
                    }
                    Some(Value::Object(o)) => o
                        .borrow()
                        .elements
                        .iter()
                        .cloned()
                        .map(|v| coerce_typed_element(&kind_name, v))
                        .collect::<crate::error::Result<Vec<Value>>>()?,
                    _ => Vec::new(),
                };
                Ok(make_typed(&kind_name, elems))
            }))));
            *proto_slot.borrow_mut() = Some(ctor.clone());
            if let Value::Function(f) = &ctor {
                set_fn_prop(f, "BYTES_PER_ELEMENT", Value::Number(bytes_per_element(kind).unwrap_or(1) as f64));
                // Typed arrays are dense arrays with a typed class, so the
                // generic array methods that only read their receiver belong on
                // their prototype (they lost the array branch when Array's
                // methods moved to one generic function per name).
                let canonical = fn_proto_get_or_create(f);
                for name in TYPED_ARRAY_METHODS {
                    canonical.as_object().borrow_mut().set(name, proto_array_method(*name));
                }
            }
            self.global.borrow_mut().define(kind.to_string(), ctor);
        }

        let buffer_ctor = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, args| {
            let n = args.first().map(|v| v.to_number()).unwrap_or(0.0).max(0.0) as usize;
            let buf = Value::array((0..n).map(|_| Value::Number(0.0)).collect());
            let mut o = buf.as_object().borrow_mut();
            o.class = "ArrayBuffer".to_string();
            // Bytes live in `elements`, but an ArrayBuffer is not an array: a
            // plain array would shadow its own `slice` method below.
            o.is_array = false;
            o.set("byteLength", Value::Number(n as f64));
            // `slice(start, end)` copies a byte range into a new buffer.
            o.set(
                "slice",
                Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, this, a| {
                    let Value::Object(src) = &this else {
                        return Ok(Value::array(Vec::new()));
                    };
                    let len = src.borrow().elements.len() as i64;
                    let mut start = a.first().map(|v| v.to_number() as i64).unwrap_or(0);
                    if start < 0 {
                        start = (len + start).max(0);
                    }
                    let mut end = a.get(1).map(|v| v.to_number() as i64).unwrap_or(len);
                    if end < 0 {
                        end = (len + end).max(0);
                    }
                    let start = start.min(len) as usize;
                    let end = end.min(len).max(start as i64) as usize;
                    let out = Value::array(src.borrow().elements[start..end].to_vec());
                    {
                        let mut o = out.as_object().borrow_mut();
                        o.class = "ArrayBuffer".to_string();
                        o.is_array = false;
                        o.set("byteLength", Value::Number((end - start) as f64));
                    }
                    Ok(out)
                })))),
            );
            drop(o);
            Ok(buf)
        }))));
        if let Value::Function(f) = &buffer_ctor {
            set_fn_prop(
                f,
                "isView",
                Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
                    Ok(Value::Bool(match a.first() {
                        Some(Value::Object(o)) => {
                            let class = o.borrow().class.clone();
                            class == "DataView" || bytes_per_element(&class).is_some()
                        }
                        _ => false,
                    }))
                })))),
            );
        }
        self.global.borrow_mut().define("ArrayBuffer".to_string(), buffer_ctor);

        let data_view_ctor = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, args| {
            let buffer = args.first().cloned().unwrap_or(Value::Undefined);
            let total = match &buffer {
                Value::Object(o) if is_array_buffer(&buffer) => o.borrow().elements.len(),
                _ => 0,
            };
            let base = args.get(1).map(|v| v.to_number()).unwrap_or(0.0).max(0.0) as usize;
            let len = args
                .get(2)
                .map(|v| v.to_number().max(0.0) as usize)
                .unwrap_or_else(|| total.saturating_sub(base));
            let view = Value::object();
            let mut o = view.as_object().borrow_mut();
            o.class = "DataView".to_string();
            o.set("buffer", buffer.clone());
            o.set("byteOffset", Value::Number(base as f64));
            o.set("byteLength", Value::Number(len as f64));
            for (name, class) in [
                ("getUint8", "Uint8Array"),
                ("getInt8", "Int8Array"),
                ("getUint16", "Uint16Array"),
                ("getInt16", "Int16Array"),
                ("getUint32", "Uint32Array"),
                ("getInt32", "Int32Array"),
                ("getFloat32", "Float32Array"),
                ("getFloat64", "Float64Array"),
                ("getBigInt64", "BigInt64Array"),
                ("getBigUint64", "BigUint64Array"),
            ] {
                let class = class.to_string();
                let width = bytes_per_element(&class).unwrap_or(1);
                o.set(
                    name,
                    Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, this, a| {
                        let at = a.first().cloned().unwrap_or(Value::Number(0.0));
                        let le = a.get(1).map(|v| v.is_truthy()).unwrap_or(false);
                        let (buffer, pos) =
                            view_slice(&this, &at, width).ok_or_else(|| Error::new(RANGE_ERR))?;
                        let raw = read_value_bytes(&buffer, pos, width, le)
                            .ok_or_else(|| Error::new(RANGE_ERR))?;
                        Ok(element_from_bits_value(&class, raw))
                    })))),
                );
            }
            for (name, class) in [
                ("setUint8", "Uint8Array"),
                ("setInt8", "Int8Array"),
                ("setUint16", "Uint16Array"),
                ("setInt16", "Int16Array"),
                ("setUint32", "Uint32Array"),
                ("setInt32", "Int32Array"),
                ("setFloat32", "Float32Array"),
                ("setFloat64", "Float64Array"),
                ("setBigInt64", "BigInt64Array"),
                ("setBigUint64", "BigUint64Array"),
            ] {
                let class = class.to_string();
                let width = bytes_per_element(&class).unwrap_or(1);
                o.set(
                    name,
                    Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, this, a| {
                        let at = a.first().cloned().unwrap_or(Value::Number(0.0));
                        let value = a.get(1).cloned().unwrap_or(Value::Undefined);
                        let le = a.get(2).map(|v| v.is_truthy()).unwrap_or(false);
                        let (buffer, pos) =
                            view_slice(&this, &at, width).ok_or_else(|| Error::new(RANGE_ERR))?;
                        let raw = bits_from_value(&class, &value)?;
                        if !write_value_bytes(&buffer, pos, width, le, raw) {
                            return Err(Error::new(RANGE_ERR));
                        }
                        Ok(Value::Undefined)
                    })))),
                );
            }
            drop(o);
            Ok(view)
        }))));
        self.global.borrow_mut().define("DataView".to_string(), data_view_ctor);

        self.install_shared_memory();
    }
}
