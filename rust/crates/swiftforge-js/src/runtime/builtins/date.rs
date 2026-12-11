//! `Date`: the constructor, its statics, and the prototype's getters and
//! setters. Each prototype method is a thin closure over the time value the
//! instance carries in `__timeValue`, so the tables below name the one
//! calendar part it answers or rewrites.

use super::*;

/// Milliseconds since the Unix epoch: the value of `Date.now()`, and of a
/// `new Date()` with no argument.
fn date_now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as f64
}

/// One argument of a `Date`/`Date.UTC` field list, converted with
/// `ToNumber`, or `default` when the call omitted it.
fn date_arg(args: &[Value], index: usize, default: f64) -> f64 {
    args.get(index).map(|v| v.to_number()).unwrap_or(default)
}

/// The constructor's answer, as a `Date` object or — with no `new` — the
/// current time as a string. The clock itself: `new Date()`, `new Date(value)`
/// and `new Date(year, month, day, hours, minutes, seconds, ms)`.
fn date_constructor() -> Rc<Function> {
    crate::runtime::gc::function(Function::Native(Box::new(|_it, this, args| {
        // Called as a function (without new): the current date string.
        if this.type_of() != "object" || !matches!(this, Value::Object(_)) {
            return Ok(Value::string(date_to_string(date_now_ms())));
        }
        let time_ms = date_time_value(&args);
        let obj = Value::object();
        if let Value::Object(o) = &obj {
            o.borrow_mut().set("__timeValue", Value::Number(time_ms));
            // No `proto` of its own: the class resolves to the
            // constructor's canonical `Date.prototype`.
            o.borrow_mut().class = "Date".to_string();
        }
        Ok(obj)
    })))
}

/// The time value the constructor stores: no argument is the clock, one
/// argument is a time value or a date string, several are calendar fields read
/// as UTC.
fn date_time_value(args: &[Value]) -> f64 {
    if args.is_empty() {
        return date_now_ms();
    }
    if args.len() == 1 {
        return match &args[0] {
            Value::Number(n) if n.is_finite() => *n,
            Value::String(s) => parse_date_string(s),
            arg => arg.to_number(),
        };
    }
    utc_date_to_ms(
        date_arg(args, 0, 0.0),
        date_arg(args, 1, 0.0),
        date_arg(args, 2, 1.0),
        date_arg(args, 3, 0.0),
        date_arg(args, 4, 0.0),
        date_arg(args, 5, 0.0),
        date_arg(args, 6, 0.0),
    )
}

/// The time value `this` carries, or `None` when it carries none (a primitive
/// receiver, or an object without the slot).
fn time_value_of(this: &Value) -> Option<f64> {
    let Value::Object(o) = this else { return None };
    let obj = o.borrow();
    match obj.get("__timeValue") {
        Some(&Value::Number(t)) => Some(t),
        _ => None,
    }
}

/// The time value `this` carries, or NaN — what a getter answers for a
/// receiver that is not a valid Date.
fn this_time_value(this: &Value) -> f64 {
    time_value_of(this).unwrap_or(f64::NAN)
}

/// A getter over the time value: NaN when `this` has none or carries a
/// non-finite value, otherwise `part(time_value)`.
fn time_getter(this: &Value, part: fn(f64) -> f64) -> Value {
    let t = this_time_value(this);
    if t.is_finite() {
        Value::Number(part(t))
    } else {
        Value::Number(f64::NAN)
    }
}

/// A setter over the time value: a receiver with no finite time stores
/// nothing and answers NaN, otherwise `compute(old time)` is stored and
/// answered.
fn time_setter(this: &Value, compute: impl Fn(f64) -> f64) -> Value {
    let Value::Object(o) = this else {
        return Value::Number(f64::NAN);
    };
    let t = this_time_value(this);
    if !t.is_finite() {
        return Value::Number(f64::NAN);
    }
    let new_ms = compute(t);
    o.borrow_mut().set("__timeValue", Value::Number(new_ms));
    Value::Number(new_ms)
}

/// The getters, local time first and then UTC, in the prototype's order.
/// Each entry names the method and the calendar part it answers.
const DATE_GETTERS: [(&str, fn(f64) -> f64); 16] = [
    ("getFullYear", ms_to_local_year),
    ("getMonth", ms_to_local_month),
    ("getDate", ms_to_local_date),
    ("getDay", ms_to_local_day),
    ("getHours", ms_to_local_hours),
    ("getMinutes", ms_to_local_minutes),
    ("getSeconds", ms_to_local_seconds),
    ("getMilliseconds", ms_to_local_milliseconds),
    ("getUTCFullYear", ms_to_utc_year),
    ("getUTCMonth", ms_to_utc_month),
    ("getUTCDate", ms_to_utc_date),
    ("getUTCDay", ms_to_utc_day),
    ("getUTCHours", ms_to_utc_hours),
    ("getUTCMinutes", ms_to_utc_minutes),
    ("getUTCSeconds", ms_to_utc_seconds),
    ("getUTCMilliseconds", ms_to_utc_milliseconds),
];

/// The setters, local time first and then UTC, in the prototype's order.
/// Each entry rewrites its fields over the old time value.
const DATE_SETTERS: [(&str, fn(f64, &[Value]) -> f64); 14] = [
    ("setFullYear", |t, a| {
        let year = date_arg(a, 0, 0.0);
        let month = date_arg(a, 1, ms_to_local_month(t));
        let day = date_arg(a, 2, ms_to_local_date(t));
        local_date_to_ms(
            year,
            month,
            day,
            ms_to_local_hours(t),
            ms_to_local_minutes(t),
            ms_to_local_seconds(t),
            ms_to_local_milliseconds(t),
        )
    }),
    ("setMonth", |t, a| {
        let month = date_arg(a, 0, 0.0);
        let day = date_arg(a, 1, ms_to_local_date(t));
        local_date_to_ms(
            ms_to_local_year(t),
            month,
            day,
            ms_to_local_hours(t),
            ms_to_local_minutes(t),
            ms_to_local_seconds(t),
            ms_to_local_milliseconds(t),
        )
    }),
    ("setDate", |t, a| {
        let day = date_arg(a, 0, 1.0);
        local_date_to_ms(
            ms_to_local_year(t),
            ms_to_local_month(t),
            day,
            ms_to_local_hours(t),
            ms_to_local_minutes(t),
            ms_to_local_seconds(t),
            ms_to_local_milliseconds(t),
        )
    }),
    ("setHours", |t, a| {
        let hours = date_arg(a, 0, 0.0);
        let minutes = date_arg(a, 1, ms_to_local_minutes(t));
        let seconds = date_arg(a, 2, ms_to_local_seconds(t));
        let ms = date_arg(a, 3, ms_to_local_milliseconds(t));
        local_date_to_ms(
            ms_to_local_year(t),
            ms_to_local_month(t),
            ms_to_local_date(t),
            hours,
            minutes,
            seconds,
            ms,
        )
    }),
    ("setMinutes", |t, a| {
        let minutes = date_arg(a, 0, 0.0);
        let seconds = date_arg(a, 1, ms_to_local_seconds(t));
        let ms = date_arg(a, 2, ms_to_local_milliseconds(t));
        local_date_to_ms(
            ms_to_local_year(t),
            ms_to_local_month(t),
            ms_to_local_date(t),
            ms_to_local_hours(t),
            minutes,
            seconds,
            ms,
        )
    }),
    ("setSeconds", |t, a| {
        let seconds = date_arg(a, 0, 0.0);
        let ms = date_arg(a, 1, ms_to_local_milliseconds(t));
        local_date_to_ms(
            ms_to_local_year(t),
            ms_to_local_month(t),
            ms_to_local_date(t),
            ms_to_local_hours(t),
            ms_to_local_minutes(t),
            seconds,
            ms,
        )
    }),
    ("setMilliseconds", |t, a| {
        let ms = date_arg(a, 0, 0.0);
        local_date_to_ms(
            ms_to_local_year(t),
            ms_to_local_month(t),
            ms_to_local_date(t),
            ms_to_local_hours(t),
            ms_to_local_minutes(t),
            ms_to_local_seconds(t),
            ms,
        )
    }),
    ("setUTCFullYear", |t, a| {
        let year = date_arg(a, 0, 0.0);
        let month = date_arg(a, 1, ms_to_utc_month(t));
        let day = date_arg(a, 2, ms_to_utc_date(t));
        utc_date_to_ms(
            year,
            month,
            day,
            ms_to_utc_hours(t),
            ms_to_utc_minutes(t),
            ms_to_utc_seconds(t),
            ms_to_utc_milliseconds(t),
        )
    }),
    ("setUTCMonth", |t, a| {
        let month = date_arg(a, 0, 0.0);
        let day = date_arg(a, 1, ms_to_utc_date(t));
        utc_date_to_ms(
            ms_to_utc_year(t),
            month,
            day,
            ms_to_utc_hours(t),
            ms_to_utc_minutes(t),
            ms_to_utc_seconds(t),
            ms_to_utc_milliseconds(t),
        )
    }),
    ("setUTCDate", |t, a| {
        let day = date_arg(a, 0, 1.0);
        utc_date_to_ms(
            ms_to_utc_year(t),
            ms_to_utc_month(t),
            day,
            ms_to_utc_hours(t),
            ms_to_utc_minutes(t),
            ms_to_utc_seconds(t),
            ms_to_utc_milliseconds(t),
        )
    }),
    ("setUTCHours", |t, a| {
        let hours = date_arg(a, 0, 0.0);
        let minutes = date_arg(a, 1, ms_to_utc_minutes(t));
        let seconds = date_arg(a, 2, ms_to_utc_seconds(t));
        let ms = date_arg(a, 3, ms_to_utc_milliseconds(t));
        utc_date_to_ms(
            ms_to_utc_year(t),
            ms_to_utc_month(t),
            ms_to_utc_date(t),
            hours,
            minutes,
            seconds,
            ms,
        )
    }),
    ("setUTCMinutes", |t, a| {
        let minutes = date_arg(a, 0, 0.0);
        let seconds = date_arg(a, 1, ms_to_utc_seconds(t));
        let ms = date_arg(a, 2, ms_to_utc_milliseconds(t));
        utc_date_to_ms(
            ms_to_utc_year(t),
            ms_to_utc_month(t),
            ms_to_utc_date(t),
            ms_to_utc_hours(t),
            minutes,
            seconds,
            ms,
        )
    }),
    ("setUTCSeconds", |t, a| {
        let seconds = date_arg(a, 0, 0.0);
        let ms = date_arg(a, 1, ms_to_utc_milliseconds(t));
        utc_date_to_ms(
            ms_to_utc_year(t),
            ms_to_utc_month(t),
            ms_to_utc_date(t),
            ms_to_utc_hours(t),
            ms_to_utc_minutes(t),
            seconds,
            ms,
        )
    }),
    ("setUTCMilliseconds", |t, a| {
        let ms = date_arg(a, 0, 0.0);
        utc_date_to_ms(
            ms_to_utc_year(t),
            ms_to_utc_month(t),
            ms_to_utc_date(t),
            ms_to_utc_hours(t),
            ms_to_utc_minutes(t),
            ms_to_utc_seconds(t),
            ms,
        )
    }),
];

/// One prototype property whose closure answers the value the function
/// returns.
fn set_proto_method(proto: &Value, name: &str, method: Function) {
    proto
        .as_object()
        .borrow_mut()
        .set(name, Value::Function(crate::runtime::gc::function(method)));
}

/// `Date.now`, `Date.parse` and `Date.UTC`, as own properties of the
/// constructor.
fn install_date_statics(date_ctor: &Value) {
    let Value::Function(f) = date_ctor else { return };
    set_fn_prop(
        f,
        "now",
        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
            |_i, _t, _a| Ok(Value::Number(date_now_ms())),
        )))),
    );
    set_fn_prop(
        f,
        "parse",
        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
            |_i, _t, a| {
                let s = a.first().map(|v| v.to_string()).unwrap_or_default();
                Ok(Value::Number(parse_date_string(&s)))
            },
        )))),
    );
    set_fn_prop(
        f,
        "UTC",
        Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
            |_i, _t, a| {
                Ok(Value::Number(utc_date_to_ms(
                    date_arg(&a, 0, 0.0),
                    date_arg(&a, 1, 0.0),
                    date_arg(&a, 2, 1.0),
                    date_arg(&a, 3, 0.0),
                    date_arg(&a, 4, 0.0),
                    date_arg(&a, 5, 0.0),
                    date_arg(&a, 6, 0.0),
                )))
            },
        )))),
    );
}

/// `getTime`, `setTime`, `toString`, `toISOString`, `toUTCString` and
/// `valueOf`: the methods that read or write the whole time value.
fn install_date_time_methods(proto: &Value) {
    set_proto_method(proto, "getTime", Function::Native(Box::new(|_i, this, _a| {
        Ok(Value::Number(this_time_value(&this)))
    })));
    set_proto_method(proto, "setTime", Function::Native(Box::new(|_i, this, a| {
        let time = a.first().map(|v| v.to_number()).unwrap_or(f64::NAN);
        if let Value::Object(o) = &this {
            o.borrow_mut().set("__timeValue", Value::Number(time));
        }
        Ok(Value::Number(time))
    })));
    set_proto_method(proto, "toString", Function::Native(Box::new(|_i, this, _a| {
        Ok(match time_value_of(&this) {
            Some(t) => Value::string(date_to_string(t)),
            None => Value::string("Invalid Date"),
        })
    })));
    set_proto_method(proto, "toISOString", Function::Native(Box::new(|_i, this, _a| {
        Ok(match time_value_of(&this) {
            Some(t) if t.is_finite() => Value::string(ms_to_iso_string(t)),
            _ => Value::string("Invalid Date"),
        })
    })));
    set_proto_method(proto, "toUTCString", Function::Native(Box::new(|_i, this, _a| {
        Ok(match time_value_of(&this) {
            Some(t) if t.is_finite() => Value::string(ms_to_utc_string(t)),
            _ => Value::string("Invalid Date"),
        })
    })));
    set_proto_method(proto, "valueOf", Function::Native(Box::new(|_i, this, _a| {
        Ok(Value::Number(this_time_value(&this)))
    })));
}

/// The getters, in the table's order.
fn install_date_getters(proto: &Value) {
    for (name, part) in DATE_GETTERS {
        set_proto_method(proto, name, Function::Native(Box::new(move |_i, this, _a| {
            Ok(time_getter(&this, part))
        })));
    }
}

/// The setters, in the table's order.
fn install_date_setters(proto: &Value) {
    for (name, compute) in DATE_SETTERS {
        set_proto_method(proto, name, Function::Native(Box::new(move |_i, this, a| {
            Ok(time_setter(&this, |t| compute(t, &a)))
        })));
    }
}

/// `toLocaleString`, `toLocaleDateString`, `toLocaleTimeString` (one format:
/// the engine has no locale data) and `getTimezoneOffset` (0: the engine reads
/// every Date as UTC, so every receiver answers the same).
fn install_date_locale_and_offset(proto: &Value) {
    for name in ["toLocaleString", "toLocaleDateString", "toLocaleTimeString"] {
        set_proto_method(proto, name, Function::Native(Box::new(|_i, this, _a| {
            Ok(match time_value_of(&this) {
                Some(t) => Value::string(date_to_string(t)),
                None => Value::string("Invalid Date"),
            })
        })));
    }
    set_proto_method(proto, "getTimezoneOffset", Function::Native(Box::new(
        |_i, _this, _a| Ok(Value::Number(0.0)),
    )));
}

impl<'a> Interpreter<'a> {
    pub(crate) fn install_date(&mut self) {
        let date_fn = date_constructor();
        let date_ctor = Value::Function(date_fn.clone());

        install_date_statics(&date_ctor);

        // Date.prototype methods, built straight into the constructor's
        // canonical prototype object: instances inherit from it and
        // `Object.getPrototypeOf(new Date())` is `Date.prototype` itself.
        let proto = fn_proto_get_or_create(&date_fn);
        proto
            .as_object()
            .borrow_mut()
            .set("constructor", date_ctor.clone());

        install_date_time_methods(&proto);
        install_date_getters(&proto);
        install_date_setters(&proto);
        install_date_locale_and_offset(&proto);

        self.global.borrow_mut().define("Date".to_string(), date_ctor);
    }
}
