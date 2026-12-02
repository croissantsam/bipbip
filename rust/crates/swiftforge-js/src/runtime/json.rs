use super::*;

/// Minimal JSON.stringify for numbers, strings, arrays, and plain objects.
pub(crate) fn json_stringify(v: &Value) -> String {
    match v {
        Value::Undefined | Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => {
            if n.is_finite() {
                fmt_number_pub(*n)
            } else {
                "null".to_string()
            }
        }
        Value::String(s) => json_quote(s),
        Value::Object(o) => {
            let o = o.borrow();
            if o.is_array {
                let parts: Vec<String> = o.elements.iter().map(json_stringify).collect();
                format!("[{}]", parts.join(","))
            } else {
                let parts: Vec<String> = o
                    .ordered()
                    .into_iter()
                    .filter(|(k, _)| !k.starts_with(SYMBOL_KEY_PREFIX))
                    .map(|(k, val)| format!("{}:{}", json_quote(&k), json_stringify(&val)))
                    .collect();
                format!("{{{}}}", parts.join(","))
            }
        }
        _ => "null".to_string(),
    }
}

/// Extract parenthesized subpatterns from a regex source for callback args.
pub(crate) fn regex_group_patterns(src: &str) -> Vec<String> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\\' {
            i += 2;
            continue;
        }
        if chars[i] == '(' {
            let start = i + 1;
            let mut depth = 1;
            i += 1;
            while i < chars.len() && depth > 0 {
                if chars[i] == '\\' { i += 2; continue; }
                if chars[i] == '(' { depth += 1; }
                if chars[i] == ')' { depth -= 1; }
                if depth > 0 { i += 1; }
            }
            out.push(chars[start..i.min(chars.len())].iter().collect());
        }
        i += 1;
    }
    out
}

/// Minimal JSON.parse: objects, arrays, strings, numbers, bools, null.
pub(crate) fn json_parse(s: &str) -> Value {
    let b: Vec<char> = s.chars().collect();
    let mut i = 0;
    let v = parse_json_value(&b, &mut i);
    v.unwrap_or(Value::Null)
}

pub(crate) fn skip_ws(b: &[char], i: &mut usize) {
    while *i < b.len() && b[*i].is_whitespace() { *i += 1; }
}

pub(crate) fn parse_json_value(b: &[char], i: &mut usize) -> Option<Value> {
    skip_ws(b, i);
    match b.get(*i)? {
        '{' => {
            *i += 1;
            let o = Value::object();
            loop {
                skip_ws(b, i);
                if b.get(*i) == Some(&'}') { *i += 1; break; }
                let key = parse_json_string(b, i)?;
                skip_ws(b, i);
                if b.get(*i) == Some(&':') { *i += 1; }
                let val = parse_json_value(b, i)?;
                o.as_object().borrow_mut().set(&key, val);
                skip_ws(b, i);
                if b.get(*i) == Some(&',') { *i += 1; }
            }
            Some(o)
        }
        '[' => {
            *i += 1;
            let mut arr = Vec::new();
            loop {
                skip_ws(b, i);
                if b.get(*i) == Some(&']') { *i += 1; break; }
                arr.push(parse_json_value(b, i)?);
                skip_ws(b, i);
                if b.get(*i) == Some(&',') { *i += 1; }
            }
            Some(Value::array(arr))
        }
        '"' => parse_json_string(b, i).map(Value::string),
        't' | 'f' | 'n' => {
            let rest: String = b[*i..].iter().collect();
            if rest.starts_with("true") { *i += 4; Some(Value::Bool(true)) }
            else if rest.starts_with("false") { *i += 5; Some(Value::Bool(false)) }
            else if rest.starts_with("null") { *i += 4; Some(Value::Null) }
            else { None }
        }
        _ => {
            let start = *i;
            while *i < b.len() && (b[*i].is_ascii_digit() || b[*i]=='-'||b[*i]=='+'||b[*i]=='.'||b[*i]=='e'||b[*i]=='E') { *i += 1; }
            let n: String = b[start..*i].iter().collect();
            n.parse().ok().map(Value::Number)
        }
    }
}

pub(crate) fn parse_json_string(b: &[char], i: &mut usize) -> Option<String> {
    if b.get(*i) != Some(&'"') { return None; }
    *i += 1;
    let mut s = String::new();
    while let Some(&c) = b.get(*i) {
        *i += 1;
        match c {
            '"' => return Some(s),
            '\\' => { if let Some(&e)=b.get(*i){ *i+=1; s.push(match e {'n'=>'\n','t'=>'\t','r'=>'\r',o=>o}); } }
            c => s.push(c),
        }
    }
    None
}

pub(crate) fn json_quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}
