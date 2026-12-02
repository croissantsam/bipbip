use super::*;

pub(crate) fn format_radix(n: f64, radix: u32) -> String {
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

pub(crate) fn fmt_number_pub(n: f64) -> String {
    if n == n.trunc() && n.abs() < 1e21 {
        format!("{}", n as i64)
    } else {
        n.to_string()
    }
}

pub(crate) fn string_prop(s: &Rc<str>, key: &str) -> Value {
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
                if let Ok(n) = u8::from_str_radix(&format!("{}{}", h, l), 16) { out.push(n as char); continue; }
            }
        }
        out.push(c);
    }
    out
}

pub(crate) fn value_eq(a: &Value, b: &Value) -> bool { a.strict_eq(b) }
