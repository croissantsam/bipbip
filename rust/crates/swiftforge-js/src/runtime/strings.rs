//! The string helpers the interpreter keeps: regex state, match arrays and the
//! small `Value` shims. The UTF-16 text semantics and the radix formatting live
//! in `swiftforge-js-text` (ADR 0075); this module re-exports them, so every
//! `crate::runtime::…` path still resolves.

use super::*;

pub(crate) use swiftforge_js_text::{
    char_index_of_utf16, chars_slice, fmt_number_pub, format_radix, string_is_ascii, utf16_char_at,
    utf16_char_at_rc, utf16_code_point_at, utf16_code_point_at_rc, utf16_len, utf16_len_rc,
    utf16_offset, utf16_slice, utf16_slice_rc, utf16_to_byte, utf16_unit_at_rc,
};

/// Whether `v` is a regex: the marker the parser's literals and the `RegExp`
/// constructor both set.
pub(crate) fn is_regexp(v: &Value) -> bool {
    matches!(v, Value::Object(o) if matches!(o.borrow().get("__isRegExp"), Some(Value::Bool(true))))
}

/// A pattern's `(source, flags)`: a regex contributes its own, anything else is
/// its own text with no flags (JS builds `/text/` from it).
pub(crate) fn regex_source_and_flags(pattern: &Value) -> (String, String) {
    if let Value::Object(o) = pattern {
        let b = o.borrow();
        if matches!(b.get("__isRegExp"), Some(Value::Bool(true))) {
            return (
                b.get("source").map(|v| v.to_string()).unwrap_or_default(),
                b.get("flags").map(|v| v.to_string()).unwrap_or_default(),
            );
        }
    }
    (pattern.to_string(), String::new())
}

/// A regex object's `lastIndex` in UTF-16 units (`exec`, `test` and `match`
/// share this state; a missing property reads as 0).
pub(crate) fn last_index_of(re: &Rc<RefCell<Object>>) -> f64 {
    re.borrow()
        .get("lastIndex")
        .map(|v| v.to_number())
        .unwrap_or(0.0)
        .max(0.0)
}

pub(crate) fn set_last_index(re: &Rc<RefCell<Object>>, units: f64) {
    re.borrow_mut().set("lastIndex", Value::Number(units));
}

/// Where a scan of `text` starts for a regex object: `lastIndex` (UTF-16 units)
/// when the caller is stateful, so `exec`, `replace` and `matchAll` share one
/// rule. `None` means `lastIndex` is past the end — a miss, not a scan from the
/// end (otherwise `$` would match there).
pub(crate) fn scan_start(
    re: &Rc<RefCell<Object>>,
    text: &str,
    use_last_index: bool,
) -> Option<usize> {
    if !use_last_index {
        return Some(0);
    }
    let units = last_index_of(re);
    if units > utf16_len(text) as f64 {
        return None;
    }
    Some(char_index_of_utf16(text, units as usize))
}

/// `String.prototype.replace` driven by a regex object, state and all: a sticky
/// regex starts at `lastIndex` and moves it past the match it replaced (0 on a
/// miss, including one set past the end), a global scan restarts at 0 and leaves
/// it at 0, and a plain regex neither reads nor writes it.
pub(crate) fn regex_replace(
    re: &Rc<RefCell<Object>>,
    src: &str,
    flags: &str,
    text: &str,
    replacer: impl FnMut(&crate::regex::Match) -> String,
) -> String {
    let sticky = flags.contains('y') && !flags.contains('g');
    let (out, last_end) = match scan_start(re, text, sticky) {
        None => (text.to_string(), None),
        Some(from) => crate::regex::replace_with_flags(src, flags, text, from, replacer),
    };
    if flags.contains('g') || flags.contains('y') {
        let next = match last_end {
            Some(end) if sticky => utf16_offset(text, end) as f64,
            _ => 0.0,
        };
        set_last_index(re, next);
    }
    out
}

/// `RegExp.prototype.exec`/`test` for a regex object, state and all: with `g`
/// the scan starts at `lastIndex` (UTF-16 units), the match's end is written
/// back into it, and a miss resets it to 0. Without `g` `lastIndex` is neither
/// read nor written — JS only advances it for a stateful regex.
pub(crate) fn regex_exec(
    re: &Rc<RefCell<Object>>,
    src: &str,
    flags: &str,
    text: &str,
    is_test: bool,
) -> Value {
    // `g` and `y` both make matching stateful: the scan starts at `lastIndex`,
    // and the match's end goes back into it (`y` additionally insists the match
    // begins exactly there, which `find_from` enforces).
    let global = flags.contains('g') || flags.contains('y');
    let hit = scan_start(re, text, global).and_then(|from| {
        crate::regex::find_from(src, flags, text, from, false)
            .into_iter()
            .next()
    });
    if global {
        let next = match &hit {
            Some(m) => utf16_offset(text, m.end) as f64,
            None => 0.0,
        };
        set_last_index(re, next);
    }
    if is_test {
        return Value::Bool(hit.is_some());
    }
    match hit {
        Some(m) => match_array(text, &m),
        None => Value::Null,
    }
}

/// The array `RegExp.exec` (and a non-global `String.prototype.match`) returns:
/// the whole match, its groups, then `index`, `input` and the named `groups`,
/// with the offset in UTF-16 units as JS reports it.
pub(crate) fn match_array(s: &str, m: &crate::regex::Match) -> Value {
    let mut items = vec![Value::string(chars_slice(s, m.start, m.end))];
    for g in &m.groups {
        items.push(match g {
            Some((a, b)) => Value::string(chars_slice(s, *a, *b)),
            None => Value::Undefined,
        });
    }
    let arr = Value::array(items);
    if let Value::Object(o) = &arr {
        let mut o = o.borrow_mut();
        o.set("index", Value::Number(utf16_offset(s, m.start) as f64));
        o.set("input", Value::string(s.to_string()));
        if let Some(groups) = named_groups(s, m) {
            o.set("groups", groups);
        }
    }
    arr
}

/// The `groups` object a match reports for its named captures, or `None` when
/// the pattern names none: the shape both `exec`'s result and the last argument
/// of a replacement function take. An unmatched name is `undefined`.
pub(crate) fn named_groups(s: &str, m: &crate::regex::Match) -> Option<Value> {
    if !m.names.iter().any(|n| n.is_some()) {
        return None;
    }
    let groups = Value::object();
    // The spec gives `groups` a null prototype, so `Object.getPrototypeOf` on it
    // is `null` while a plain object's is `Object.prototype`.
    groups.as_object().borrow_mut().proto = Some(Value::Null);
    if let Value::Object(g) = &groups {
        let mut g = g.borrow_mut();
        for (i, name) in m.names.iter().enumerate() {
            let Some(name) = name else { continue };
            let v = match m.groups.get(i).copied().flatten() {
                Some((a, b)) => Value::string(chars_slice(s, a, b)),
                None => Value::Undefined,
            };
            g.set(name, v);
        }
    }
    Some(groups)
}

pub(crate) fn string_prop(s: &Rc<str>, key: &str) -> Value {
    match key {
        "length" => Value::Number(utf16_len(s) as f64),
        _ => Value::Undefined,
    }
}

impl Value {
    pub fn as_object(&self) -> &Rc<RefCell<Object>> {
        match self {
            Value::Object(o) => o,
            _ => panic!("not an object"),
        }
    }
}

pub(crate) fn percent_decode(s: &str) -> String {
    // Minimal application/x-www-form-urlencoded decoding.
    let mut out = String::new();
    let bytes = s.replace('+', " ");
    let mut chars = bytes.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' {
            let h = chars.next();
            let l = chars.next();
            if let (Some(h), Some(l)) = (h, l) {
                if let Ok(n) = u8::from_str_radix(&format!("{}{}", h, l), 16) {
                    out.push(n as char);
                    continue;
                }
            }
        }
        out.push(c);
    }
    out
}

pub(crate) fn value_eq(a: &Value, b: &Value) -> bool {
    a.strict_eq(b)
}
