use super::*;
use crate::runtime::strings::{
    chars_slice, is_regexp, match_array, named_groups, regex_exec, regex_replace,
    regex_source_and_flags, scan_start, utf16_char_at, utf16_char_at_rc,
    utf16_code_point_at_rc, utf16_len, utf16_len_rc, utf16_offset, utf16_slice_rc, utf16_to_byte,
    utf16_unit_at_rc,
};

/// Expand the patterns JS defines in a string replacement — `$$`, `` $` ``
/// (the text before the match), `$'` (the text after it), `$&`, `$1`…`$99`
/// (longest first: `$12` is group 12 when there are that many, otherwise group
/// 1 followed by the literal `2`, while `$01`…`$09` are groups 1…9), and
/// `$<name>` — using the capture spans of the match being replaced (an
/// unmatched group expands to the empty string).
fn expand_replacement(text: &str, m: &crate::regex::Match, rep: &str) -> String {
    if !rep.contains('$') {
        return rep.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let slice = |a: usize, b: usize| {
        chars[a.min(chars.len())..b.min(chars.len())].iter().collect::<String>()
    };
    // The nth capture, empty when it did not take part in the match.
    let group = |n: usize| match m.groups.get(n) {
        Some(Some((a, b))) => slice(*a, *b),
        _ => String::new(),
    };
    let rep: Vec<char> = rep.chars().collect();
    let mut out = String::with_capacity(rep.len());
    let mut i = 0;
    while i < rep.len() {
        if rep[i] == '$' && i + 1 < rep.len() {
            match rep[i + 1] {
                '$' => {
                    out.push('$');
                    i += 2;
                    continue;
                }
                '&' => {
                    out.push_str(&slice(m.start, m.end));
                    i += 2;
                    continue;
                }
                '`' => {
                    out.push_str(&slice(0, m.start));
                    i += 2;
                    continue;
                }
                '\'' => {
                    out.push_str(&slice(m.end, chars.len()));
                    i += 2;
                    continue;
                }
                d if d.is_ascii_digit() => {
                    // Longest first, as JS resolves it: `$nn` covers `$01`…`$99`
                    // — a leading zero is not group 0, `$01` is group 1 — then
                    // `$n` plus a literal digit; a reference to no group, `$0`
                    // and `$00` included, stays literal.
                    let one = d as usize - '0' as usize;
                    let two = rep
                        .get(i + 2)
                        .filter(|c| c.is_ascii_digit())
                        .map(|c| one * 10 + (*c as usize - '0' as usize));
                    let reference = match two {
                        Some(nn) if nn >= 1 && nn <= m.groups.len() => Some((nn, 3)),
                        _ => None,
                    }
                    .or_else(|| (one >= 1 && one <= m.groups.len()).then_some((one, 2)));
                    if let Some((n, width)) = reference {
                        out.push_str(&group(n - 1));
                        i += width;
                        continue;
                    }
                }
                '<' => {
                    if let Some(close) = rep[i + 2..].iter().position(|c| *c == '>') {
                        let name: String = rep[i + 2..i + 2 + close].iter().collect();
                        let named = m.names.iter().position(|n| n.as_deref() == Some(name.as_str()));
                        // An unknown name expands to nothing once the pattern
                        // has named captures, and is literal when it has none
                        // (namedCaptures is undefined then), as in JS.
                        if named.is_some() || !m.names.is_empty() {
                            if let Some(gi) = named {
                                out.push_str(&group(gi));
                            }
                            i += 2 + close + 1;
                            continue;
                        }
                    }
                }
                _ => {}
            }
        }
        out.push(rep[i]);
        i += 1;
    }
    out
}

/// Calls a replacement function for a regex match with the spec's arguments:
/// `(match, p1…, offset, string, groups)` — `groups` only when the pattern names
/// captures — and its result stringified.
fn call_replacement(
    it: &mut dyn crate::runtime::native::NativeHost,
    to: &Value,
    text: &str,
    m: &crate::regex::Match,
) -> Result<String> {
    let mut argv = vec![Value::string(chars_slice(text, m.start, m.end))];
    for g in &m.groups {
        argv.push(match g {
            Some((a, b)) => Value::string(chars_slice(text, *a, *b)),
            None => Value::Undefined,
        });
    }
    argv.push(Value::Number(utf16_offset(text, m.start) as f64));
    argv.push(Value::string(text.to_string()));
    if let Some(groups) = named_groups(text, m) {
        argv.push(groups);
    }
    Ok(it.invoke(Value::Undefined, to.clone(), argv)?.to_string())
}

/// The same call for a plain-substring occurrence, which has no captures:
/// `(match, offset, string)`.
fn call_plain_replacement(
    it: &mut dyn crate::runtime::native::NativeHost,
    to: &Value,
    text: &str,
    (start, end): (usize, usize),
) -> Result<String> {
    let argv = vec![
        Value::string(chars_slice(text, start, end)),
        Value::Number(utf16_offset(text, start) as f64),
        Value::string(text.to_string()),
    ];
    Ok(it.invoke(Value::Undefined, to.clone(), argv)?.to_string())
}

/// `String.prototype.replace`/`replaceAll` with a regex object, driven by a
/// replacement *value*: a function is called once per match, any other value is
/// stringified once (before the scan) and expanded per match (`$&`, `$1`,
/// `$<name>`, `$$`). A throw propagates instead of replacing the match with "".
fn regex_replace_with(
    it: &mut dyn crate::runtime::native::NativeHost,
    re: &Rc<RefCell<Object>>,
    src: &str,
    flags: &str,
    text: &str,
    to: &Value,
) -> Result<String> {
    // A function is asked per match; any other value is stringified once, here.
    let template = match to {
        Value::Function(_) => None,
        _ => Some(to.to_string()),
    };
    let mut failure: Option<Error> = None;
    let out = regex_replace(re, src, flags, text, |m| {
        let Some(rep) = template.as_deref() else {
            return match call_replacement(it, to, text, m) {
                Ok(rep) => rep,
                Err(e) => {
                    failure = Some(e);
                    String::new()
                }
            };
        };
        expand_replacement(text, m, rep)
    });
    match failure {
        Some(e) => Err(e),
        None => Ok(out),
    }
}

/// `String.prototype.replace`/`replaceAll` on a plain substring: every
/// occurrence when `all`, the first otherwise. A function is asked per
/// occurrence as `(match, offset, string)` — a string pattern has no capture
/// groups — and any other value is stringified once and inserted verbatim
/// (`$` is not expanded), which is also how an empty pattern inserts.
fn replace_substring(
    it: &mut dyn crate::runtime::native::NativeHost,
    text: &str,
    from: &str,
    to: &Value,
    all: bool,
) -> Result<String> {
    // A function is asked per occurrence; any other value is stringified once.
    let template = match to {
        Value::Function(_) => None,
        _ => Some(to.to_string()),
    };
    let mut out = String::new();
    let mut copied = 0; // byte offset of the text already emitted
    let mut copied_chars = 0; // its character index, the engine's own space
    for (byte, hit) in text.match_indices(from) {
        let start = copied_chars + text[copied..byte].chars().count();
        let end = start + hit.chars().count();
        out.push_str(&text[copied..byte]);
        match &template {
            Some(rep) => out.push_str(rep),
            None => out.push_str(&call_plain_replacement(it, to, text, (start, end))?),
        }
        copied = byte + hit.len();
        copied_chars = end;
        if !all {
            break;
        }
    }
    out.push_str(&text[copied..]);
    Ok(out)
}

impl<'a> Interpreter<'a> {
    /// `String` member access: length, indices, character access and the
    /// string/regex methods.
    pub(crate) fn member_string(&mut self, o: &Value, key: &str) -> Result<Value> {
        let Value::String(s) = o else { return Ok(Value::Undefined) };
            if is_iterator_key(key) {
                // Strings are iterable by code point: `[...str]` and
                // `Array.from(str)` through the protocol walk these.
                let chars: Vec<Value> = s.chars().map(|c| Value::string(c.to_string())).collect();
                return Ok(iterator_method(chars));
            }
            if let Ok(idx) = key.parse::<usize>() {
                // A unit inside a surrogate pair is a string of no character
                // here (JS gives a lone surrogate); past the end, undefined.
                if idx < utf16_len_rc(s) {
                    return Ok(Value::string(utf16_char_at_rc(s, idx).unwrap_or_default()));
                }
            }
            if key == "length" {
                return Ok(Value::Number(utf16_len_rc(s) as f64));
            }
            if key == "toString" || key == "valueOf" {
                let sv = s.to_string();
                return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                    move |_i, _t, _a| Ok(Value::string(sv.clone())),
                )))));
            }
            if key == "indexOf" {
                let s = s.clone();
                return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                    move |_it, _t, args| {
                        let needle = args.first().map(|v| v.to_string()).unwrap_or_default();
                        let from: i64 = args.get(1).map(|v| v.to_number() as i64).unwrap_or(0);
                        let len = utf16_len_rc(&s) as i64;
                        // `indexOf` clamps its position between 0 and len
                        // (a negative one is 0; counting from the end is
                        // `lastIndexOf`).
                        let start = from.clamp(0, len) as usize;
                        if needle.is_empty() {
                            return Ok(Value::Number(start as f64));
                        }
                        // Search from the character that contains `start`, and
                        // report the match in UTF-16 units.
                        let byte = utf16_to_byte(&s, start);
                        let idx = s[byte..]
                            .find(&needle)
                            .map(|i| utf16_len(&s[..byte + i]) as f64)
                            .unwrap_or(-1.0);
                        Ok(Value::Number(idx))
                    },
                )))));
            }
            if key == "substring" {
                let s = s.clone();
                return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                    move |_it, _t, args| {
                        let len = utf16_len_rc(&s) as i64;
                        let mut a = args.first().map(|v| v.to_number() as i64).unwrap_or(0).max(0).min(len);
                        let mut b = args.get(1).map(|v| v.to_number() as i64).unwrap_or(len).max(0).min(len);
                        if a > b { std::mem::swap(&mut a, &mut b); }
                        Ok(Value::string(utf16_slice_rc(&s, a as usize, b as usize)))
                    },
                )))));
            }
            if key == "slice" {
                let s = s.clone();
                return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                    move |_it, _t, args| {
                        let len = utf16_len_rc(&s) as i64;
                        let mut a = args.first().map(|v| v.to_number() as i64).unwrap_or(0);
                        if a < 0 { a = (len + a).max(0); } else { a = a.min(len); }
                        let mut b = args.get(1).map(|v| v.to_number() as i64).unwrap_or(len);
                        if b < 0 { b = (len + b).max(0); } else { b = b.min(len); }
                        if b < a { b = a; }
                        Ok(Value::string(utf16_slice_rc(&s, a as usize, b as usize)))
                    },
                )))));
            }
            if key == "substr" {
                let s = s.clone();
                return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                    move |_i, _t, args| {
                        let len = utf16_len_rc(&s) as i64;
                        let mut start = args.first().map(|v| v.to_number() as i64).unwrap_or(0);
                        if start < 0 { start = (len + start).max(0); } else { start = start.min(len); }
                        let count = args.get(1).map(|v| v.to_number() as i64).unwrap_or(len);
                        let end = (start + count.max(0)).min(len).max(start) as usize;
                        Ok(Value::string(utf16_slice_rc(&s, start as usize, end)))
                    },
                )))));
            }
            if key == "trim" { let s = s.trim().to_string(); return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,_a| Ok(Value::string(s.clone()))))))); }
            // trimStart/trimEnd/startsWith/endsWith/includes/toUpperCase/toLowerCase/charAt/replace/split
            if key == "trimStart" { let s = s.trim_start().to_string(); return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,_a| Ok(Value::string(s.clone()))))))); }
            if key == "trimEnd" { let s = s.trim_end().to_string(); return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,_a| Ok(Value::string(s.clone()))))))); }
            if key == "startsWith" { let s = s.clone(); return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| Ok(Value::Bool(s.starts_with(&a.first().map(|v|v.to_string()).unwrap_or_default())))))))); }
            if key == "endsWith" { let s = s.clone(); return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| Ok(Value::Bool(s.ends_with(&a.first().map(|v|v.to_string()).unwrap_or_default())))))))); }
            if key == "includes" { let s = s.clone(); return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| Ok(Value::Bool(s.contains(&a.first().map(|v|v.to_string()).unwrap_or_default())))))))); }
            if key == "toUpperCase" { let s = s.to_uppercase(); return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,_a| Ok(Value::string(s.clone()))))))); }
            if key == "toLowerCase" { let s = s.to_lowercase(); return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,_a| Ok(Value::string(s.clone()))))))); }
            if key == "search" { let s = s.clone(); return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| {
                let pat = a.first().cloned().unwrap_or(Value::Undefined);
                let (src, flags) = regex_source_and_flags(&pat);
                let idx = crate::regex::find_matches_with_flags(&src, &flags, &s, false).into_iter().next().map(|(i,_)| utf16_offset(&s, i) as f64).unwrap_or(-1.0);
                Ok(Value::Number(idx))
            }))))); }
            if key == "concat" {
                let s = s.clone();
                return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |it, _t, a| {
                    let mut out = s.to_string();
                    // `concat` stringifies each argument, so an object answers
                    // with its own `toString` (`'x'.concat(new Date(0))`).
                    for x in a {
                        out.push_str(&it.to_primitive(&x, true)?.to_string());
                    }
                    Ok(Value::string(out))
                })))));
            }
            if key == "charAt" { let s = s.clone(); return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| { let i=a.first().map(|v|v.to_number() as usize).unwrap_or(0); Ok(Value::string(utf16_char_at_rc(&s, i).unwrap_or_default())) }))))); }
            if key == "charCodeAt" { let s = s.clone(); return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| { let i=a.first().map(|v|v.to_number() as usize).unwrap_or(0); Ok(Value::Number(utf16_unit_at_rc(&s, i).map(|u| u as f64).unwrap_or(f64::NAN))) }))))); }
            if key == "codePointAt" { let s = s.clone(); return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| { let i=a.first().map(|v|v.to_number() as usize).unwrap_or(0); Ok(utf16_code_point_at_rc(&s, i).map(|u| Value::Number(u as f64)).unwrap_or(Value::Undefined)) }))))); }
            if key == "at" { let s = s.clone(); return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| { let len = utf16_len_rc(&s) as i64; let mut i = a.first().map(|v| v.to_number() as i64).unwrap_or(0); if i < 0 { i += len; } if i < 0 || i >= len { return Ok(Value::Undefined); } Ok(utf16_char_at_rc(&s, i as usize).map(Value::string).unwrap_or(Value::Undefined)) }))))); }
            if key == "replace" {
                let s = s.clone();
                return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |it, _t, a| {
                    let pattern = a.first().cloned().unwrap_or(Value::Undefined);
                    let to = a.get(1).cloned().unwrap_or(Value::Undefined);
                    // Only a regex object takes the stateful path; a string
                    // pattern is one plain replacement.
                    let re = match &pattern {
                        Value::Object(o) if is_regexp(&pattern) => o.clone(),
                        // A string pattern: one plain replacement, or a
                        // callback for it.
                        _ => {
                            return Ok(Value::string(replace_substring(
                                it,
                                &s,
                                &pattern.to_string(),
                                &to,
                                false,
                            )?))
                        }
                    };
                    let (src, flags) = regex_source_and_flags(&pattern);
                    Ok(Value::string(regex_replace_with(
                        it, &re, &src, &flags, &s, &to,
                    )?))
                })))));
            }
            if key == "replaceAll" {
                let s = s.clone();
                return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |it, _t, a| {
                    let pattern = a.first().cloned().unwrap_or(Value::Undefined);
                    let to = a.get(1).cloned().unwrap_or(Value::Undefined);
                    // A string pattern is not a regex: every occurrence is
                    // replaced from the stringified value (`replace` does the
                    // same, a callback included).
                    let re = match &pattern {
                        Value::Object(o) if is_regexp(&pattern) => o.clone(),
                        // A string pattern: every occurrence, or a callback for
                        // each of them.
                        _ => {
                            return Ok(Value::string(replace_substring(
                                it,
                                &s,
                                &pattern.to_string(),
                                &to,
                                true,
                            )?))
                        }
                    };
                    let (src, flags) = regex_source_and_flags(&pattern);
                    // `replaceAll` demands `g`: without it the spec throws instead
                    // of quietly replacing the first match only.
                    if !flags.contains('g') {
                        return Err(Error::new(
                            "TypeError: String.prototype.replaceAll called with a non-global RegExp argument",
                        ));
                    }
                    // Every match from the start — `lastIndex` is neither read nor
                    // left behind, the global scan ends at 0 — with exactly
                    // `replace`'s substitution (`$&`, `$1`, `$<name>`, `$$`).
                    Ok(Value::string(regex_replace_with(
                        it, &re, &src, &flags, &s, &to,
                    )?))
                })))));
            }
            if key == "split" {
                let s = s.clone();
                return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i, _t, a| {
                    let sep_val = a.first().cloned().unwrap_or(Value::Undefined);
                    if matches!(sep_val, Value::Undefined) {
                        return Ok(Value::array(vec![Value::string(s.to_string())]));
                    }
                    if is_regexp(&sep_val) {
                        let (src, flags) = regex_source_and_flags(&sep_val);
                        // Stickiness never restricts `split`: the spec splits with
                        // a sticky copy retried at every index, which finds exactly
                        // what a plain scan finds, and it ignores `lastIndex`.
                        let flags = flags.replace('y', "");
                        let mut parts = Vec::new();
                        let mut last = 0;
                        for (a, b) in crate::regex::find_matches_with_flags(&src, &flags, &s, true) {
                            if a < last { continue; }
                            parts.push(Value::string(chars_slice(&s, last, a)));
                            last = b;
                        }
                        parts.push(Value::string(chars_slice(&s, last, s.chars().count())));
                        return Ok(Value::array(parts));
                    }
                    let sep = sep_val.to_string();
                    let parts: Vec<Value> = if sep.is_empty() {
                        // One entry per UTF-16 unit, so `split('').length` is
                        // `.length`; a pair's second unit has no character here.
                        (0..utf16_len(&s))
                            .map(|i| Value::string(utf16_char_at(&s, i).unwrap_or_default()))
                            .collect()
                    } else {
                        s.split(&sep).map(|p| Value::string(p.to_string())).collect()
                    };
                    Ok(Value::array(parts))
                })))));
            }
            if key == "match" {
                let s = s.clone();
                return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| {
                    let pattern = a.first().cloned().unwrap_or(Value::Undefined);
                    let (src, flags) = regex_source_and_flags(&pattern);
                    // A non-global `match` is `exec`: the same array (match, its
                    // groups, the offset in UTF-16 units), and for a sticky regex
                    // the same `lastIndex` start, so the two agree.
                    if !flags.contains('g') {
                        if let Value::Object(re) = &pattern {
                            if is_regexp(&pattern) {
                                return Ok(regex_exec(re, &src, &flags, &s, false));
                            }
                        }
                        return Ok(crate::regex::find(&src, &flags, &s, false)
                            .into_iter()
                            .next()
                            .map(|m| match_array(&s, &m))
                            .unwrap_or(Value::Null));
                    }
                    let ms = crate::regex::find_matches_with_flags(&src, &flags, &s, true);
                    // A global `match` runs its own scan from the start and leaves
                    // `lastIndex` at 0: the spec resets it before and after, and the
                    // final failed attempt would too.
                    if let Value::Object(re) = &pattern {
                        if is_regexp(&pattern) {
                            re.borrow_mut().set("lastIndex", Value::Number(0.0));
                        }
                    }
                    if ms.is_empty() {
                        return Ok(Value::Null);
                    }
                    let out: Vec<Value> = ms
                        .into_iter()
                        .map(|(a, b)| Value::string(chars_slice(&s, a, b)))
                        .collect();
                    Ok(Value::array(out))
                })))));
            }
            if key == "padStart" { let s = s.clone(); return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| {
                let target = a.first().map(|v| v.to_number() as usize).unwrap_or(0);
                let pad = a.get(1).map(|v| v.to_string()).unwrap_or_else(|| " ".to_string());
                let len = utf16_len_rc(&s);
                if len >= target || pad.is_empty() { return Ok(Value::string(s.to_string())); }
                let mut filler = String::new();
                while utf16_len(&filler) < target - len {
                    filler.push_str(&pad);
                }
                Ok(Value::string(format!(
                    "{}{}",
                    utf16_slice(&filler, 0, target - len),
                    s
                )))
            }))))); }
            if key == "padEnd" { let s = s.clone(); return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| {
                let target = a.first().map(|v| v.to_number() as usize).unwrap_or(0);
                let pad = a.get(1).map(|v| v.to_string()).unwrap_or_else(|| " ".to_string());
                let len = utf16_len_rc(&s);
                if len >= target || pad.is_empty() { return Ok(Value::string(s.to_string())); }
                let mut filler = String::new();
                while utf16_len(&filler) < target - len {
                    filler.push_str(&pad);
                }
                Ok(Value::string(format!(
                    "{}{}",
                    s,
                    utf16_slice(&filler, 0, target - len)
                )))
            }))))); }
            if key == "repeat" { let s = s.clone(); return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_i,_t,a| {
                let count = a.first().map(|v| v.to_number() as usize).unwrap_or(0);
                let mut result = String::new();
                for _ in 0..count { result.push_str(&s); }
                Ok(Value::string(result))
            }))))); }
            if key == "matchAll" { let s = s.clone(); return Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(move |_it,_t,a| {
                let pattern = a.first().cloned().unwrap_or(Value::Undefined);
                let (src, flags) = regex_source_and_flags(&pattern);
                // `matchAll` refuses anything but a global regex (a string
                // argument has no flags either), as the spec requires.
                if !flags.contains('g') {
                    return Err(Error::new(
                        "TypeError: String.prototype.matchAll called with a non-global RegExp argument",
                    ));
                }
                // The spec iterates over a *copy* of the regex seeded with its
                // `lastIndex`, so the scan starts there and the original's state is
                // left alone.
                let from = match &pattern {
                    Value::Object(re) => scan_start(re, &s, true),
                    _ => Some(0),
                };
                let entries: Vec<Value> = match from {
                    None => Vec::new(),
                    Some(from) => crate::regex::find_from(&src, &flags, &s, from, true)
                        .iter()
                        .map(|m| match_array(&s, m))
                        .collect(),
                };
                Ok(Value::array(entries))
            }))))); }
            Ok(string_prop(s, key))
    }
}
