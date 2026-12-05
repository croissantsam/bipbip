use super::*;

/// Expand `$$`, `$&`, `$1`…`$9` and `$<name>` in a string replacement, using
/// the capture spans of the match being replaced (an unmatched group expands
/// to the empty string).
fn expand_replacement(text: &str, m: &crate::regex::Match, rep: &str) -> String {
    if !rep.contains('$') {
        return rep.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let slice = |a: usize, b: usize| {
        chars[a.min(chars.len())..b.min(chars.len())].iter().collect::<String>()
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
                d if d.is_ascii_digit() && d != '0' => {
                    let n = d as usize - '0' as usize;
                    if n <= m.groups.len() {
                        if let Some((a, b)) = m.groups[n - 1] {
                            out.push_str(&slice(a, b));
                        }
                        i += 2;
                        continue;
                    }
                }
                '<' => {
                    if let Some(close) = rep[i + 2..].iter().position(|c| *c == '>') {
                        let name: String = rep[i + 2..i + 2 + close].iter().collect();
                        if let Some(gi) = m.names.iter().position(|n| n.as_deref() == Some(name.as_str())) {
                            if let Some(Some((a, b))) = m.groups.get(gi) {
                                out.push_str(&slice(*a, *b));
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

impl<'a> Interpreter<'a> {
    /// `String` member access: length, indices, character access and the
    /// string/regex methods.
    pub(crate) fn member_string(&mut self, o: &Value, key: &str) -> Result<Value> {
        let Value::String(s) = o else { return Ok(Value::Undefined) };
            if let Ok(idx) = key.parse::<usize>() {
                if let Some(c) = s.chars().nth(idx) {
                    return Ok(Value::string(c.to_string()));
                }
            }
            if key == "length" {
                return Ok(Value::Number(s.chars().count() as f64));
            }
            if key == "toString" || key == "valueOf" {
                let sv = s.to_string();
                return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                    move |_i, _t, _a| Ok(Value::string(sv.clone())),
                )))));
            }
            if key == "indexOf" {
                let s = s.clone();
                return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                    move |_it, _t, args| {
                        let needle = args.first().map(|v| v.to_string()).unwrap_or_default();
                        let from: i64 = args.get(1).map(|v| v.to_number() as i64).unwrap_or(0);
                        let chars: Vec<char> = s.chars().collect();
                        let len = chars.len() as i64;
                        // Clamp fromIndex: negative counts from the end, > len pins to len.
                        let start = if from < 0 { (len + from).max(0) } else { from.min(len) } as usize;
                        if needle.is_empty() {
                            return Ok(Value::Number(start as f64));
                        }
                        let hay: String = chars[start..].iter().collect();
                        let idx = hay
                            .find(&needle)
                            .map(|i| hay[..i].chars().count() as i64 + start as i64)
                            .unwrap_or(-1);
                        Ok(Value::Number(idx as f64))
                    },
                )))));
            }
            if key == "substring" {
                let s = s.clone();
                return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                    move |_it, _t, args| {
                        let chars: Vec<char> = s.chars().collect();
                        let len = chars.len() as i64;
                        let mut a = args.first().map(|v| v.to_number() as i64).unwrap_or(0).max(0).min(len);
                        let mut b = args.get(1).map(|v| v.to_number() as i64).unwrap_or(len).max(0).min(len);
                        if a > b { std::mem::swap(&mut a, &mut b); }
                        let out: String = chars[a as usize..b as usize].iter().collect();
                        Ok(Value::string(out))
                    },
                )))));
            }
            if key == "slice" {
                let s = s.clone();
                return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                    move |_it, _t, args| {
                        let chars: Vec<char> = s.chars().collect();
                        let len = chars.len() as i64;
                        let mut a = args.first().map(|v| v.to_number() as i64).unwrap_or(0);
                        if a < 0 { a = (len + a).max(0); } else { a = a.min(len); }
                        let mut b = args.get(1).map(|v| v.to_number() as i64).unwrap_or(len);
                        if b < 0 { b = (len + b).max(0); } else { b = b.min(len); }
                        if b < a { b = a; }
                        let out: String = chars[a as usize..b as usize].iter().collect();
                        Ok(Value::string(out))
                    },
                )))));
            }
            if key == "substr" {
                let s = s.clone();
                return Ok(Value::Function(Rc::new(Function::Native(Box::new(
                    move |_i, _t, args| {
                        let chars: Vec<char> = s.chars().collect();
                        let len = chars.len() as i64;
                        let mut start = args.first().map(|v| v.to_number() as i64).unwrap_or(0);
                        if start < 0 { start = (len + start).max(0); } else { start = start.min(len); }
                        let count = args.get(1).map(|v| v.to_number() as i64).unwrap_or(len);
                        let end = (start + count.max(0)).min(len).max(start) as usize;
                        Ok(Value::string(chars[start as usize..end].iter().collect::<String>()))
                    },
                )))));
            }
            if key == "trim" { let s = s.trim().to_string(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,_a| Ok(Value::string(s.clone()))))))); }
            // trimStart/trimEnd/startsWith/endsWith/includes/toUpperCase/toLowerCase/charAt/replace/split
            if key == "trimStart" { let s = s.trim_start().to_string(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,_a| Ok(Value::string(s.clone()))))))); }
            if key == "trimEnd" { let s = s.trim_end().to_string(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,_a| Ok(Value::string(s.clone()))))))); }
            if key == "startsWith" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| Ok(Value::Bool(s.starts_with(&a.first().map(|v|v.to_string()).unwrap_or_default())))))))); }
            if key == "endsWith" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| Ok(Value::Bool(s.ends_with(&a.first().map(|v|v.to_string()).unwrap_or_default())))))))); }
            if key == "includes" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| Ok(Value::Bool(s.contains(&a.first().map(|v|v.to_string()).unwrap_or_default())))))))); }
            if key == "toUpperCase" { let s = s.to_uppercase(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,_a| Ok(Value::string(s.clone()))))))); }
            if key == "toLowerCase" { let s = s.to_lowercase(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,_a| Ok(Value::string(s.clone()))))))); }
            if key == "search" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
                let pat = a.first().cloned().unwrap_or(Value::Undefined);
                let (src, flags) = if let Value::Object(o) = &pat {
                    let b = o.borrow();
                    (
                        b.get("source").map(|v| v.to_string()).unwrap_or_default(),
                        b.get("flags").map(|v| v.to_string()).unwrap_or_default(),
                    )
                } else {
                    (pat.to_string(), String::new())
                };
                let idx = crate::regex::find_matches_with_flags(&src, &flags, &s, false).into_iter().next().map(|(i,_)| i as f64).unwrap_or(-1.0);
                Ok(Value::Number(idx))
            }))))); }
            if key == "concat" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| { let mut out = s.to_string(); for x in a { out.push_str(&x.to_string()); } Ok(Value::string(out)) }))))); }
            if key == "charAt" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| { let i=a.first().map(|v|v.to_number() as usize).unwrap_or(0); let ch=s.chars().nth(i).map(|c|c.to_string()).unwrap_or_default(); Ok(Value::string(ch)) }))))); }
            if key == "charCodeAt" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| { let i=a.first().map(|v|v.to_number() as usize).unwrap_or(0); match s.chars().nth(i) { Some(c) => Ok(Value::Number(c as u32 as f64)), None => Ok(Value::Number(f64::NAN)) } }))))); }
            if key == "codePointAt" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| { let i=a.first().map(|v|v.to_number() as usize).unwrap_or(0); match s.chars().nth(i) { Some(c) => Ok(Value::Number(c as u32 as f64)), None => Ok(Value::Undefined) } }))))); }
            if key == "at" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| { let chars: Vec<char> = s.chars().collect(); let len = chars.len() as i64; let mut i = a.first().map(|v| v.to_number() as i64).unwrap_or(0); if i < 0 { i += len; } if i < 0 || i >= len { return Ok(Value::Undefined); } Ok(Value::string(chars[i as usize].to_string())) }))))); }
            if key == "replace" {
                let s = s.clone();
                return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, a| {
                    let pattern = a.first().cloned().unwrap_or(Value::Undefined);
                    let to = a.get(1).cloned().unwrap_or(Value::Undefined);
                    let is_regex = matches!(&pattern, Value::Object(o) if matches!(o.borrow().get("__isRegExp"), Some(Value::Bool(true))));
                    if is_regex {
                        let (src, flags) = if let Value::Object(o) = &pattern {
                            let b = o.borrow();
                            (
                                b.get("source").map(|v| v.to_string()).unwrap_or_default(),
                                b.get("flags").map(|v| v.to_string()).unwrap_or_default(),
                            )
                        } else {
                            (String::new(), String::new())
                        };
                        match &to {
                            Value::Function(_) => {
                                let mut failure: Option<Error> = None;
                                let out = crate::regex::replace_with_flags(&src, &flags, &s, |m| {
                                    let chars: Vec<char> = s.chars().collect();
                                    let slice = |a: usize, b: usize| {
                                        chars[a.min(chars.len())..b.min(chars.len())].iter().collect::<String>()
                                    };
                                    // JS calls the replacer with (match, p1…, offset, string).
                                    let mut argv = vec![Value::string(slice(m.start, m.end))];
                                    for g in &m.groups {
                                        argv.push(match g {
                                            Some((a, b)) => Value::string(slice(*a, *b)),
                                            None => Value::Undefined,
                                        });
                                    }
                                    argv.push(Value::Number(m.start as f64));
                                    argv.push(Value::string(s.to_string()));
                                    match it.invoke(Value::Undefined, to.clone(), argv) {
                                        Ok(v) => v.to_string(),
                                        // A throwing replacer propagates instead of
                                        // silently replacing the match with "".
                                        Err(e) => {
                                            failure = Some(e);
                                            String::new()
                                        }
                                    }
                                });
                                if let Some(e) = failure {
                                    return Err(e);
                                }
                                Ok(Value::string(out))
                            }
                            _ => {
                                let rep = to.to_string();
                                let out = crate::regex::replace_with_flags(&src, &flags, &s, |m| {
                                    expand_replacement(&s, m, &rep)
                                });
                                Ok(Value::string(out))
                            }
                        }
                    } else {
                        let from = pattern.to_string();
                        let rep = to.to_string();
                        Ok(Value::string(s.replacen(&from, &rep, 1)))
                    }
                })))));
            }
            if key == "replaceAll" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| { let from=a.first().map(|v|v.to_string()).unwrap_or_default(); let to=a.get(1).map(|v|v.to_string()).unwrap_or_default(); Ok(Value::string(s.replace(&from,&to))) }))))); }
            if key == "split" {
                let s = s.clone();
                return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, a| {
                    let sep_val = a.first().cloned().unwrap_or(Value::Undefined);
                    if matches!(sep_val, Value::Undefined) {
                        return Ok(Value::array(vec![Value::string(s.to_string())]));
                    }
                    if let Value::Object(o) = &sep_val {
                        let ob = o.borrow();
                        if matches!(ob.get("__isRegExp"), Some(Value::Bool(true))) {
                            let src = ob.get("source").map(|v| v.to_string()).unwrap_or_default();
                            let flags = ob.get("flags").map(|v| v.to_string()).unwrap_or_default();
                            let spans = crate::regex::find_matches_with_flags(&src, &flags, &s, true);
                            let chars: Vec<char> = s.chars().collect();
                            let mut parts = Vec::new();
                            let mut last = 0;
                            for (a, b) in spans {
                                if a < last { continue; }
                                parts.push(Value::string(chars[last..a].iter().collect::<String>()));
                                last = b;
                            }
                            parts.push(Value::string(chars[last..].iter().collect::<String>()));
                            return Ok(Value::array(parts));
                        }
                    }
                    let sep = sep_val.to_string();
                    let parts: Vec<Value> = if sep.is_empty() {
                        s.chars().map(|c| Value::string(c.to_string())).collect()
                    } else {
                        s.split(&sep).map(|p| Value::string(p.to_string())).collect()
                    };
                    Ok(Value::array(parts))
                })))));
            }
            if key == "match" {
                let s = s.clone();
                return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
                    let pattern = a.first().cloned().unwrap_or(Value::Undefined);
                    let (src, flags) = if let Value::Object(o) = &pattern {
                        let ob = o.borrow();
                        if matches!(ob.get("__isRegExp"), Some(Value::Bool(true))) {
                            (
                                ob.get("source").map(|v| v.to_string()).unwrap_or_default(),
                                ob.get("flags").map(|v| v.to_string()).unwrap_or_default(),
                            )
                        } else {
                            (pattern.to_string(), String::new())
                        }
                    } else {
                        (pattern.to_string(), String::new())
                    };
                    let global = flags.contains('g');
                    let ms = crate::regex::find_matches_with_flags(&src, &flags, &s, global);
                    if ms.is_empty() {
                        return Ok(Value::Null);
                    }
                    let mut out = Vec::new();
                    for (a, b) in ms {
                        out.push(Value::string(s.chars().skip(a).take(b - a).collect::<String>()));
                    }
                    Ok(Value::array(out))
                })))));
            }
            if key == "padStart" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
                let target_len = a.first().map(|v| v.to_number() as usize).unwrap_or(0);
                let pad = a.get(1).map(|v| v.to_string()).unwrap_or_else(|| " ".to_string());
                if s.len() >= target_len || pad.is_empty() { return Ok(Value::string(s.to_string())); }
                let mut result = String::new();
                let pad_chars: Vec<char> = pad.chars().collect();
                while result.chars().count() + s.len() < target_len {
                    result.extend(pad_chars.iter().cloned());
                }
                let needed = target_len - s.len();
                let take = needed.min(result.chars().count());
                let pad_part: String = result.chars().take(take).collect();
                Ok(Value::string(format!("{}{}", pad_part, s)))
            }))))); }
            if key == "padEnd" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
                let target_len = a.first().map(|v| v.to_number() as usize).unwrap_or(0);
                let pad = a.get(1).map(|v| v.to_string()).unwrap_or_else(|| " ".to_string());
                if s.len() >= target_len || pad.is_empty() { return Ok(Value::string(s.to_string())); }
                let mut result = s.to_string();
                let pad_chars: Vec<char> = pad.chars().collect();
                while result.len() < target_len {
                    result.extend(pad_chars.iter().cloned());
                }
                result.truncate(target_len);
                Ok(Value::string(result))
            }))))); }
            if key == "repeat" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |_i,_t,a| {
                let count = a.first().map(|v| v.to_number() as usize).unwrap_or(0);
                let mut result = String::new();
                for _ in 0..count { result.push_str(&s); }
                Ok(Value::string(result))
            }))))); }
            if key == "matchAll" { let s = s.clone(); return Ok(Value::Function(Rc::new(Function::Native(Box::new(move |it,_t,a| {
                let pattern = a.first().cloned().unwrap_or(Value::Undefined);
                let (src, flags) = if let Value::Object(o) = &pattern {
                    let ob = o.borrow();
                    (
                        ob.get("source").map(|v| v.to_string()).unwrap_or_default(),
                        ob.get("flags").map(|v| v.to_string()).unwrap_or_default(),
                    )
                } else {
                    (String::new(), String::new())
                };
                let matches = crate::regex::find_matches_with_flags(&src, &flags, &s, true);
                let mut out = Vec::new();
                for (a, b) in matches {
                    let m: String = s.chars().skip(a).take(b - a).collect();
                    let arr = Value::array(vec![Value::string(m)]);
                    if let Value::Object(o) = &arr { o.borrow_mut().set("index", Value::Number(a as f64)); }
                    out.push(arr);
                }
                Ok(Value::array(out))
            }))))); }
            Ok(string_prop(s, key))
    }
}
