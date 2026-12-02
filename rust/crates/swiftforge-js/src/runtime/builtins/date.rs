use super::*;

impl<'a> Interpreter<'a> {
    pub(crate)     fn install_date(&mut self) {
        // Date constructor: new Date() | new Date(value) | new Date(year, month, day, hours, minutes, seconds, ms)
        // Date() as function returns string representation of current time
        // Shared cell so the constructor can link instances to Date.prototype
        // (which is created below).
        let date_proto: Rc<RefCell<Option<Value>>> = Rc::new(RefCell::new(None));
        let date_proto_ctor = date_proto.clone();
        let date_ctor = Value::Function(Rc::new(Function::Native(Box::new(move |_it, _this, args| {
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
                o.borrow_mut().proto = date_proto_ctor.borrow().clone();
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
        *date_proto.borrow_mut() = Some(proto.clone());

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
}
