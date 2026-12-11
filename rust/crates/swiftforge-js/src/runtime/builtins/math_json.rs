use super::*;

thread_local! {
    /// `Math.random`'s state: xorshift64*. A page keys lists by the values it
    /// gets (Svelte's keyed `each` uses `Math.random` for its ids), so a fixed
    /// answer is not a harmless shortcut — it makes every item the same item.
    static RANDOM_STATE: std::cell::Cell<u64> =
        const { std::cell::Cell::new(0x2545_f491_4f6c_dd1d) };
}

/// The next `Math.random()` value: uniform in `[0, 1)` with 53 bits of
/// precision, which is what a JS engine promises.
fn next_random() -> f64 {
    RANDOM_STATE.with(|s| {
        let mut x = s.get();
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        s.set(x);
        let v = x.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 11;
        (v as f64) / (1u64 << 53) as f64
    })
}

impl<'a> Interpreter<'a> {
    pub(crate)     fn install_math(&mut self) {
        let math = Value::object();
        let num1 = |f: fn(f64) -> f64| {
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, _t, a| {
                Ok(Value::Number(f(a.first().map(|v| v.to_number()).unwrap_or(0.0))))
            }))))
        };
        math.as_object().borrow_mut().set("floor", num1(f64::floor));
        math.as_object().borrow_mut().set("ceil", num1(f64::ceil));
        math.as_object().borrow_mut().set("round", num1(f64::round));
        math.as_object().borrow_mut().set(
            "max",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
                let m = a.iter().map(|v| v.to_number()).fold(f64::NEG_INFINITY, f64::max);
                Ok(Value::Number(m))
            })))),
        );
        math.as_object().borrow_mut().set(
            "min",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
                let m = a.iter().map(|v| v.to_number()).fold(f64::INFINITY, f64::min);
                Ok(Value::Number(m))
            })))),
        );
        math.as_object().borrow_mut().set("pow", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| { let base = a.first().map(|v| v.to_number()).unwrap_or(0.0); let exp = a.get(1).map(|v| v.to_number()).unwrap_or(1.0); Ok(Value::Number(base.powf(exp))) })))));
        math.as_object().borrow_mut().set("imul", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i,_t,a| { let x=(a.first().map(|v|v.to_number()).unwrap_or(0.0) as i32); let y=(a.get(1).map(|v|v.to_number()).unwrap_or(0.0) as i32); Ok(Value::Number(x.wrapping_mul(y) as f64)) })))));
        math.as_object().borrow_mut().set("log", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i,_t,a| Ok(Value::Number(a.first().map(|v|v.to_number()).unwrap_or(0.0).ln())))))));
        math.as_object().borrow_mut().set("sqrt", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i,_t,a| Ok(Value::Number(a.first().map(|v|v.to_number()).unwrap_or(0.0).sqrt())))))));
        math.as_object().borrow_mut().set("abs", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i,_t,a| Ok(Value::Number(a.first().map(|v|v.to_number()).unwrap_or(0.0).abs())))))));
        math.as_object().borrow_mut().set("trunc", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i,_t,a| Ok(Value::Number(a.first().map(|v|v.to_number()).unwrap_or(0.0).trunc())))))));
        math.as_object().borrow_mut().set("random", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i,_t,_a| Ok(Value::Number(next_random())))))));
        math.as_object().borrow_mut().set("sign", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i,_t,a| { let x=a.first().map(|v|v.to_number()).unwrap_or(0.0); Ok(Value::Number(if x>0.0{1.0}else if x<0.0{-1.0}else{0.0})) })))));
        math.as_object().borrow_mut().set("sin", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i,_t,a| Ok(Value::Number(a.first().map(|v|v.to_number()).unwrap_or(0.0).sin())))))));
        math.as_object().borrow_mut().set("cos", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i,_t,a| Ok(Value::Number(a.first().map(|v|v.to_number()).unwrap_or(0.0).cos())))))));
        math.as_object().borrow_mut().set("tan", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i,_t,a| Ok(Value::Number(a.first().map(|v|v.to_number()).unwrap_or(0.0).tan())))))));
        math.as_object().borrow_mut().set("exp", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i,_t,a| Ok(Value::Number(a.first().map(|v|v.to_number()).unwrap_or(0.0).exp())))))));
        math.as_object().borrow_mut().set("log2", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i,_t,a| Ok(Value::Number(a.first().map(|v|v.to_number()).unwrap_or(0.0).log2())))))));
        math.as_object().borrow_mut().set("log10", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i,_t,a| Ok(Value::Number(a.first().map(|v|v.to_number()).unwrap_or(0.0).log10())))))));
        math.as_object().borrow_mut().set("cbrt", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i,_t,a| Ok(Value::Number(a.first().map(|v|v.to_number()).unwrap_or(0.0).cbrt())))))));
        math.as_object().borrow_mut().set("hypot", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i,_t,a| {
            let m = a.iter().map(|v| v.to_number()).fold(0.0, |acc, x| acc + x*x).sqrt();
            Ok(Value::Number(m))
        })))));
        math.as_object().borrow_mut().set("clamp", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i,_t,a| {
            let v = a.first().map(|v| v.to_number()).unwrap_or(0.0);
            let min = a.get(1).map(|v| v.to_number()).unwrap_or(f64::NEG_INFINITY);
            let max = a.get(2).map(|v| v.to_number()).unwrap_or(f64::INFINITY);
            Ok(Value::Number(v.clamp(min, max)))
        })))));
        // Remaining single-argument Math functions the Speedometer bundles use
        // (`Math.log1p` in the perf dashboard's segmentation, the rest in the
        // charts' geometry).
        math.as_object().borrow_mut().set("log1p", num1(f64::ln_1p));
        math.as_object().borrow_mut().set("expm1", num1(f64::exp_m1));
        math.as_object().borrow_mut().set("asin", num1(f64::asin));
        math.as_object().borrow_mut().set("acos", num1(f64::acos));
        math.as_object().borrow_mut().set("atan", num1(f64::atan));
        math.as_object().borrow_mut().set("atan2", Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
            let y = a.first().map(|v| v.to_number()).unwrap_or(0.0);
            let x = a.get(1).map(|v| v.to_number()).unwrap_or(0.0);
            Ok(Value::Number(y.atan2(x)))
        })))));
        math.as_object().borrow_mut().set("PI", Value::Number(std::f64::consts::PI));
        math.as_object().borrow_mut().set("E", Value::Number(std::f64::consts::E));
        math.as_object().borrow_mut().set("LN2", Value::Number(std::f64::consts::LN_2));
        math.as_object().borrow_mut().set("LN10", Value::Number(std::f64::consts::LN_10));
        math.as_object().borrow_mut().set("LOG2E", Value::Number(std::f64::consts::LOG2_E));
        math.as_object().borrow_mut().set("LOG10E", Value::Number(std::f64::consts::LOG10_E));
        math.as_object().borrow_mut().set("SQRT2", Value::Number(std::f64::consts::SQRT_2));
        math.as_object().borrow_mut().set("SQRT1_2", Value::Number(std::f64::consts::FRAC_1_SQRT_2));
        // clz32: count leading zero bits of ToUint32(x). React's scheduler
        // relies on this (via `31 - Math.clz32`) to walk lane bitmasks; a
        // missing/incorrect implementation makes its loops spin forever.
        math.as_object().borrow_mut().set(
            "clz32",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
                let x = a.first().map(|v| v.to_number()).unwrap_or(0.0);
                // ToUint32: wrap modulo 2^32 (and map NaN to 0).
                let u = if x.is_finite() {
                    (x.trunc() as i64 as u64 & 0xFFFF_FFFF) as u32
                } else {
                    0
                };
                Ok(Value::Number(u.leading_zeros() as f64))
            })))),
        );
        self.global.borrow_mut().define("Math".to_string(), math);
    }

    pub(crate)     fn install_json(&mut self) {
        let json = Value::object();
        json.as_object().borrow_mut().set(
            "stringify",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
                let v = a.first().cloned().unwrap_or(Value::Undefined);
                if crate::runtime::json::json_holds_bigint(&v) {
                    return Err(Error::new("TypeError: Do not know how to serialize a BigInt"));
                }
                Ok(Value::string(json_stringify(&v)))
            })))),
        );
        json.as_object().borrow_mut().set(
            "parse",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
                let s = a.first().map(|v| v.to_string()).unwrap_or_default();
                Ok(json_parse(&s))
            })))),
        );
        self.global.borrow_mut().define("JSON".to_string(), json);
    }
}
