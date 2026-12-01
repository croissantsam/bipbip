//! CSS value model. A deliberately small subset for M1.

/// A typed CSS value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// A keyword identifier, e.g. `block`, `none`, `auto`.
    Ident(String),
    /// A dimension with a unit, e.g. `10px`.
    Length(f32, LengthUnit),
    /// A unitless number.
    Number(f32),
    /// A hex color `#rgb` / `#rrggbb`.
    Color(u8, u8, u8),
    /// A named color (small set).
    NamedColor(NamedColor),
    /// A `var(--name, fallback)` reference (resolved during cascade).
    Var(String, Option<Box<Value>>),
    /// An unparsed token blob (e.g. custom property values).
    Raw(String),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LengthUnit {
    Px,
    Em,
    Rem,
    Percent,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NamedColor {
    Black,
    White,
    Red,
    Green,
    Blue,
    Gray,
    Transparent,
}

impl Value {
    /// Resolve a length to pixels given a parent font size (em/rem) and the
    /// containing block width (percent). Non-lengths return 0.
    pub fn to_px(&self, font_size: f32, container: f32) -> f32 {
        match self {
            Value::Length(n, unit) => match unit {
                LengthUnit::Px => *n,
                LengthUnit::Em => n * font_size,
                LengthUnit::Rem => n * font_size, // root font size == default in M1
                LengthUnit::Percent => n / 100.0 * container,
            },
            Value::Number(n) => *n,
            Value::Raw(s) | Value::Ident(s) => Self::eval_calc(s, font_size, container).unwrap_or(0.0),
            _ => 0.0,
        }
    }

    /// Evaluate a calc()/clamp() expression to px (best-effort).
    fn eval_calc(s: &str, font_size: f32, container: f32) -> Option<f32> {
        let s = s.trim();
        if let Some(inner) = s.strip_prefix("calc(").and_then(|x| x.strip_suffix(')')) {
            return eval_sum(inner, font_size, container);
        }
        if let Some(inner) = s.strip_prefix("clamp(").and_then(|x| x.strip_suffix(')')) {
            let parts: Vec<&str> = inner.split(',').collect();
            if parts.len() == 3 {
                let lo = eval_sum(parts[0], font_size, container)?;
                let v = eval_sum(parts[1], font_size, container)?;
                let hi = eval_sum(parts[2], font_size, container)?;
                return Some(v.max(lo).min(hi));
            }
        }
        None
    }

    /// Resolve to an RGB color, if this is a color value.
    pub fn to_rgb(&self) -> Option<(u8, u8, u8)> {
        match self {
            Value::Raw(s) | Value::Ident(s) => {
                s.strip_prefix("color-mix(").and_then(|x| x.strip_suffix(')')).and_then(parse_color_mix).and_then(|v| v.to_rgb())
            }
            Value::Color(r, g, b) => Some((*r, *g, *b)),
            Value::NamedColor(c) => Some(match c {
                NamedColor::Black => (0, 0, 0),
                NamedColor::White => (255, 255, 255),
                NamedColor::Red => (255, 0, 0),
                NamedColor::Green => (0, 128, 0),
                NamedColor::Blue => (0, 0, 255),
                NamedColor::Gray => (128, 128, 128),
                NamedColor::Transparent => (0, 0, 0),
            }),
            _ => None,
        }
    }
}

/// Parse a CSS value from a token string slice (already tokenized simply).
pub fn parse_value(input: &str) -> Option<Value> {
    let s = input.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(hex) = s.strip_prefix('#') {
        return parse_hex(hex);
    }
    if let Some(rest) = s.strip_prefix("color-mix(").and_then(|x| x.strip_suffix(')')) {
        if let Some(v) = parse_color_mix(rest) {
            return Some(v);
        }
    }
    if let Some(v) = parse_var(s) {
        return Some(v);
    }
    if let Some(rest) = strip_unit(s, "px") {
        return rest.parse().ok().map(|n| Value::Length(n, LengthUnit::Px));
    }
    if let Some(rest) = strip_unit(s, "rem") {
        return rest.parse().ok().map(|n| Value::Length(n, LengthUnit::Rem));
    }
    if let Some(rest) = strip_unit(s, "em") {
        return rest.parse().ok().map(|n| Value::Length(n, LengthUnit::Em));
    }
    if let Some(rest) = strip_unit(s, "%") {
        return rest.parse().ok().map(|n| Value::Length(n, LengthUnit::Percent));
    }
    if let Ok(n) = s.parse::<f32>() {
        return Some(Value::Number(n));
    }
    if let Some(c) = named_color(s) {
        return Some(Value::NamedColor(c));
    }
    Some(Value::Ident(s.to_string()))
}

/// Parse `var(--name)` or `var(--name, fallback)`.
fn parse_var(s: &str) -> Option<Value> {
    let rest = s.strip_prefix("var(")?.strip_suffix(')')?;
    let (name, fallback) = match rest.split_once(',') {
        Some((n, f)) => (n.trim(), Some(f.trim())),
        None => (rest.trim(), None),
    };
    let name = name.strip_prefix("--").unwrap_or(name);
    Some(Value::Var(
        name.to_string(),
        fallback.map(|f| Box::new(parse_value(f).unwrap_or(Value::Raw(f.to_string())))),
    ))
}

fn strip_unit<'a>(s: &'a str, unit: &str) -> Option<&'a str> {
    s.strip_suffix(unit)
}

fn parse_hex(hex: &str) -> Option<Value> {
    match hex.len() {
        3 => {
            let r = u8::from_str_radix(&hex[0..1].repeat(2), 16).ok()?;
            let g = u8::from_str_radix(&hex[1..2].repeat(2), 16).ok()?;
            let b = u8::from_str_radix(&hex[2..3].repeat(2), 16).ok()?;
            Some(Value::Color(r, g, b))
        }
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some(Value::Color(r, g, b))
        }
        _ => None,
    }
}

fn named_color(s: &str) -> Option<NamedColor> {
    Some(match s.to_ascii_lowercase().as_str() {
        "black" => NamedColor::Black,
        "white" => NamedColor::White,
        "red" => NamedColor::Red,
        "green" => NamedColor::Green,
        "blue" => NamedColor::Blue,
        "gray" | "grey" => NamedColor::Gray,
        "transparent" => NamedColor::Transparent,
        _ => return None,
    })
}

/// Evaluate a sum of terms (a + b - c) to px.
fn eval_sum(s: &str, fs: f32, c: f32) -> Option<f32> {
    let mut total = 0.0;
    let mut sign = 1.0;
    for part in s.split(['+', '-']) {
        let _ = part;
    }
    // simple split on + and - (no nested parens)
    let mut tokens: Vec<(f32, f32)> = Vec::new(); // (sign, value)
    let bytes: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut cur = String::new();
    let mut ops: Vec<f32> = vec![1.0];
    while i < bytes.len() {
        let ch = bytes[i];
        if ch == '+' || ch == '-' {
            if !cur.trim().is_empty() {
                let v = eval_term(cur.trim(), fs, c)?;
                tokens.push((ops[ops.len()-1], v));
                cur.clear();
            }
            ops.push(if ch=='+' {1.0} else {-1.0});
        } else {
            cur.push(ch);
        }
        i += 1;
    }
    if !cur.trim().is_empty() {
        let v = eval_term(cur.trim(), fs, c)?;
        tokens.push((ops[ops.len()-1], v));
    }
    for (s2, v) in tokens { total += s2 * v; }
    let _ = sign;
    Some(total)
}

/// Evaluate a single term (number/unit, number*number, number/number).
fn eval_term(s: &str, fs: f32, c: f32) -> Option<f32> {
    let s = s.trim();
    if let Some(v) = parse_value(s) {
        if !matches!(v, Value::Raw(_) | Value::Ident(_)) {
            return Some(v.to_px(fs, c));
        }
    }
    // a * b or a / b
    for op in ['*', '/'] {
        if let Some(idx) = s.find(op) {
            let a = eval_term(&s[..idx], fs, c)?;
            let b = eval_term(&s[idx+1..], fs, c)?;
            return Some(if op=='*' { a*b } else { if b==0.0 {0.0} else {a/b} });
        }
    }
    parse_value(s).and_then(|v| if matches!(v, Value::Raw(_)|Value::Ident(_)) { None } else { Some(v.to_px(fs,c)) })
}

/// Parse `color-mix(in <space>, <c1> <p1>%, <c2> <p2>%)` → blended Color.
fn parse_color_mix(s: &str) -> Option<Value> {
    // drop "in <space>,"
    let s = s.splitn(2, ',').nth(1).unwrap_or(s);
    let parts: Vec<&str> = s.split(',').map(|x| x.trim()).collect();
    if parts.len() < 2 { return None; }
    let parse_color = |t: &str| -> Option<(u8,u8,u8)> {
        let t = t.split_whitespace().next().unwrap_or(t);
        parse_value(t).and_then(|v| v.to_rgb())
    };
    let c1 = parse_color(parts[0])?;
    let c2 = parse_color(parts[1])?;
    // weights (default 50/50)
    let w1 = parts[0].split_whitespace().nth(1).and_then(|x| x.strip_suffix('%')).and_then(|x| x.parse::<f32>().ok()).unwrap_or(50.0);
    let w2 = parts[1].split_whitespace().nth(1).and_then(|x| x.strip_suffix('%')).and_then(|x| x.parse::<f32>().ok()).unwrap_or(50.0);
    let total = (w1 + w2).max(1.0);
    let a = w1 / total;
    let b = w2 / total;
    let r = (c1.0 as f32 * a + c2.0 as f32 * b).round() as u8;
    let g = (c1.1 as f32 * a + c2.1 as f32 * b).round() as u8;
    let bl = (c1.2 as f32 * a + c2.2 as f32 * b).round() as u8;
    Some(Value::Color(r, g, bl))
}
