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
//! `runtime/timezone.rs`. Without a `timeZone` a date is formatted in UTC, which
//! is also this engine's local time.
use super::*;
use crate::runtime::{ms_to_civil_utc, ms_to_utc_day};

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

/// Compare two strings the way `compare` does: fold according to `sensitivity`,
/// then compare by code units or, with `numeric`, digit run by digit run.
fn collate(a: &str, b: &str, sensitivity: &str, numeric: bool, ignore_punctuation: bool) -> i32 {
    let clean = |s: &str| -> String {
        let folded = fold_for_collation(s, sensitivity);
        if ignore_punctuation {
            folded
                .chars()
                .filter(|c| !c.is_ascii_punctuation() && !c.is_whitespace())
                .collect()
        } else {
            folded
        }
    };
    let (x, y) = (clean(a), clean(b));
    let ord = if numeric {
        numeric_cmp(&x, &y)
    } else {
        x.cmp(&y)
    };
    match ord {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

/// `sensitivity` decides what is ignored: `base` folds case and accents,
/// `accent` folds case, `case` folds accents, `variant` folds nothing.
fn fold_for_collation(s: &str, sensitivity: &str) -> String {
    let case_insensitive = matches!(sensitivity, "base" | "accent");
    let accent_insensitive = matches!(sensitivity, "base" | "case");
    s.chars()
        .map(|c| {
            let c = if case_insensitive {
                c.to_lowercase().next().unwrap_or(c)
            } else {
                c
            };
            if accent_insensitive {
                deaccent(c)
            } else {
                c
            }
        })
        .collect()
}

/// Fold the accented Latin letters that carry a plain ASCII base.
fn deaccent(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' => 'a',
        'ç' | 'Ç' => 'c',
        'è' | 'é' | 'ê' | 'ë' | 'È' | 'É' | 'Ê' | 'Ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'Ì' | 'Í' | 'Î' | 'Ï' => 'i',
        'ñ' | 'Ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' => 'o',
        'ù' | 'ú' | 'û' | 'ü' | 'Ù' | 'Ú' | 'Û' | 'Ü' => 'u',
        'ý' | 'ÿ' | 'Ý' | 'Ÿ' => 'y',
        'š' | 'Š' => 's',
        'ž' | 'Ž' => 'z',
        'ł' | 'Ł' => 'l',
        _ => c,
    }
}

/// Compare strings treating each run of digits as a number, so `file2` sorts
/// before `file10` while `a1` and `a01` are equal.
fn numeric_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    fn chunks(s: &str) -> Vec<(bool, String)> {
        let mut out: Vec<(bool, String)> = Vec::new();
        for c in s.chars() {
            let digit = c.is_ascii_digit();
            match out.last_mut() {
                Some((d, run)) if *d == digit => run.push(c),
                _ => out.push((digit, c.to_string())),
            }
        }
        out
    }
    fn digits_cmp(a: &str, b: &str) -> std::cmp::Ordering {
        // Leading zeros carry no value; after trimming, a longer run is bigger.
        let (a, b) = (a.trim_start_matches('0'), b.trim_start_matches('0'));
        a.len().cmp(&b.len()).then_with(|| a.cmp(b))
    }
    let (ca, cb) = (chunks(a), chunks(b));
    for (x, y) in ca.iter().zip(cb.iter()) {
        let ord = if x.0 && y.0 {
            digits_cmp(&x.1, &y.1)
        } else {
            x.1.cmp(&y.1)
        };
        if ord != std::cmp::Ordering::Equal {
            return ord;
        }
    }
    ca.len().cmp(&cb.len())
}

#[derive(Clone)]
struct NumberSpec {
    locale: String,
    style: String,
    currency: String,
    grouping: bool,
    min_int: usize,
    min_frac: usize,
    max_frac: usize,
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

fn format_number(n: f64, spec: &NumberSpec) -> String {
    if n.is_nan() {
        return "NaN".to_string();
    }
    if n.is_infinite() {
        return if n > 0.0 { "∞" } else { "-∞" }.to_string();
    }
    let value = if spec.style == "percent" { n * 100.0 } else { n };
    let negative = value < 0.0;
    let mut body = format!("{:.*}", spec.max_frac, value.abs());
    // Drop the fraction digits that only padding produced, down to the minimum.
    if spec.max_frac > spec.min_frac {
        if let Some(dot) = body.find('.') {
            let mut frac = body[dot + 1..].to_string();
            while frac.len() > spec.min_frac && frac.ends_with('0') {
                frac.pop();
            }
            body.truncate(dot);
            if !frac.is_empty() {
                body.push('.');
                body.push_str(&frac);
            }
        }
    }
    let (int_part, frac_part) = match body.find('.') {
        Some(dot) => (body[..dot].to_string(), body[dot + 1..].to_string()),
        None => (body, String::new()),
    };
    let mut int_part = int_part;
    while int_part.len() < spec.min_int {
        int_part.insert(0, '0');
    }
    let mut out = if spec.grouping {
        group_thousands(&int_part)
    } else {
        int_part
    };
    if !frac_part.is_empty() {
        out.push('.');
        out.push_str(&frac_part);
    }
    if spec.style == "percent" {
        out.push('%');
    } else if spec.style == "currency" {
        out = format!("{}{}", currency_symbol(&spec.currency), out);
    }
    if negative {
        out.insert(0, '-');
    }
    out
}

/// `en-US` grouping: a comma every three integer digits.
fn group_thousands(digits: &str) -> String {
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn currency_symbol(code: &str) -> String {
    match code {
        "USD" => "$".to_string(),
        "EUR" => "€".to_string(),
        "GBP" => "£".to_string(),
        "JPY" => "¥".to_string(),
        // No locale data: an unknown code is shown as the code itself.
        other => format!("{} ", other),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Lang {
    En,
    Fr,
    Ja,
}

/// A resolved `DateTimeFormat`: which components were asked for, in which
/// style, and which language's tables render them.
#[derive(Clone)]
struct DateSpec {
    locale: String,
    lang: Lang,
    /// The zone the civil fields are computed in (`UTC` unless asked for).
    time_zone: String,
    weekday: Option<String>,
    year: Option<String>,
    month: Option<String>,
    day: Option<String>,
    hour: Option<String>,
    minute: Option<String>,
    second: Option<String>,
    hour12: bool,
    /// `dateStyle`/`timeStyle` as requested, only so `resolvedOptions` can
    /// report them: the components above are what renders.
    date_style: Option<String>,
    time_style: Option<String>,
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
    if crate::runtime::timezone::offset_minutes(&time_zone, 0.0).is_none() {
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
                let parts = date_parts(time_value(a.first()), &fmt)?;
                Ok(Value::string(
                    parts.into_iter().map(|(_, text)| text).collect::<String>(),
                ))
            })))),
        );
        let fmt = spec.clone();
        o.set(
            "formatToParts",
            Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, _t, a| {
                let parts = date_parts(time_value(a.first()), &fmt)?;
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

fn literal(text: &str) -> (String, String) {
    ("literal".to_string(), text.to_string())
}

/// The formatted pieces, in order. `format` concatenates them and
/// `formatToParts` reports them, so the two cannot disagree.
fn date_parts(ms: f64, spec: &DateSpec) -> Result<Vec<(String, String)>, Error> {
    if !ms.is_finite() {
        return Err(Error::new("RangeError: Invalid time value"));
    }
    // Every field below is the zone's civil time: shift the instant by the
    // zone's offset and read the UTC calendar of the result.
    let offset = crate::runtime::timezone::offset_minutes(&spec.time_zone, ms).unwrap_or(0);
    let zoned = ms + offset as f64 * 60_000.0;
    let (year, month, day, hour, minute, second, _) = ms_to_civil_utc(zoned);
    // A requested weekday promotes a numeric month to its long name, which is
    // what browsers print for `{ weekday, year, month, day }`.
    let month_style = spec.month.as_ref().map(|m| {
        if spec.weekday.is_some() && matches!(m.as_str(), "numeric" | "2-digit") {
            "long".to_string()
        } else {
            m.clone()
        }
    });
    let numeric_month = !matches!(
        month_style.as_deref(),
        Some("long") | Some("short") | Some("narrow")
    );
    let month_text = |style: &str| {
        if numeric_month {
            number_field(month, style)
        } else {
            month_name(month, style, spec.lang)
        }
    };

    let mut date: Vec<(String, String)> = Vec::new();
    match spec.lang {
        // ja-JP: 2024年1月15日, then the weekday with no separator.
        Lang::Ja => {
            if let Some(style) = &spec.year {
                date.push(("year".to_string(), format!("{}年", year_field(year, style))));
            }
            if let Some(style) = &month_style {
                date.push(("month".to_string(), format!("{}月", number_field(month, style))));
            }
            if let Some(style) = &spec.day {
                date.push(("day".to_string(), format!("{}日", number_field(day, style))));
            }
            if let Some(style) = &spec.weekday {
                date.push((
                    "weekday".to_string(),
                    weekday_name(zoned, style, Lang::Ja),
                ));
            }
        }
        // en-US: month, day, year.
        Lang::En => {
            if let Some(style) = &month_style {
                date.push(("month".to_string(), month_text(style)));
            }
            if let Some(style) = &spec.day {
                if !numeric_month && !date.is_empty() {
                    date.push(literal(" "));
                }
                date.push(("day".to_string(), number_field(day, style)));
            }
            if let Some(style) = &spec.year {
                if !numeric_month && !date.is_empty() {
                    date.push(literal(", "));
                }
                date.push(("year".to_string(), year_field(year, style)));
            }
        }
        // fr-FR: day, month, year.
        Lang::Fr => {
            if let Some(style) = &spec.day {
                date.push(("day".to_string(), number_field(day, style)));
            }
            if let Some(style) = &month_style {
                if !numeric_month && !date.is_empty() {
                    date.push(literal(" "));
                }
                date.push(("month".to_string(), month_text(style)));
            }
            if let Some(style) = &spec.year {
                if !numeric_month && !date.is_empty() {
                    date.push(literal(" "));
                }
                date.push(("year".to_string(), year_field(year, style)));
            }
        }
    }
    if numeric_month && spec.lang != Lang::Ja {
        let mut joined: Vec<(String, String)> = Vec::new();
        for (i, part) in date.into_iter().enumerate() {
            if i > 0 {
                joined.push(literal("/"));
            }
            joined.push(part);
        }
        date = joined;
    }
    if let (Some(style), true) = (&spec.weekday, spec.lang != Lang::Ja) {
        let name = weekday_name(zoned, style, spec.lang);
        if date.is_empty() {
            date.push(("weekday".to_string(), name));
        } else {
            date.insert(0, literal(if spec.lang == Lang::En { ", " } else { " " }));
            date.insert(0, ("weekday".to_string(), name));
        }
    }

    let mut time: Vec<(String, String)> = Vec::new();
    if let Some(style) = &spec.hour {
        time.push(("hour".to_string(), hour_field(hour, style, spec.hour12)));
    }
    for (style, kind, value) in [
        (&spec.minute, "minute", minute),
        (&spec.second, "second", second),
    ] {
        if let Some(style) = style {
            if !time.is_empty() {
                time.push(literal(":"));
            }
            time.push((kind.to_string(), number_field(value, style)));
        }
    }
    if spec.hour12 && spec.hour.is_some() {
        time.push(literal(if hour < 12 { " AM" } else { " PM" }));
    }
    let zone_name = matches!(spec.time_style.as_deref(), Some("full") | Some("long"));
    if zone_name && !time.is_empty() {
        // The zone's long and short names coincide: the IANA identifier's offset
        // label, which is what a reader needs and what the table can prove.
        let label = if matches!(spec.time_zone.as_str(), "UTC" | "Etc/UTC" | "GMT") {
            "UTC".to_string()
        } else {
            crate::runtime::timezone::gmt_label(offset)
        };
        time.push(literal(&format!(" {label}")));
    }
    if !date.is_empty() && !time.is_empty() {
        date.push(literal(if spec.lang == Lang::En { ", " } else { " " }));
    }
    date.extend(time);
    Ok(date)
}

/// A numeric field: `2-digit` zero-pads, `numeric` does not.
fn number_field(n: i64, style: &str) -> String {
    if style == "2-digit" {
        format!("{:02}", n)
    } else {
        n.to_string()
    }
}

fn year_field(year: i64, style: &str) -> String {
    if style == "2-digit" {
        format!("{:02}", year.rem_euclid(100))
    } else {
        year.to_string()
    }
}

/// `hour12` folds 13..23 into 1..11, with 12 at noon and midnight.
fn hour_field(hour: i64, style: &str, hour12: bool) -> String {
    if hour12 {
        number_field(if hour % 12 == 0 { 12 } else { hour % 12 }, style)
    } else {
        number_field(hour, style)
    }
}

fn month_name(month: i64, style: &str, lang: Lang) -> String {
    const EN_LONG: [&str; 12] = [
        "January", "February", "March", "April", "May", "June", "July", "August",
        "September", "October", "November", "December",
    ];
    const EN_SHORT: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    const FR_LONG: [&str; 12] = [
        "janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août",
        "septembre", "octobre", "novembre", "décembre",
    ];
    const FR_SHORT: [&str; 12] = [
        "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.",
        "oct.", "nov.", "déc.",
    ];
    let i = (month.clamp(1, 12) - 1) as usize;
    if lang == Lang::Ja {
        // A Japanese month name is the number and 月; the long, short and narrow
        // forms differ only in whether the number is padded.
        return match style {
            "2-digit" => format!("{:02}月", month.clamp(1, 12)),
            _ => format!("{}月", month.clamp(1, 12)),
        };
    }
    let (long, short) = match lang {
        Lang::En => (EN_LONG[i], EN_SHORT[i]),
        Lang::Fr => (FR_LONG[i], FR_SHORT[i]),
        Lang::Ja => unreachable!("handled above"),
    };
    match style {
        "long" => long.to_string(),
        "short" => short.to_string(),
        // `narrow`: the first letter of the long name.
        _ => long.chars().next().unwrap_or_default().to_string(),
    }
}

fn weekday_name(ms: f64, style: &str, lang: Lang) -> String {
    const EN_LONG: [&str; 7] = [
        "Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday",
    ];
    const EN_SHORT: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const FR_LONG: [&str; 7] = [
        "dimanche", "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi",
    ];
    const FR_SHORT: [&str; 7] = ["dim.", "lun.", "mar.", "mer.", "jeu.", "ven.", "sam."];
    const JA_LONG: [&str; 7] = [
        "日曜日", "月曜日", "火曜日", "水曜日", "木曜日", "金曜日", "土曜日",
    ];
    let i = ms_to_utc_day(ms).rem_euclid(7.0) as usize;
    let (long, short) = match lang {
        Lang::En => (EN_LONG[i], EN_SHORT[i]),
        Lang::Fr => (FR_LONG[i], FR_SHORT[i]),
        Lang::Ja => (JA_LONG[i], JA_LONG[i]),
    };
    match style {
        "long" => long.to_string(),
        "short" => short.to_string(),
        _ => long.chars().next().unwrap_or_default().to_string(),
    }
}
