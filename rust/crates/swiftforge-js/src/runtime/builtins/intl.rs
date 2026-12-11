//! `Intl.Collator`, `Intl.NumberFormat` and `Intl.DateTimeFormat`.
//!
//! All three are real implementations of a documented subset: collation folds
//! case and accents according to `sensitivity` and compares digit runs
//! numerically under `numeric`; number formatting honours `style`, the
//! fraction-digit bounds, `useGrouping` and the common currency symbols;
//! date/time formatting honours the component options, `hour12`, the `timeZone`
//! option, and the `en`/`fr`/`ja` field order and names. The locale argument
//! selects the `fr` tables when it starts with `fr`, the `ja` ones when it
//! starts with `ja`, and the English ones otherwise; the names are the ones the
//! engine carries, not a CLDR build, and the zones are the table in
//! `swiftforge-js-intl`. Without a `timeZone` a date is formatted in UTC, which
//! is also this engine's local time.
//!
//! The formatting itself is pure and lives in `swiftforge-js-intl` (ADR 0071).
//! This file keeps the `Value` plumbing: option bags, the constructor objects
//! and the native closures.
use super::*;
use swiftforge_js_intl::collate::collate;
use swiftforge_js_intl::date_format::{format_parts, DateSpec, Lang};
use swiftforge_js_intl::number::{format_number, NumberSpec};
use swiftforge_js_intl::timezone::offset_minutes;

impl<'a> Interpreter<'a> {
    pub(crate) fn install_intl(&mut self) {
        let intl = Value::object();
        intl.as_object().borrow_mut().set(
            "Collator",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
                Ok(collator_new(
                    a.first().cloned().unwrap_or(Value::Undefined),
                    a.get(1).cloned().unwrap_or(Value::Undefined),
                ))
            })))),
        );
        intl.as_object().borrow_mut().set(
            "NumberFormat",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
                Ok(number_format_new(
                    a.first().cloned().unwrap_or(Value::Undefined),
                    a.get(1).cloned().unwrap_or(Value::Undefined),
                ))
            })))),
        );
        intl.as_object().borrow_mut().set(
            "DateTimeFormat",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
                date_time_format_new(
                    a.first().cloned().unwrap_or(Value::Undefined),
                    a.get(1).cloned().unwrap_or(Value::Undefined),
                )
            })))),
        );
        // No locale is special-cased, so every requested locale is supported:
        // `supportedLocalesOf` echoes the list instead of inventing matches.
        for name in ["Collator", "NumberFormat", "DateTimeFormat"] {
            let ctor = intl.as_object().borrow().get(name).cloned();
            if let Some(Value::Function(f)) = ctor {
                set_fn_prop(
                    &f,
                    "supportedLocalesOf",
                    Value::Function(crate::runtime::gc::function(Function::Native(Box::new(|_i, _t, a| {
                        Ok(Value::array(match a.first() {
                            Some(Value::Object(o)) => o.borrow().elements.clone(),
                            _ => Vec::new(),
                        }))
                    })))),
                );
            }
        }
        self.global.borrow_mut().define("Intl".to_string(), intl);
    }
}

fn locale_of(locales: &Value) -> String {
    match locales {
        Value::String(s) => s.to_string(),
        // `new Intl.NumberFormat(['fr', 'en'])`: the first entry wins.
        Value::Object(o) => o
            .borrow()
            .elements
            .first()
            .map(|v| v.to_string())
            .unwrap_or_else(|| "en".to_string()),
        _ => "en".to_string(),
    }
}

/// One option of an options bag: absent and `undefined` are the same thing.
fn opt(options: &Value, key: &str) -> Option<Value> {
    match options {
        Value::Object(o) => match o.borrow().get(key) {
            Some(Value::Undefined) | None => None,
            Some(v) => Some(v.clone()),
        },
        _ => None,
    }
}

fn opt_bool(options: &Value, key: &str, default: bool) -> bool {
    opt(options, key)
        .map(|v| v.is_truthy())
        .unwrap_or(default)
}

fn opt_string(options: &Value, key: &str) -> Option<String> {
    opt(options, key).map(|v| v.to_string())
}

fn opt_number(options: &Value, key: &str) -> Option<f64> {
    opt(options, key).map(|v| v.to_number())
}

fn collator_new(locales: Value, options: Value) -> Value {
    let locale = locale_of(&locales);
    let sensitivity =
        opt_string(&options, "sensitivity").unwrap_or_else(|| "variant".to_string());
    let numeric = opt_bool(&options, "numeric", false);
    let ignore_punctuation = opt_bool(&options, "ignorePunctuation", false);

    let inst = Value::object();
    {
        let mut o = inst.as_object().borrow_mut();
        let sens = sensitivity.clone();
        o.set(
            "compare",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, _t, a| {
                let x = a.first().map(|v| v.to_string()).unwrap_or_default();
                let y = a.get(1).map(|v| v.to_string()).unwrap_or_default();
                Ok(Value::Number(
                    collate(&x, &y, &sens, numeric, ignore_punctuation) as f64,
                ))
            })))),
        );
        let sens = sensitivity.clone();
        o.set(
            "resolvedOptions",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, _t, _a| {
                let ro = Value::object();
                {
                    let mut r = ro.as_object().borrow_mut();
                    r.set("locale", Value::string(locale.clone()));
                    r.set("sensitivity", Value::string(sens.clone()));
                    r.set("numeric", Value::Bool(numeric));
                    r.set("ignorePunctuation", Value::Bool(ignore_punctuation));
                }
                Ok(ro)
            })))),
        );
    }
    inst
}

fn number_format_new(locales: Value, options: Value) -> Value {
    let style = opt_string(&options, "style").unwrap_or_else(|| "decimal".to_string());
    let currency = opt_string(&options, "currency").unwrap_or_default();
    let zero_decimal = style == "currency" && matches!(currency.as_str(), "JPY" | "KRW" | "VND");
    // Defaults per style (min, max): up to 3 fraction digits for plain
    // numbers, exactly 2 for currency, none for currencies without minor units
    // and for percent.
    let (default_min, default_max) = match style.as_str() {
        "currency" if zero_decimal => (0, 0),
        "currency" => (2, 2),
        "percent" => (0, 0),
        _ => (0, 3),
    };
    let min_frac = opt_number(&options, "minimumFractionDigits")
        .map(|v| v.max(0.0) as usize)
        .unwrap_or(default_min);
    let max_frac = opt_number(&options, "maximumFractionDigits")
        .map(|v| v.max(0.0) as usize)
        .unwrap_or(default_max.max(min_frac));
    let spec = NumberSpec {
        locale: locale_of(&locales),
        style,
        currency,
        grouping: opt_bool(&options, "useGrouping", true),
        min_int: opt_number(&options, "minimumIntegerDigits")
            .map(|v| v.max(1.0) as usize)
            .unwrap_or(1),
        min_frac: min_frac.min(max_frac),
        max_frac,
    };

    let inst = Value::object();
    {
        let mut o = inst.as_object().borrow_mut();
        let fmt = spec.clone();
        o.set(
            "format",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, _t, a| {
                let n = a.first().map(|v| v.to_number()).unwrap_or(f64::NAN);
                Ok(Value::string(format_number(n, &fmt)))
            })))),
        );
        let ro_spec = spec.clone();
        o.set(
            "resolvedOptions",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, _t, _a| {
                let ro = Value::object();
                {
                    let mut r = ro.as_object().borrow_mut();
                    r.set("locale", Value::string(ro_spec.locale.clone()));
                    r.set("style", Value::string(ro_spec.style.clone()));
                    r.set("useGrouping", Value::Bool(ro_spec.grouping));
                    r.set("minimumIntegerDigits", Value::Number(ro_spec.min_int as f64));
                    r.set(
                        "minimumFractionDigits",
                        Value::Number(ro_spec.min_frac as f64),
                    );
                    r.set(
                        "maximumFractionDigits",
                        Value::Number(ro_spec.max_frac as f64),
                    );
                    if ro_spec.style == "currency" {
                        r.set("currency", Value::string(ro_spec.currency.clone()));
                    }
                }
                Ok(ro)
            })))),
        );
    }
    inst
}

fn date_time_format_new(locales: Value, options: Value) -> Result<Value, Error> {
    let locale = locale_of(&locales);
    let lang = if locale.to_lowercase().starts_with("fr") {
        Lang::Fr
    } else if locale.to_lowercase().starts_with("ja") {
        Lang::Ja
    } else {
        Lang::En
    };
    // A zone the table does not know is a RangeError, not a silent fall back to
    // UTC: a page that asks for a zone must not get another one.
    let time_zone = opt_string(&options, "timeZone").unwrap_or_else(|| "UTC".to_string());
    if offset_minutes(&time_zone, 0.0).is_none() {
        return Err(Error::new(format!("RangeError: Invalid time zone: {time_zone}")));
    }
    let date_style = opt_string(&options, "dateStyle");
    let time_style = opt_string(&options, "timeStyle");
    for (name, style) in [("dateStyle", &date_style), ("timeStyle", &time_style)] {
        if let Some(style) = style {
            if !matches!(style.as_str(), "full" | "long" | "medium" | "short") {
                return Err(Error::new(format!("RangeError: Invalid {} value", name)));
            }
        }
    }
    // A style replaces the component options (the spec forbids mixing them),
    // so the components are read only when no style was given.
    let styled = date_style.is_some() || time_style.is_some();
    let component = |key: &str| if styled { None } else { opt_string(&options, key) };
    let mut spec = DateSpec {
        locale,
        lang,
        time_zone,
        weekday: component("weekday"),
        year: component("year"),
        month: component("month"),
        day: component("day"),
        hour: component("hour"),
        minute: component("minute"),
        second: component("second"),
        hour12: opt_bool(&options, "hour12", lang == Lang::En),
        date_style: None,
        time_style: None,
    };
    // The styles are expanded onto the component options, so one formatter
    // renders both spellings and they cannot disagree.
    if let Some(style) = &date_style {
        let (weekday, month, day, year) = match style.as_str() {
            "full" => (Some("long"), Some("long"), Some("numeric"), Some("numeric")),
            "long" => (None, Some("long"), Some("numeric"), Some("numeric")),
            "medium" => (None, Some("short"), Some("numeric"), Some("numeric")),
            // The short numeric date: slashed, a two-digit day and, in the US,
            // a two-digit year.
            _ if lang == Lang::Fr => (None, Some("2-digit"), Some("2-digit"), Some("numeric")),
            _ => (None, Some("numeric"), Some("2-digit"), Some("2-digit")),
        };
        spec.weekday = weekday.map(str::to_string);
        spec.month = month.map(str::to_string);
        spec.day = day.map(str::to_string);
        spec.year = year.map(str::to_string);
    }
    if let Some(style) = &time_style {
        // Every French time style prints a two-digit hour.
        spec.hour = Some(if lang == Lang::Fr { "2-digit" } else { "numeric" }.to_string());
        spec.minute = Some("2-digit".to_string());
        spec.second = match style.as_str() {
            "short" => None,
            _ => Some("2-digit".to_string()),
        };
    }
    spec.date_style = date_style;
    spec.time_style = time_style;
    // No component asked for: a numeric date, the spec's default.
    if spec.weekday.is_none()
        && spec.year.is_none()
        && spec.month.is_none()
        && spec.day.is_none()
        && spec.hour.is_none()
        && spec.minute.is_none()
        && spec.second.is_none()
    {
        spec.year = Some("numeric".to_string());
        spec.month = Some("numeric".to_string());
        spec.day = Some("numeric".to_string());
    }

    let inst = Value::object();
    {
        let mut o = inst.as_object().borrow_mut();
        let fmt = spec.clone();
        o.set(
            "format",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, _t, a| {
                let parts = format_parts(time_value(a.first()), &fmt)
                    .ok_or_else(|| Error::new("RangeError: Invalid time value"))?;
                Ok(Value::string(
                    parts.into_iter().map(|(_, text)| text).collect::<String>(),
                ))
            })))),
        );
        let fmt = spec.clone();
        o.set(
            "formatToParts",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, _t, a| {
                let parts = format_parts(time_value(a.first()), &fmt)
                    .ok_or_else(|| Error::new("RangeError: Invalid time value"))?;
                Ok(Value::array(
                    parts
                        .into_iter()
                        .map(|(kind, text)| {
                            let p = Value::object();
                            {
                                let mut p = p.as_object().borrow_mut();
                                p.set("type", Value::string(kind));
                                p.set("value", Value::string(text));
                            }
                            p
                        })
                        .collect(),
                ))
            })))),
        );
        let ro = spec.clone();
        o.set(
            "resolvedOptions",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, _t, _a| {
                let out = Value::object();
                {
                    let mut r = out.as_object().borrow_mut();
                    r.set("locale", Value::string(ro.locale.clone()));
                    r.set("calendar", Value::string("gregory"));
                    r.set("numberingSystem", Value::string("latn"));
                    r.set("timeZone", Value::string(ro.time_zone.clone()));
                    for (key, style) in [
                        ("weekday", &ro.weekday),
                        ("year", &ro.year),
                        ("month", &ro.month),
                        ("day", &ro.day),
                        ("hour", &ro.hour),
                        ("minute", &ro.minute),
                        ("second", &ro.second),
                    ] {
                        if let Some(style) = style {
                            r.set(key, Value::string(style.clone()));
                        }
                    }
                    if let Some(style) = &ro.date_style {
                        r.set("dateStyle", Value::string(style.clone()));
                    }
                    if let Some(style) = &ro.time_style {
                        r.set("timeStyle", Value::string(style.clone()));
                    }
                    if ro.hour.is_some() {
                        r.set("hour12", Value::Bool(ro.hour12));
                        r.set("hourCycle", Value::string(if ro.hour12 { "h12" } else { "h23" }));
                    }
                }
                Ok(out)
            })))),
        );
    }
    Ok(inst)
}

/// The time value an argument stands for: a `Date` contributes its
/// `__timeValue`, anything else its number, and `undefined` is "now".
fn time_value(arg: Option<&Value>) -> f64 {
    match arg {
        None | Some(Value::Undefined) => now_ms(),
        Some(Value::Object(o)) => {
            let stored = match o.borrow().get("__timeValue") {
                Some(Value::Number(n)) => Some(*n),
                _ => None,
            };
            stored.unwrap_or_else(|| Value::Object(o.clone()).to_number())
        }
        Some(other) => other.to_number(),
    }
}

fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as f64
}
