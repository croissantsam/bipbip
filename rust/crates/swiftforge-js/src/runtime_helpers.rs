/// Whether a statement is a loop (or the `for`-desugar wrapper — `NoScopeBlock`
/// for `var`/expression inits, `Block` for lexical `let`/`const` inits — that
/// wraps one), so a label on it binds `break`/`continue label` to that loop.
fn is_loop_stmt(s: &Stmt) -> bool {
    match s {
        Stmt::While { .. } | Stmt::DoWhile { .. } | Stmt::ForOf { .. } | Stmt::ForIn { .. } => true,
        Stmt::NoScopeBlock(v) | Stmt::Block(v) => matches!(v.last(), Some(Stmt::While { .. })),
        _ => false,
    }
}

/// The byte offset carried by a call's callee expression, for error reporting.
fn callee_offset(callee: &Expr) -> usize {
    match callee {
        Expr::IdentAt(_, off) => *off,
        Expr::Member { object, .. } => callee_offset(object),
        Expr::OptionalChain { object, .. } => callee_offset(object),
        _ => 0,
    }
}

thread_local! {
    static LAST_CALLEE: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// Resolve a relative specifier against a base URL (RFC 3986-ish join).
fn resolve_url(base: &str, spec: &str) -> String {
    // Split base into dir + last segment.
    let (dir, _) = match base.rfind('/') {
        Some(i) => (&base[..=i], &base[i + 1..]),
        None => ("", base),
    };
    let joined = format!("{dir}{spec}");
    // Normalize ./ and ../ segments.
    let mut parts: Vec<&str> = Vec::new();
    for seg in joined.split('/') {
        match seg {
            "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

/// Resolve an absolute-path specifier (`/foo/bar`) against the origin
/// (`scheme://host[:port]`) of `base`, preserving any base path prefix is
/// intentionally dropped (absolute paths are origin-relative).
fn resolve_origin(base: &str, spec: &str) -> String {
    let after_scheme = match base.find("://") {
        Some(i) => &base[i + 3..],
        None => return spec.to_string(),
    };
    let origin_end = after_scheme.find('/').map(|j| j).unwrap_or(after_scheme.len());
    let origin = &base[..base.find("://").unwrap() + 3 + origin_end];
    format!("{origin}{spec}")
}

thread_local! {
    /// Function prototypes: function pointer -> prototype object.
    static FN_PROTOS: std::cell::RefCell<std::collections::HashMap<usize, Value>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

fn fn_proto_get(f: &Value) -> Option<Value> {
    if let Value::Function(rc) = f {
        let ptr = Rc::as_ptr(rc) as usize;
        return FN_PROTOS.with(|m| m.borrow().get(&ptr).cloned());
    }
    None
}

/// Set a static property on a function value (stored in `FN_PROPS`, which
/// `get_member` consults for functions).
fn set_fn_prop(f: &Rc<Function>, key: &str, v: Value) {
    let ptr = Rc::as_ptr(f) as usize;
    FN_PROPS.with(|m| {
        m.borrow_mut().entry(ptr).or_default().borrow_mut().insert(key.to_string(), v);
    });
}

fn fn_proto_get_or_create(f: &Rc<Function>) -> Value {
    let ptr = Rc::as_ptr(f) as usize;
    FN_PROTOS.with(|m| {
        let mut m = m.borrow_mut();
        m.entry(ptr).or_insert_with(|| Value::object()).clone()
    })
}

/// Walk an object's prototype chain looking for `key`.
fn walk_proto(o: &Object, key: &str) -> Option<Value> {
    let mut cur = o.proto.clone();
    while let Some(p) = cur {
        if let Value::Object(po) = &p {
            let po = po.borrow();
            if let Some(v) = po.get(key) {
                return Some(v.clone());
            }
            cur = po.proto.clone();
        } else {
            break;
        }
    }
    None
}

fn module_get(exports: &Value, name: &str) -> Value {
    if let Value::Object(o) = exports {
        if let Some(v) = o.borrow().get(name) {
            return v.clone();
        }
        // CJS interop: `import X from '...'` with no default -> the namespace.
        if name == "default" {
            return exports.clone();
        }
    }
    Value::Undefined
}

/// Minimal JSON.stringify for numbers, strings, arrays, and plain objects.
fn json_stringify(v: &Value) -> String {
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
fn regex_group_patterns(src: &str) -> Vec<String> {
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
fn json_parse(s: &str) -> Value {
    let b: Vec<char> = s.chars().collect();
    let mut i = 0;
    let v = parse_json_value(&b, &mut i);
    v.unwrap_or(Value::Null)
}

fn skip_ws(b: &[char], i: &mut usize) {
    while *i < b.len() && b[*i].is_whitespace() { *i += 1; }
}

fn parse_json_value(b: &[char], i: &mut usize) -> Option<Value> {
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

fn parse_json_string(b: &[char], i: &mut usize) -> Option<String> {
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

fn json_quote(s: &str) -> String {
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

/// Array constructor with a prototype carrying generic methods that operate on
/// `this` (so Array.prototype.indexOf.call(arr, x) works).
fn array_ctor() -> Value {
    let proto = Value::object();
    proto.as_object().borrow_mut().set(
        "indexOf",
        Value::Function(Rc::new(Function::Native(Box::new(|_i, this, args| {
            let needle = args.first().cloned().unwrap_or(Value::Undefined);
            if let Value::Object(o) = &this {
                let o = o.borrow();
                let idx = o.elements.iter().position(|v| v.strict_eq(&needle));
                return Ok(Value::Number(idx.map(|i| i as f64).unwrap_or(-1.0)));
            }
            Ok(Value::Number(-1.0))
        })))),
    );
    proto.as_object().borrow_mut().set(
        "forEach",
        Value::Function(Rc::new(Function::Native(Box::new(|it, this, args| {
            let cb = args.first().cloned().unwrap_or(Value::Undefined);
            if let Value::Object(o) = &this {
                let items = o.borrow().elements.clone();
                for (i, v) in items.into_iter().enumerate() {
                    let _ = it.invoke(Value::Undefined, cb.clone(), vec![v, Value::Number(i as f64)]);
                }
            }
            Ok(Value::Undefined)
        })))),
    );
    let f = Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| Ok(Value::array(Vec::new()))))));
    if let Value::Function(fun) = &f {
        set_fn_prop(fun, "prototype", proto.clone());
        // Array.from(iterable)
        set_fn_prop(fun, "from", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
            let src = a.first().cloned().unwrap_or(Value::Undefined);
            if let Value::Object(o) = &src {
                let o = o.borrow();
                if o.is_array { return Ok(Value::array(o.elements.clone())); }
                // array-like / keys
                if !o.elements.is_empty() { return Ok(Value::array(o.elements.clone())); }
            }
            Ok(Value::array(Vec::new()))
        })))));
        set_fn_prop(fun, "isArray", Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, a| {
            let is_array = matches!(a.first(), Some(Value::Object(o)) if o.borrow().is_array);
            Ok(Value::Bool(is_array))
        })))));
    }
    // `Array.prototype` is materialised by `get_member` from FN_PROTOS, not
    // from a plain "prototype" property on the function object. Copy the
    // methods there so `Array.prototype.indexOf.call(...)` works.
    if let Value::Function(fun) = &f {
        let canonical = fn_proto_get_or_create(fun);
        if let (Value::Object(src), Value::Object(dst)) = (&proto, &canonical) {
            let methods: Vec<(String, Value)> = src.borrow().ordered();
            for (k, v) in methods { dst.borrow_mut().set(&k, v); }
        }
    }
    f
}

/// `String(x)` / `Number(x)` / `Boolean(x)` global constructors. Called as
/// functions they must return the primitive conversion (the old stub returned
/// `undefined`, which broke string coercion in real suite code).
fn primitive_ctor(kind: &str) -> Value {
    let kind = kind.to_string();
    Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, a| {
        let v = a.first().cloned().unwrap_or(Value::Undefined);
        Ok(match kind.as_str() {
            "String" => Value::string(v.to_string()),
            "Number" => Value::Number(v.to_number()),
            "Boolean" => Value::Bool(v.is_truthy()),
            _ => Value::Undefined,
        })
    }))))
}

pub(crate) fn make_symbol(desc: Option<String>) -> Value {
    let desc_rc: Option<Rc<str>> = desc.map(Rc::from);
    let id = SYMBOL_COUNTER.with(|c| {
        let n = c.get() + 1;
        c.set(n);
        n
    });
    SYMBOL_META.with(|m| {
        m.borrow_mut().insert(id, desc_rc.clone());
    });
    Value::Symbol(id, desc_rc)
}

pub(crate) fn symbol_for(key: &str) -> Value {
    if let Some((id, desc)) = SYMBOL_REGISTRY.with(|r| r.borrow().get(key).cloned()) {
        return Value::Symbol(id, desc);
    }
    let key_rc: Rc<str> = Rc::from(key);
    let id = SYMBOL_COUNTER.with(|c| {
        let n = c.get() + 1;
        c.set(n);
        n
    });
    SYMBOL_META.with(|m| {
        m.borrow_mut().insert(id, Some(key_rc.clone()));
    });
    SYMBOL_REGISTRY.with(|r| {
        r.borrow_mut().insert(key.to_string(), (id, Some(key_rc.clone())));
    });
    SYMBOL_KEY_FOR.with(|kf| {
        kf.borrow_mut().insert(id, key_rc.clone());
    });
    Value::Symbol(id, Some(key_rc))
}

pub(crate) fn symbol_key_for(v: &Value) -> Value {
    if let Value::Symbol(id, _) = v {
        if let Some(k) = SYMBOL_KEY_FOR.with(|kf| kf.borrow().get(id).cloned()) {
            return Value::String(k);
        }
    }
    Value::Undefined
}

pub(crate) fn well_known_symbol(name: &str) -> Value {
    if let Some((id, desc)) = SYMBOL_WELL_KNOWN.with(|w| w.borrow().get(name).cloned()) {
        return Value::Symbol(id, desc);
    }
    let desc_rc: Rc<str> = Rc::from(name);
    let id = SYMBOL_COUNTER.with(|c| {
        let n = c.get() + 1;
        c.set(n);
        n
    });
    SYMBOL_META.with(|m| {
        m.borrow_mut().insert(id, Some(desc_rc.clone()));
    });
    SYMBOL_WELL_KNOWN.with(|w| {
        w.borrow_mut().insert(name.to_string(), (id, Some(desc_rc.clone())));
    });
    Value::Symbol(id, Some(desc_rc))
}

pub(crate) fn symbol_from_id(id: u64) -> Value {
    let desc = SYMBOL_META.with(|m| m.borrow().get(&id).cloned().unwrap_or(None));
    Value::Symbol(id, desc)
}

/// Object.keys / Object.getOwnPropertyNames for plain objects and arrays (excludes Symbol keys).
fn object_keys(v: &Value) -> Vec<Value> {
    match v {
        Value::Object(o) => {
            let o = o.borrow();
            if o.is_array {
                (0..o.elements.len())
                    .map(|i| Value::string(i.to_string()))
                    .collect()
            } else {
                o.keys()
                    .into_iter()
                    .filter(|k| !k.starts_with(SYMBOL_KEY_PREFIX))
                    .map(Value::string)
                    .collect()
            }
        }
        _ => Vec::new(),
    }
}

/// Object.getOwnPropertySymbols for plain objects.
fn object_symbols(v: &Value) -> Vec<Value> {
    match v {
        Value::Object(o) => {
            let o = o.borrow();
            o.keys()
                .into_iter()
                .filter_map(|k| symbol_key_id(&k).map(symbol_from_id))
                .collect()
        }
        _ => Vec::new(),
    }
}

fn object_values(v: &Value) -> Vec<Value> {
    match v {
        Value::Object(o) => {
            let o = o.borrow();
            if o.is_array {
                o.elements.clone()
            } else {
                o.ordered()
                    .into_iter()
                    .filter(|(k, _)| !k.starts_with(SYMBOL_KEY_PREFIX))
                    .map(|(_, v)| v)
                    .collect()
            }
        }
        _ => Vec::new(),
    }
}

fn format_radix(n: f64, radix: u32) -> String {
    let mut v = n.trunc() as i64;
    if v == 0 { return "0".to_string(); }
    let neg = v < 0;
    if neg { v = -v; }
    let digits = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut out = Vec::new();
    while v > 0 {
        out.push(digits[(v % radix as i64) as usize] as char);
        v /= radix as i64;
    }
    if neg { out.push('-'); }
    out.iter().rev().collect()
}

fn fmt_number_pub(n: f64) -> String {
    if n == n.trunc() && n.abs() < 1e21 {
        format!("{}", n as i64)
    } else {
        n.to_string()
    }
}

fn string_prop(s: &Rc<str>, key: &str) -> Value {
    match key {
        "length" => Value::Number(s.chars().count() as f64),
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

fn percent_decode(s: &str) -> String {
    // Minimal application/x-www-form-urlencoded decoding.
    let mut out = String::new();
    let bytes = s.replace('+', " ");
    let mut chars = bytes.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' {
            let h = chars.next();
            let l = chars.next();
            if let (Some(h), Some(l)) = (h, l) {
                if let Ok(n) = u8::from_str_radix(&format!("{}{}", h, l), 16) { out.push(n as char); continue; }
            }
        }
        out.push(c);
    }
    out
}

pub(crate) fn value_eq(a: &Value, b: &Value) -> bool { a.strict_eq(b) }

fn store_set_add(store: &Value, v: Value) {
    if let Value::Object(o) = store {
        let mut o = o.borrow_mut();
        if !o.elements.iter().any(|x| value_eq(x, &v)) { o.elements.push(v); }
    }
}
fn store_set_has(store: &Value, v: &Value) -> bool {
    if let Value::Object(o) = store { return o.borrow().elements.iter().any(|x| value_eq(x, v)); }
    false
}
fn store_set_delete(store: &Value, v: &Value) {
    if let Value::Object(o) = store { let mut o=o.borrow_mut(); o.elements.retain(|x| !value_eq(x, v)); }
}
fn store_set_size(store: &Value) -> usize {
    if let Value::Object(o) = store { return o.borrow().elements.len(); }
    0
}
fn map_pos(keys: &Value, key: &Value) -> Option<usize> {
    if let Value::Object(o) = keys { return o.borrow().elements.iter().position(|x| value_eq(x, key)); }
    None
}
fn map_set(keys: &Value, vals: &Value, key: Value, val: Value) {
    match map_pos(keys, &key) {
        Some(i) => { if let Value::Object(o)=vals { let mut o=o.borrow_mut(); if i<o.elements.len() { o.elements[i]=val; } } }
        None => {
            if let Value::Object(k)=keys { k.borrow_mut().elements.push(key); }
            if let Value::Object(v)=vals { v.borrow_mut().elements.push(val); }
        }
    }
}
fn map_get(keys: &Value, vals: &Value, key: &Value) -> Option<Value> {
    map_pos(keys, key).and_then(|i| { if let Value::Object(o)=vals { return o.borrow().elements.get(i).cloned(); } None })
}

// ===== Date helper functions =====

/// Parse a date string and return milliseconds since epoch.
// Simplified implementation - handles common ISO 8601 formats and RFC 2822
fn parse_date_string(s: &str) -> f64 {
    let s = s.trim();
    if s.is_empty() {
        return f64::NAN;
    }
    
    // Try parsing as a number first (timestamp)
    if let Ok(n) = s.parse::<f64>() {
        return n;
    }
    
    // Try ISO 8601 format: YYYY-MM-DDTHH:mm:ss.sssZ or similar
    // This is a simplified parser for common cases
    if let Some(ms) = parse_iso8601(s) {
        return ms;
    }
    
    // Try RFC 2822 / common format: "Mon, 25 Dec 2023 12:34:56 GMT"
    if let Some(ms) = parse_rfc2822(s) {
        return ms;
    }
    
    f64::NAN
}

/// Parse ISO 8601 date string (simplified)
fn parse_iso8601(s: &str) -> Option<f64> {
    // Format: YYYY-MM-DDTHH:mm:ss.sssZ or YYYY-MM-DD or YYYY-MM
    let s = s.trim();
    
    // Split date and time parts
    let (date_part, time_part) = if let Some(idx) = s.find('T') {
        (&s[..idx], &s[idx+1..])
    } else {
        (s, "")
    };
    
    // Parse date: YYYY-MM-DD
    let date_parts: Vec<&str> = date_part.split('-').collect();
    if date_parts.len() < 3 {
        return None;
    }
    
    let year = date_parts[0].parse::<i64>().ok()?;
    let month = date_parts[1].parse::<i64>().ok()?; // 1-12
    let day = date_parts[2].parse::<i64>().ok()?; // 1-31
    
    // Default time values
    let mut hours = 0;
    let mut minutes = 0;
    let mut seconds = 0;
    let mut milliseconds = 0;
    let mut is_utc = false;
    
    if !time_part.is_empty() {
        // Check for Z suffix
        let time_part = if time_part.ends_with('Z') {
            is_utc = true;
            &time_part[..time_part.len()-1]
        } else {
            time_part
        };
        
        // Parse time: HH:mm:ss.sss
        let time_parts: Vec<&str> = time_part.split(':').collect();
        if time_parts.len() >= 2 {
            hours = time_parts[0].parse::<i64>().ok()?;
            minutes = time_parts[1].parse::<i64>().ok()?;
            
            if time_parts.len() >= 3 {
                let sec_parts: Vec<&str> = time_parts[2].split('.').collect();
                seconds = sec_parts[0].parse::<i64>().ok()?;
                if sec_parts.len() >= 2 {
                    // Parse milliseconds (pad/truncate to 3 digits)
                    let ms_str = sec_parts[1];
                    let ms_val = if ms_str.len() >= 3 {
                        &ms_str[..3]
                    } else {
                        ms_str
                    };
                    milliseconds = ms_val.parse::<i64>().ok()?;
                    // Adjust for precision
                    if ms_str.len() == 1 { milliseconds *= 100; }
                    else if ms_str.len() == 2 { milliseconds *= 10; }
                    else if ms_str.len() > 3 {
                        // Already handled by truncation
                    }
                }
            }
        }
        
        // Handle timezone offset like +HH:mm or -HH:mm
        if !is_utc {
            // Simplified: ignore timezone offset for now, treat as local
        }
    }
    
    // Convert to UTC milliseconds
    let ms = if is_utc {
        utc_date_to_ms(year as f64, (month - 1) as f64, day as f64, hours as f64, minutes as f64, seconds as f64, milliseconds as f64)
    } else {
        // For local time, we'll treat as UTC for simplicity (no timezone support)
        local_date_to_ms(year as f64, (month - 1) as f64, day as f64, hours as f64, minutes as f64, seconds as f64, milliseconds as f64)
    };
    
    Some(ms)
}

/// Parse RFC 2822 date string (simplified)
fn parse_rfc2822(s: &str) -> Option<f64> {
    // Format: "Mon, 25 Dec 2023 12:34:56 GMT"
    // This is a very simplified parser
    let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let parts: Vec<&str> = s.split_whitespace().collect();
    if parts.len() < 5 {
        return None;
    }
    
    // Skip day of week (parts[0])
    let day = parts[1].trim_end_matches(',').parse::<i64>().ok()?;
    let month_str = parts[2];
    let year = parts[3].parse::<i64>().ok()?;
    let time_parts: Vec<&str> = parts[4].split(':').collect();
    if time_parts.len() < 3 {
        return None;
    }
    let hours = time_parts[0].parse::<i64>().ok()?;
    let minutes = time_parts[1].parse::<i64>().ok()?;
    let seconds = time_parts[2].parse::<i64>().ok()?;
    
    let month = months.iter().position(|&m| m == month_str)? as i64;
    
    // Assume UTC for RFC 2822
    Some(utc_date_to_ms(year as f64, month as f64, day as f64, hours as f64, minutes as f64, seconds as f64, 0.0))
}

/// Convert UTC date components to milliseconds since epoch
fn utc_date_to_ms(year: f64, month: f64, day: f64, hours: f64, minutes: f64, seconds: f64, ms: f64) -> f64 {
    // Use a simple day-count algorithm (days since 1970-01-01)
    let y = year as i64;
    let m = month as i64; // 0-11
    let d = day as i64; // 1-31
    
    // Adjust for month/year overflow
    let (y, m) = if m < 0 || m > 11 {
        let years = m.div_euclid(12);
        let months = m.rem_euclid(12);
        (y + years, months)
    } else {
        (y, m)
    };
    
    // Days since epoch (1970-01-01)
    let days = days_from_civil(y, m + 1, d) - days_from_civil(1970, 1, 1);
    
    let total_ms = days as f64 * 86400000.0
        + hours * 3600000.0
        + minutes * 60000.0
        + seconds * 1000.0
        + ms;
    
    total_ms
}

/// Convert local date components to milliseconds since epoch
// For simplicity, we treat local time as UTC (no timezone support)
fn local_date_to_ms(year: f64, month: f64, day: f64, hours: f64, minutes: f64, seconds: f64, ms: f64) -> f64 {
    utc_date_to_ms(year, month, day, hours, minutes, seconds, ms)
}

/// Days since civil 1970-01-01 (from Howard Hinnant's algorithm)
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    // Returns number of days since civil 1970-01-01. Negative for dates before.
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;      // [0, 399]
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;  // [0, 365]
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;         // [0, 146096]
    era * 146097 + doe - 719468
}

/// Convert milliseconds since epoch to civil date (UTC)
fn ms_to_civil_utc(ms: f64) -> (i64, i64, i64, i64, i64, i64, i64) {
    // Returns (year, month[1-12], day, hours, minutes, seconds, milliseconds)
    let days = (ms / 86400000.0).floor() as i64;
    let ms_of_day = (ms - days as f64 * 86400000.0) as i64;
    
    let (y, m, d) = civil_from_days(days + days_from_civil(1970, 1, 1));
    
    let hours = ms_of_day / 3600000;
    let minutes = (ms_of_day % 3600000) / 60000;
    let seconds = (ms_of_day % 60000) / 1000;
    let milliseconds = ms_of_day % 1000;
    
    (y, m, d, hours, minutes, seconds, milliseconds)
}

/// Convert days since epoch to civil date
fn civil_from_days(mut z: i64) -> (i64, i64, i64) {
    // Howard Hinnant's algorithm
    z += 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;          // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;  // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;        // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = mp + if mp < 10 { 3 } else { -9 }; // [1, 12]
    (y + if m <= 2 { 1 } else { 0 }, m, d)
}

/// Convert ms to ISO 8601 string (UTC)
fn ms_to_iso_string(ms: f64) -> String {
    let (y, m, d, h, min, s, ms_part) = ms_to_civil_utc(ms);
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z", y, m, d, h, min, s, ms_part)
}

/// Convert ms to UTC string (simplified)
fn ms_to_utc_string(ms: f64) -> String {
    let (y, m, d, h, min, s, _) = ms_to_civil_utc(ms);
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let day_of_week = (days_from_civil(y, m, d) + 4) % 7; // 1970-01-01 was Thursday
    format!("{}, {:02} {} {:04} {:02}:{:02}:{:02} GMT", DAYS[day_of_week as usize], d, MONTHS[(m-1) as usize], y, h, min, s)
}

/// Convert ms to local date string (simplified - same as UTC)
fn date_to_string(ms: f64) -> String {
    ms_to_utc_string(ms)
}

// UTC getters
fn ms_to_utc_year(ms: f64) -> f64 { ms_to_civil_utc(ms).0 as f64 }
fn ms_to_utc_month(ms: f64) -> f64 { (ms_to_civil_utc(ms).1 - 1) as f64 } // 0-11
fn ms_to_utc_date(ms: f64) -> f64 { ms_to_civil_utc(ms).2 as f64 }
fn ms_to_utc_day(ms: f64) -> f64 { (days_from_civil(ms_to_civil_utc(ms).0, ms_to_civil_utc(ms).1, ms_to_civil_utc(ms).2) + 4).rem_euclid(7) as f64 }
fn ms_to_utc_hours(ms: f64) -> f64 { ms_to_civil_utc(ms).3 as f64 }
fn ms_to_utc_minutes(ms: f64) -> f64 { ms_to_civil_utc(ms).4 as f64 }
fn ms_to_utc_seconds(ms: f64) -> f64 { ms_to_civil_utc(ms).5 as f64 }
fn ms_to_utc_milliseconds(ms: f64) -> f64 { ms_to_civil_utc(ms).6 as f64 }

// Local getters (same as UTC for now - no timezone support)
fn ms_to_local_year(ms: f64) -> f64 { ms_to_utc_year(ms) }
fn ms_to_local_month(ms: f64) -> f64 { ms_to_utc_month(ms) }
fn ms_to_local_date(ms: f64) -> f64 { ms_to_utc_date(ms) }
fn ms_to_local_day(ms: f64) -> f64 { ms_to_utc_day(ms) }
fn ms_to_local_hours(ms: f64) -> f64 { ms_to_utc_hours(ms) }
fn ms_to_local_minutes(ms: f64) -> f64 { ms_to_utc_minutes(ms) }
fn ms_to_local_seconds(ms: f64) -> f64 { ms_to_utc_seconds(ms) }
fn ms_to_local_milliseconds(ms: f64) -> f64 { ms_to_utc_milliseconds(ms) }

/// Recursively flatten an array up to `depth` levels into `out`.
fn flat_helper(items: &[Value], depth: usize, out: &mut Vec<Value>) {
    for v in items {
        if depth > 0 {
            if let Value::Object(o) = v {
                let o = o.borrow();
                if o.is_array {
                    flat_helper(&o.elements, depth - 1, out);
                    continue;
                }
            }
        }
        out.push(v.clone());
    }
}

/// Deep-clone a value for structuredClone (handles plain objects, arrays,
/// primitives, and promises by returning the same promise).
fn structured_clone_value(_it: &mut crate::runtime::Interpreter, v: &Value) -> Value {
    match v {
        Value::Undefined | Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Symbol(_, _) => v.clone(),
        Value::Object(o) => {
            let o = o.borrow();
            if o.is_array {
                let mut out = Vec::new();
                for el in &o.elements {
                    out.push(structured_clone_value_dummy(el));
                }
                Value::array(out)
            } else {
                let mut obj = Value::object();
                if let Value::Object(o2) = &obj {
                    let mut o2 = o2.borrow_mut();
                    for (k, val) in o.ordered() {
                        o2.set(&k, structured_clone_value_dummy(&val));
                    }
                }
                obj
            }
        }
        Value::Function(_) | Value::Promise(_) => v.clone(),
    }
}

/// Shallow clone helper for structuredClone (primitives and known types only).
fn structured_clone_value_dummy(v: &Value) -> Value {
    match v {
        Value::Undefined | Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Symbol(_, _) => v.clone(),
        Value::Object(o) => {
            let o = o.borrow();
            if o.is_array {
                let mut out = Vec::new();
                for el in &o.elements {
                    out.push(structured_clone_value_dummy(el));
                }
                Value::array(out)
            } else {
                let mut obj = Value::object();
                if let Value::Object(o2) = &obj {
                    let mut o2 = o2.borrow_mut();
                    for (k, val) in o.ordered() {
                        o2.set(&k, structured_clone_value_dummy(&val));
                    }
                }
                obj
            }
        }
        _ => v.clone(),
    }
}

/// Simple xorshift-based pseudo-random numbers for crypto.randomUUID.
thread_local! {
    static UUID_COUNTER: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn uuid_random_u64() -> u64 {
    UUID_COUNTER.with(|c| {
        let mut n = c.get().wrapping_add(0x9E3779B97F4A7C15);
        n ^= n >> 30;
        n = n.wrapping_mul(0xBF58476D1CE4E5B9);
        n ^= n >> 27;
        n = n.wrapping_mul(0x94D049BB133111EB);
        n ^= n >> 31;
        c.set(n);
        n
    })
}


/// Queue `record` on every registered MutationObserver whose `observe()`
/// options accept it, and mark those observers as needing a (batched) callback.
pub fn notify_mutation(record: Value) {
    let rtype = record_type(&record);
    let rec_target = record_target(&record);
    let attr_name = record_attr_name(&record);
    let ancestors = record_ancestors(&record);

    let obs: Vec<Value> = MUTATION_OBSERVERS.with(|m| m.borrow().clone());
    for o in obs {
        let Value::Object(obj) = &o else { continue };

        // Find the `observe()` entry that matches this record.
        let matched = {
            let borrowed = obj.borrow();
            let Some(Value::Object(observed)) = borrowed.get("_observed") else {
                continue;
            };
            let entries = observed.borrow().elements.clone();
            entries.into_iter().find(|e| entry_accepts(e, &rtype, &rec_target, &attr_name, &ancestors))
        };
        let Some(entry) = matched else { continue };

        let cb = obj.borrow().get("_cb").cloned().unwrap_or(Value::Undefined);
        if matches!(cb, Value::Undefined) {
            continue;
        }

        // `oldValue` is only populated for observers that asked for it.
        let wants_old = match rtype.as_str() {
            "attributes" => entry_flag(&entry, "attributeOldValue"),
            "characterData" => entry_flag(&entry, "characterDataOldValue"),
            _ => false,
        };
        let queued = record_for_observer(&record, wants_old);

        if let Some(Value::Object(r)) = obj.borrow().get("_records").cloned() {
            r.borrow_mut().elements.push(queued);
        }

        let ptr = Rc::as_ptr(obj) as usize;
        PENDING_MUTATION_OBSERVERS.with(|p| {
            let mut p = p.borrow_mut();
            let queued_already = p
                .iter()
                .any(|o| matches!(o, Value::Object(x) if Rc::as_ptr(x) as usize == ptr));
            if !queued_already {
                p.push(o.clone());
            }
        });
    }
}

/// `"childList" | "attributes" | "characterData"` for a record.
fn record_type(record: &Value) -> String {
    record
        .as_object()
        .borrow()
        .get("type")
        .map(|v| v.to_string())
        .unwrap_or_default()
}

/// The record's target node, if it carries one.
fn record_target(record: &Value) -> Option<Rc<std::cell::RefCell<crate::value::Object>>> {
    match record.as_object().borrow().get("target").cloned() {
        Some(Value::Object(o)) => Some(o),
        _ => None,
    }
}

fn record_attr_name(record: &Value) -> String {
    record
        .as_object()
        .borrow()
        .get("attributeName")
        .and_then(|v| match v {
            Value::Null => None,
            other => Some(other.to_string()),
        })
        .unwrap_or_default()
}

/// Ancestor node ids of the record's target (nearest first).
fn record_ancestors(record: &Value) -> Vec<String> {
    match record.as_object().borrow().get("ancestors").cloned() {
        Some(Value::Object(anc)) if anc.borrow().is_array => {
            anc.borrow().elements.iter().map(|x| x.to_string()).collect()
        }
        _ => Vec::new(),
    }
}

fn entry_flag(entry: &Value, key: &str) -> bool {
    match entry {
        Value::Object(o) => o.borrow().get(key).map(|v| v.is_truthy()).unwrap_or(false),
        _ => false,
    }
}

/// `(nodeId, docKey)` identity of a wrapped DOM node.
fn node_identity(o: &Rc<std::cell::RefCell<crate::value::Object>>) -> Option<(String, String)> {
    let b = o.borrow();
    let id = b.get("__nodeId")?.to_string();
    let doc = b.get("__docKey").map(|v| v.to_string()).unwrap_or_default();
    Some((id, doc))
}

fn same_node(a: &Rc<std::cell::RefCell<crate::value::Object>>, b: &Rc<std::cell::RefCell<crate::value::Object>>) -> bool {
    match (node_identity(a), node_identity(b)) {
        (Some(x), Some(y)) => x == y,
        _ => Rc::as_ptr(a) == Rc::as_ptr(b),
    }
}

/// Does a single `observe()` entry accept this record?
fn entry_accepts(
    entry: &Value,
    rtype: &str,
    rec_target: &Option<Rc<std::cell::RefCell<crate::value::Object>>>,
    attr_name: &str,
    ancestors: &[String],
) -> bool {
    let Value::Object(e) = entry else { return false };
    let e = e.borrow();

    // Record type must be enabled.
    let enabled = match rtype {
        "childList" => e.get("childList").map(|v| v.is_truthy()).unwrap_or(false),
        "attributes" => e.get("attributes").map(|v| v.is_truthy()).unwrap_or(false),
        "characterData" => e.get("characterData").map(|v| v.is_truthy()).unwrap_or(false),
        _ => false,
    };
    if !enabled {
        return false;
    }

    // Target must be the observed node, or a descendant of it when subtree.
    let Some(Value::Object(target)) = e.get("target").cloned() else {
        return false;
    };
    let Some(rec_target) = rec_target.clone() else { return false };
    if !same_node(&target, &rec_target) {
        if !e.get("subtree").map(|v| v.is_truthy()).unwrap_or(false) {
            return false;
        }
        let Some(target_id) = target.borrow().get("__nodeId").map(|v| v.to_string()) else {
            return false;
        };
        if !ancestors.iter().any(|a| *a == target_id) {
            return false;
        }
    }

    // `attributeFilter` narrows which attribute names are reported.
    if rtype == "attributes" {
        if let Some(Value::Object(filter)) = e.get("attributeFilter").cloned() {
            if filter.borrow().is_array && !filter.borrow().elements.is_empty() {
                let matched = filter
                    .borrow()
                    .elements
                    .iter()
                    .any(|x| x.to_string() == attr_name);
                if !matched {
                    return false;
                }
            }
        }
    }

    true
}

/// Copy `record` for one observer, blanking `oldValue` unless it was requested.
fn record_for_observer(record: &Value, wants_old: bool) -> Value {
    let Value::Object(src) = record else { return record.clone() };
    let out = Value::object();
    {
        let s = src.borrow();
        let mut d = out.as_object().borrow_mut();
        for (k, v) in s.ordered() {
            d.set(&k, v);
        }
        if !wants_old {
            d.set("oldValue", Value::Null);
        }
    }
    out
}

/// Drain the observers queued for a callback and return them.
pub fn take_pending_mutation_callbacks() -> Vec<Value> {
    PENDING_MUTATION_OBSERVERS.with(|p| p.borrow_mut().drain(..).collect())
}

/// Drain an observer's queued records into a fresh array (leaving it empty).
pub fn take_observer_records(obs: &Value) -> Vec<Value> {
    if let Value::Object(obj) = obs {
        if let Some(Value::Object(r)) = obj.borrow().get("_records").cloned() {
            return r.borrow_mut().elements.drain(..).collect();
        }
    }
    Vec::new()
}


/// Turn a Rust `Error` into a throwable JS error value (`e.name`, `e.message`).
fn error_as_value(e: &Error) -> Value {
    let (name, message) = match e.message.split_once(':') {
        Some((n, rest)) if matches!(n, "TypeError" | "RangeError" | "ReferenceError" | "SyntaxError" | "EvalError" | "URIError") => {
            (n.to_string(), rest.trim().to_string())
        }
        _ => ("Error".to_string(), e.message.clone()),
    };
    let o = Value::object();
    o.as_object().borrow_mut().set("name", Value::string(name.clone()));
    o.as_object().borrow_mut().set("message", Value::string(message.clone()));
    o.as_object().borrow_mut().set("stack", Value::string(format!("{}: {}", name, message)));
    o.as_object().borrow_mut().set("class", Value::string("Error"));
    o
}

/// Percent-encode a string. When `component` is true, all reserved characters
/// are encoded (encodeURIComponent); otherwise only characters that are not
/// valid in a URI are encoded (encodeURI).
fn uri_encode(s: &str, component: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        let keep = b.is_ascii_alphanumeric()
            || matches!(b, b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')')
            || (!component && matches!(b, b';' | b',' | b'/' | b'?' | b':' | b'@' | b'&' | b'=' | b'+' | b'$' | b'#'));
        if keep {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// Percent-decode a string. When `component` is true, '+' is decoded to space.
fn uri_decode(s: &str, component: bool) -> String {
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                let hex = std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(v) => { out.push(v); i += 3; }
                    Err(_) => { out.push(b[i]); i += 1; }
                }
            }
            b'+' if component => { out.push(b' '); i += 1; }
            c => { out.push(c); i += 1; }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

const B64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn b64_encode(data: &[u8]) -> String {
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(B64[(n >> 18 & 63) as usize] as char);
        out.push(B64[(n >> 12 & 63) as usize] as char);
        out.push(if chunk.len() > 1 { B64[(n >> 6 & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { B64[(n & 63) as usize] as char } else { '=' });
    }
    out
}

fn b64_decode(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = 0u32;
    let mut bits = 0;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => continue,
        } as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 { bits -= 8; out.push((buf >> bits) as u8); }
    }
    out
}

impl<'a> Interpreter<'a> {
    /// Call frames, innermost first, formatted for diagnostics.
    pub(crate) fn stack_frames(&self, n: usize) -> Vec<String> {
        self.call_stack
            .iter()
            .rev()
            .take(n)
            .map(|(name, module)| {
                format!(
                    "{}@{}",
                    name.as_deref().unwrap_or("<anon>"),
                    module.as_deref().unwrap_or("")
                )
            })
            .collect()
    }

    /// The call stack rendered for an error message.
    pub(crate) fn stack_trace(&self, n: usize) -> String {
        self.stack_frames(n).join(" <- ")
    }

    /// Set the current module URL (shared copy kept for cheap call frames).
    pub(crate) fn set_module_url(&mut self, url: Option<String>) {
        self.current_module_rc = url.as_deref().map(std::rc::Rc::from);
        self.current_module = url;
    }
}
