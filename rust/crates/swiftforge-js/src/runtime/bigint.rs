//! The `BigInt` value in the language: its operators, its literal, the
//! `BigInt()` conversion and its two static methods.
//!
//! The integer itself lives in `swiftforge-js-bigint`; this module holds the
//! rules a page sees, so a mixed operand is refused in one place (ADR 0067).
//! JavaScript makes `1n + 1` a `TypeError`, `1n / 0n` a `RangeError`, and
//! `1n == 1` true, and those three are what a page's feature checks read.

use std::rc::Rc;

use swiftforge_js_bigint::BigInt;

use crate::ast::{BinaryOp, UnaryOp};
use crate::error::{Error, Result};
use crate::runtime::{fn_proto_get_or_create, gc, set_fn_prop, Interpreter};
use crate::value::{Function, Value};

fn type_error(msg: &str) -> Error {
    Error::new(format!("TypeError: {msg}"))
}

fn range_error(msg: &str) -> Error {
    Error::new(format!("RangeError: {msg}"))
}

/// The value of a BigInt literal. The lexer already checked the digits, so a
/// failure here cannot happen for parsed source; it answers zero rather than
/// panicking if it ever did.
pub(crate) fn literal(text: &str) -> Value {
    let (radix, body) = match text.get(..2) {
        Some("0x") | Some("0X") => (16, &text[2..]),
        Some("0o") | Some("0O") => (8, &text[2..]),
        Some("0b") | Some("0B") => (2, &text[2..]),
        _ => (10, text),
    };
    let value = BigInt::parse(body, radix).unwrap_or_else(BigInt::zero);
    Value::BigInt(Rc::new(value))
}

/// `Object(1n)`: a page's boxed BigInt. The primitive sits in the object's box
/// (the slot `new Number(2)` uses), so an operator reads it back and
/// `Object.prototype.toString` reports `BigInt` from the object's class. The
/// box's prototype is `BigInt.prototype`, so `getPrototypeOf` and `instanceof`
/// answer the same object a page could name.
pub(crate) fn boxed(it: &dyn crate::runtime::native::NativeHost, big: &Rc<BigInt>) -> Value {
    let obj = Value::object();
    {
        let mut o = obj.as_object().borrow_mut();
        o.class = "BigInt".to_string();
        o.boxed = Some(Value::BigInt(big.clone()));
    }
    if let Some(Value::Function(ctor)) = it.global().borrow().get("BigInt") {
        let proto = fn_proto_get_or_create(&ctor);
        obj.as_object().borrow_mut().proto = Some(proto);
    }
    obj
}

/// The `[[PrimitiveValue]]` of a `BigInt.prototype` method's receiver: the
/// primitive itself, or the value a boxed `Object(1n)` holds.
fn this_bigint(this: &Value) -> Result<Rc<BigInt>> {
    let held = match this {
        Value::BigInt(big) => Some(big.clone()),
        Value::Object(o) => match o.borrow().boxed.clone() {
            Some(Value::BigInt(big)) => Some(big),
            _ => None,
        },
        _ => None,
    };
    held.ok_or_else(|| type_error("BigInt.prototype method called on an incompatible receiver"))
}

/// `BigInt.prototype.toString(radix)`, which `toLocaleString` reuses: the
/// digits of the value in that radix, decimal when none is asked for.
fn to_string_method() -> Value {
    Value::Function(gc::function(Function::Native(Box::new(|_i, this, a| {
        let big = this_bigint(&this)?;
        let radix = a.first().map(|v| v.to_number()).unwrap_or(10.0);
        if !(2.0..=36.0).contains(&radix) || radix.fract() != 0.0 {
            return Err(range_error("toString() radix must be between 2 and 36"));
        }
        Ok(Value::string(
            big.to_string_radix(radix as u32)
                .unwrap_or_else(|| String::from("0")),
        ))
    }))))
}

/// `BigInt.prototype.valueOf`: the primitive a boxed `Object(1n)` holds, or the
/// primitive it was called on.
fn value_of_method() -> Value {
    Value::Function(gc::function(Function::Native(Box::new(|_i, this, _a| {
        Ok(Value::BigInt(this_bigint(&this)?))
    }))))
}

fn as_bigint(v: &Value) -> Option<&BigInt> {
    match v {
        Value::BigInt(b) => Some(b),
        _ => None,
    }
}

/// A string read as a BigInt's digits, the way `BigInt("…")` and `1n == "1"`
/// read it: surrounding space is ignored, an empty string is zero, and the
/// three radix prefixes are honoured.
pub(crate) fn parse_string_bigint(raw: &str) -> Result<BigInt> {
    let s = raw.trim();
    if s.is_empty() {
        return Ok(BigInt::zero());
    }
    let (sign, body) = match s.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", s.strip_prefix('+').unwrap_or(s)),
    };
    let (radix, digits) = match body.get(..2) {
        Some("0x") | Some("0X") => (16, &body[2..]),
        Some("0o") | Some("0O") => (8, &body[2..]),
        Some("0b") | Some("0B") => (2, &body[2..]),
        _ => (10, body),
    };
    BigInt::parse(&format!("{sign}{digits}"), radix)
        .ok_or_else(|| Error::new("SyntaxError: Cannot convert this string to a BigInt"))
}

/// The BigInt a conversion names. A number with a fraction, an `NaN`, an
/// infinity or an object is refused the way JS refuses it.
pub(crate) fn to_bigint(v: &Value) -> Result<BigInt> {
    match v {
        Value::BigInt(b) => Ok((**b).clone()),
        Value::Number(n) => BigInt::from_f64(*n).ok_or_else(|| {
            range_error("The number cannot be converted to a BigInt because it is not an integer")
        }),
        Value::String(s) => parse_string_bigint(s),
        Value::Bool(b) => Ok(if *b { BigInt::one() } else { BigInt::zero() }),
        Value::Undefined | Value::Null => {
            Err(type_error("Cannot convert undefined or null to a BigInt"))
        }
        _ => Err(type_error("Cannot convert an object to a BigInt")),
    }
}

/// Whether the two values are the number with the same value; `1n == 1` holds
/// and `1n == 1.5` does not.
pub(crate) fn bigint_equals_number(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::BigInt(big), Value::Number(n)) | (Value::Number(n), Value::BigInt(big)) => {
            BigInt::from_f64(*n).is_some_and(|n| n == **big)
        }
        _ => false,
    }
}

fn bigint_result(value: BigInt) -> Result<Value> {
    Ok(Value::BigInt(Rc::new(value)))
}

/// Compare a BigInt with a number, exactly: a fraction is compared against the
/// integer it sits between, not against its rounded form.
fn compare_with_number(big: &BigInt, n: f64) -> Option<std::cmp::Ordering> {
    use std::cmp::Ordering;
    if n.is_nan() {
        return None;
    }
    if n.is_infinite() {
        return Some(if n > 0.0 { Ordering::Less } else { Ordering::Greater });
    }
    if let Some(exact) = BigInt::from_f64(n) {
        return Some(big.cmp(&exact));
    }
    let floor = n.floor();
    match BigInt::from_f64(floor).map(|f| big.cmp(&f)) {
        Some(Ordering::Equal) => Some(if n > floor {
            Ordering::Less
        } else {
            Ordering::Greater
        }),
        Some(other) => Some(other),
        None => None,
    }
}

/// The answer of a relational operator, or `None` for an unordered pair.
fn compare(l: &Value, r: &Value) -> Option<std::cmp::Ordering> {
    match (l, r) {
        (Value::BigInt(a), Value::BigInt(b)) => Some(a.cmp(b)),
        (Value::BigInt(a), Value::Number(n)) => compare_with_number(a, *n),
        (Value::Number(n), Value::BigInt(b)) => compare_with_number(b, *n).map(|o| o.reverse()),
        (Value::BigInt(a), Value::String(s)) => {
            parse_string_bigint(s).ok().map(|b| a.as_ref().cmp(&b))
        }
        (Value::String(s), Value::BigInt(b)) => {
            parse_string_bigint(s).ok().map(|a| a.cmp(b.as_ref()))
        }
        _ => None,
    }
}

fn loose_equals(l: &Value, r: &Value) -> bool {
    match (l, r) {
        (Value::BigInt(a), Value::BigInt(b)) => a == b,
        (Value::BigInt(_), Value::Number(_)) | (Value::Number(_), Value::BigInt(_)) => {
            bigint_equals_number(l, r)
        }
        (Value::BigInt(a), Value::String(s)) | (Value::String(s), Value::BigInt(a)) => {
            parse_string_bigint(s).is_ok_and(|b| **a == b)
        }
        _ => l.loose_eq(r),
    }
}

/// The BigInt rules for an operator. `None` when neither operand is a BigInt,
/// so the caller runs the number path unchanged.
pub(crate) fn binary(op: BinaryOp, l: &Value, r: &Value) -> Option<Result<Value>> {
    // `in` and `instanceof` read the left operand as a key or an object, not as
    // a number, so they keep their own path.
    if matches!(op, BinaryOp::In | BinaryOp::InstanceOf) {
        return None;
    }
    let left = as_bigint(l);
    let right = as_bigint(r);
    if left.is_none() && right.is_none() {
        return None;
    }
    Some(match op {
        // A string on either side concatenates, as `+` always does.
        BinaryOp::Add
            if matches!(l, Value::String(_)) || matches!(r, Value::String(_)) =>
        {
            Ok(Value::string(format!("{}{}", l.to_string(), r.to_string())))
        }
        BinaryOp::EqEq => Ok(Value::Bool(loose_equals(l, r))),
        BinaryOp::NotEq => Ok(Value::Bool(!loose_equals(l, r))),
        BinaryOp::EqEqEq => Ok(Value::Bool(l.strict_eq(r))),
        BinaryOp::NotEqEq => Ok(Value::Bool(!l.strict_eq(r))),
        BinaryOp::Lt => Ok(Value::Bool(matches!(compare(l, r), Some(std::cmp::Ordering::Less)))),
        BinaryOp::Gt => Ok(Value::Bool(matches!(compare(l, r), Some(std::cmp::Ordering::Greater)))),
        BinaryOp::LtEq => Ok(Value::Bool(matches!(
            compare(l, r),
            Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)
        ))),
        BinaryOp::GtEq => Ok(Value::Bool(matches!(
            compare(l, r),
            Some(std::cmp::Ordering::Greater | std::cmp::Ordering::Equal)
        ))),
        BinaryOp::UShr => Err(type_error(
            "BigInts have no unsigned right shift, use >> instead",
        )),
        _ => {
            let (Some(a), Some(b)) = (left, right) else {
                return Some(Err(type_error(
                    "Cannot mix BigInt and other types, use explicit conversions",
                )));
            };
            arithmetic(op, a, b)
        }
    })
}

fn arithmetic(op: BinaryOp, a: &BigInt, b: &BigInt) -> Result<Value> {
    match op {
        BinaryOp::Add => bigint_result(a.add(b)),
        BinaryOp::Sub => bigint_result(a.sub(b)),
        BinaryOp::Mul => match a.mul(b) {
            Some(v) => bigint_result(v),
            None => Err(range_error("BigInt is too large")),
        },
        BinaryOp::Div | BinaryOp::Mod => match a.div_rem(b) {
            Some((q, r)) => bigint_result(if op == BinaryOp::Div { q } else { r }),
            None => Err(range_error("Division by zero")),
        },
        BinaryOp::Pow => {
            let Some(exp) = b.to_i64().filter(|e| *e >= 0) else {
                return Err(range_error("Exponent must be non-negative"));
            };
            let Ok(exp) = u32::try_from(exp) else {
                return Err(range_error("BigInt is too large"));
            };
            match a.pow(exp) {
                Some(v) => bigint_result(v),
                None => Err(range_error("BigInt is too large")),
            }
        }
        BinaryOp::BitAnd => bigint_result(a.bit_and(b)),
        BinaryOp::BitOr => bigint_result(a.bit_or(b)),
        BinaryOp::BitXor => bigint_result(a.bit_xor(b)),
        BinaryOp::Shl => shift(a, b, true),
        BinaryOp::Shr => shift(a, b, false),
        _ => Err(type_error("this operator does not work on BigInts")),
    }
}

/// A shift whose count is a BigInt. A negative count shifts the other way, as
/// JS defines it, and a count past what a limb list holds is a `RangeError`.
fn shift(a: &BigInt, count: &BigInt, left: bool) -> Result<Value> {
    let negative = count.is_negative();
    let Some(magnitude) = count.abs().to_i64().and_then(|n| u32::try_from(n).ok()) else {
        return Err(range_error("BigInt is too large"));
    };
    let left = left != negative;
    let out = if left { a.shl(magnitude) } else { Some(a.shr(magnitude)) };
    match out {
        Some(v) => bigint_result(v),
        None => Err(range_error("BigInt is too large")),
    }
}

/// The BigInt rules for a unary operator. `None` when the operand is not a
/// BigInt.
pub(crate) fn unary(op: UnaryOp, v: &Value) -> Option<Result<Value>> {
    let Value::BigInt(big) = v else { return None };
    match op {
        UnaryOp::Neg => Some(bigint_result(big.negated())),
        UnaryOp::BitNot => Some(bigint_result(big.bit_not())),
        UnaryOp::Plus => Some(Err(type_error("Cannot convert a BigInt value to a number"))),
        _ => None,
    }
}

impl<'a> Interpreter<'a> {
    /// `BigInt(x)` and its two static methods: `asIntN` and `asUintN`.
    ///
    /// `toString(radix)`, `toLocaleString` and `valueOf` have one implementation
    /// each, on `BigInt.prototype`. A primitive reads them through its member
    /// lookup (`member.rs`), a boxed value through its prototype, so a page
    /// that replaces a method changes both.
    pub(crate) fn install_bigint(&mut self) {
        let ctor = Value::Function(gc::function(Function::Native(Box::new(|i, _t, args| {
            // `BigInt` has no `[[Construct]]`: `new BigInt(1)` is a TypeError
            // even though a plain call converts.
            if i.native_construct() {
                return Err(type_error("BigInt is not a constructor"));
            }
            let v = args.first().cloned().unwrap_or(Value::Undefined);
            // JS makes `BigInt()` with no argument a TypeError, not 0n.
            if matches!(v, Value::Undefined) {
                return Err(type_error("Cannot convert undefined to a BigInt"));
            }
            Ok(Value::BigInt(Rc::new(to_bigint(&v)?)))
        }))));
        if let Value::Function(f) = &ctor {
            for (name, signed) in [("asIntN", true), ("asUintN", false)] {
                set_fn_prop(
                    f,
                    name,
                    Value::Function(gc::function(Function::Native(Box::new(move |_i, _t, a| {
                        let bits = a.first().map(|v| v.to_number()).unwrap_or(0.0);
                        if !bits.is_finite() || bits < 0.0 {
                            return Err(range_error("The bit count must be a positive integer"));
                        }
                        let bits = bits as u32;
                        let value = a.get(1).cloned().unwrap_or(Value::Undefined);
                        let big = to_bigint(&value)?;
                        bigint_result(if signed {
                            big.as_int_n(bits)
                        } else {
                            big.as_uint_n(bits)
                        })
                    })))),
                );
            }
            // `BigInt.prototype`: the object a boxed value inherits from, so
            // `Object.getPrototypeOf(Object(1n)) === BigInt.prototype` and
            // `Object(1n) instanceof BigInt` hold. A primitive reads the same
            // methods through its own member path (`member.rs`).
            let proto = fn_proto_get_or_create(f);
            if let Value::Object(p) = &proto {
                let mut p = p.borrow_mut();
                p.set("toString", to_string_method());
                p.set("toLocaleString", to_string_method());
                p.set("valueOf", value_of_method());
                p.set("constructor", ctor.clone());
            }
        }
        self.global.borrow_mut().define("BigInt".to_string(), ctor);
    }
}
