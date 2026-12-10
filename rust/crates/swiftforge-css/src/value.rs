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
    /// A translucent color: RGB already composited over white for painting,
    /// plus the source alpha so borders/rings can be drawn see-through.
    ColorA(u8, u8, u8, f32),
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
                // `rem` is the root font size, which this engine fixes at 16px;
                // using the element's own size would scale a heading's margin
                // by its heading size.
                LengthUnit::Rem => n * 16.0,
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
            Value::Raw(s) | Value::Ident(s) => parse_color(s),
            Value::Color(r, g, b) => Some((*r, *g, *b)),
            Value::ColorA(r, g, b, _) => Some((*r, *g, *b)),
            // `transparent` paints nothing; painting it as black would fill
            // elements that authors expect to be see-through.
            Value::NamedColor(NamedColor::Transparent) => None,
            Value::NamedColor(c) => Some(named_to_rgb(*c)),
            _ => None,
        }
    }

    /// Resolve to RGB plus the source alpha (1.0 for opaque colors).
    pub fn to_rgba(&self) -> Option<(u8, u8, u8, f32)> {
        match self {
            Value::ColorA(r, g, b, a) => Some((*r, *g, *b, *a)),
            other => other.to_rgb().map(|(r, g, b)| (r, g, b, 1.0)),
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
        if let Some(v) = parse_hex(hex) {
            return Some(v);
        }
        // A value that starts with a hex color can still be a multi-color
        // shorthand — `border-color: #ff0000 #00ff00 #0000ff` — whose parts are
        // each a color. Keep the whole value as text so the per-side picker can
        // split it; a value with a broken hex stays unparseable, as before.
        let tokens: Vec<&str> = s.split_whitespace().collect();
        if tokens.len() > 1 && tokens.iter().all(|token| is_color_token(token)) {
            return Some(Value::Ident(s.to_string()));
        }
        return None;
    }
    if let Some(rest) = s.strip_prefix("color-mix(").and_then(|x| x.strip_suffix(')')) {
        if let Some(v) = parse_color_mix(rest) {
            return Some(v);
        }
    }
    // Modern color functions: rgb()/rgba()/hsl()/hsla()/oklch()/hwb().
    if let Some((r, g, b)) = parse_color(s) {
        if s.starts_with("rgb") || s.starts_with("hsl") || s.starts_with("oklch")
            || s.starts_with("oklab") || s.starts_with("hwb") || s.starts_with("color(")
        {
            let a = color_alpha(s);
            return Some(if a < 0.999 {
                Value::ColorA(r, g, b, a)
            } else {
                Value::Color(r, g, b)
            });
        }
    }
    if let Some(v) = parse_var(s) {
        return Some(v);
    }
    // A multi-token value can end in a unit — `padding: 0 20px` — so a failed
    // unit parse falls through to the keyword/raw fallback below instead of
    // dropping the whole declaration.
    if let Some(rest) = strip_unit(s, "px") {
        if let Ok(n) = rest.parse() {
            return Some(Value::Length(n, LengthUnit::Px));
        }
    }
    if let Some(rest) = strip_unit(s, "rem") {
        if let Ok(n) = rest.parse() {
            return Some(Value::Length(n, LengthUnit::Rem));
        }
    }
    if let Some(rest) = strip_unit(s, "em") {
        if let Ok(n) = rest.parse() {
            return Some(Value::Length(n, LengthUnit::Em));
        }
    }
    if let Some(rest) = strip_unit(s, "%") {
        if let Ok(n) = rest.parse() {
            return Some(Value::Length(n, LengthUnit::Percent));
        }
    }
    if let Ok(n) = s.parse::<f32>() {
        return Some(Value::Number(n));
    }
    if let Some(c) = named_color(s) {
        return Some(Value::NamedColor(c));
    }
    Some(Value::Ident(s.to_string()))
}

/// Whether a single token names a color: `#abc`, `rgb(…)`, `red`, `transparent`.
fn is_color_token(token: &str) -> bool {
    let lowered = token.trim().to_ascii_lowercase();
    if lowered == "transparent" || lowered == "currentcolor" {
        return true;
    }
    match parse_value(token) {
        Some(Value::NamedColor(_)) | Some(Value::Color(..)) | Some(Value::ColorA(..)) => true,
        _ => parse_color(token).is_some(),
    }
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
        4 => {
            let r = u8::from_str_radix(&hex[0..1].repeat(2), 16).ok()?;
            let g = u8::from_str_radix(&hex[1..2].repeat(2), 16).ok()?;
            let b = u8::from_str_radix(&hex[2..3].repeat(2), 16).ok()?;
            let a = u8::from_str_radix(&hex[3..4].repeat(2), 16).ok()? as f32 / 255.0;
            if a <= 0.0 {
                return None; // fully transparent: paint nothing
            }
            let (r, g, b) = over_white(r, g, b, a);
            Some(Value::ColorA(r, g, b, a))
        }
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some(Value::Color(r, g, b))
        }
        8 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            let a = u8::from_str_radix(&hex[6..8], 16).ok()? as f32 / 255.0;
            if a <= 0.0 {
                return None; // fully transparent: paint nothing
            }
            let (r, g, b) = over_white(r, g, b, a);
            Some(Value::ColorA(r, g, b, a))
        }
        _ => None,
    }
}

/// The alpha carried by a color notation (1.0 when it has none).
fn color_alpha(s: &str) -> f32 {
    let s = s.trim();
    if let Some(hex) = s.strip_prefix('#') {
        return match hex.len() {
            4 => u8::from_str_radix(&hex[3..4], 16).map(|a| a as f32 / 15.0).unwrap_or(1.0),
            8 => u8::from_str_radix(&hex[6..8], 16).map(|a| a as f32 / 255.0).unwrap_or(1.0),
            _ => 1.0,
        };
    }
    if let (Some(open), Some(close)) = (s.find('('), s.rfind(')')) {
        if open < close {
            let (_, a) = split_components(&s[open + 1..close]);
            if let Some(a) = a {
                return a.clamp(0.0, 1.0);
            }
        }
    }
    1.0
}

/// Composite a color with alpha over a white background (the engine does not
/// track per-pixel alpha in the display list).
fn over_white(r: u8, g: u8, b: u8, a: f32) -> (u8, u8, u8) {
    let blend = |c: u8| -> u8 {
        (c as f32 * a + 255.0 * (1.0 - a)).round().clamp(0.0, 255.0) as u8
    };
    (blend(r), blend(g), blend(b))
}

fn named_to_rgb(c: NamedColor) -> (u8, u8, u8) {
    match c {
        NamedColor::Black => (0, 0, 0),
        NamedColor::White => (255, 255, 255),
        NamedColor::Red => (255, 0, 0),
        NamedColor::Green => (0, 128, 0),
        NamedColor::Blue => (0, 0, 255),
        NamedColor::Gray => (128, 128, 128),
        NamedColor::Transparent => (0, 0, 0),
    }
}

/// Parse any supported CSS color notation (`#hex`, `rgb()`, `hsl()`, `oklch()`,
/// `hwb()`, `color-mix()`, named) to RGB. Returns `None` for non-colors.
fn parse_color(s: &str) -> Option<(u8, u8, u8)> {
    let s = s.trim();
    if let Some(hex) = s.strip_prefix('#') {
        return parse_hex(hex).and_then(|v| v.to_rgb());
    }
    if let Some(rest) = s.strip_prefix("color-mix(").and_then(|x| x.strip_suffix(')')) {
        return parse_color_mix(rest).and_then(|v| v.to_rgb());
    }
    for prefix in ["rgba(", "rgb("] {
        if let Some(rest) = s.strip_prefix(prefix) {
            return parse_rgb(rest.strip_suffix(')')?);
        }
    }
    for prefix in ["hsla(", "hsl("] {
        if let Some(rest) = s.strip_prefix(prefix) {
            return parse_hsl(rest.strip_suffix(')')?);
        }
    }
    if let Some(rest) = s.strip_prefix("oklch(") {
        return parse_oklch(rest.strip_suffix(')')?);
    }
    if let Some(rest) = s.strip_prefix("oklab(") {
        return parse_oklab(rest.strip_suffix(')')?);
    }
    if let Some(rest) = s.strip_prefix("hwb(") {
        return parse_hwb(rest.strip_suffix(')')?);
    }
    named_color(s).map(named_to_rgb)
}

/// Split a CSS color body into its component tokens, handling both
/// comma-separated (`r, g, b`) and space-separated (`r g b / a`) forms.
/// Returns (components, alpha).
fn split_components(rest: &str) -> (Vec<&str>, Option<f32>) {
    let rest = rest.trim();
    // Alpha after a slash (modern space-separated form).
    if let Some((m, a)) = rest.split_once('/') {
        let comps: Vec<&str> = m.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
        let comps = if comps.len() == 1 { m.split_whitespace().collect() } else { comps };
        return (comps, a.trim().parse::<f32>().ok());
    }
    if rest.contains(',') {
        // Legacy comma form: rgba(r,g,b,a) carries alpha as the 4th arg.
        let comps: Vec<&str> = rest.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
        if comps.len() == 4 {
            let alpha = comps[3].trim().parse::<f32>().ok();
            return (comps[..3].to_vec(), alpha);
        }
        return (comps, None);
    }
    (rest.split_whitespace().collect(), None)
}

/// Parse a percentage or 0–255 number into a 0–255 channel value.
fn chan(s: &str) -> Option<f32> {
    let s = s.trim();
    if let Some(p) = s.strip_suffix('%') {
        return p.trim().parse::<f32>().ok().map(|n| n * 255.0 / 100.0);
    }
    s.parse::<f32>().ok()
}

/// Parse a hue angle into degrees, stripping any CSS angle unit.
fn parse_hue(s: &str) -> Option<f32> {
    let s = s.trim();
    for (suffix, mul) in [("deg", 1.0), ("grad", 0.9), ("rad", 180.0 / std::f32::consts::PI), ("turn", 360.0)] {
        if let Some(v) = s.strip_suffix(suffix) {
            return v.trim().parse::<f32>().ok().map(|n| n * mul);
        }
    }
    s.parse::<f32>().ok()
}

fn parse_rgb(rest: &str) -> Option<(u8, u8, u8)> {
    let (comps, alpha) = split_components(rest);
    if comps.len() < 3 {
        return None;
    }
    let (r, g, b) = (chan(comps[0])?, chan(comps[1])?, chan(comps[2])?);
    let a = alpha.unwrap_or(1.0).clamp(0.0, 1.0);
    if a <= 0.0 {
        return None;
    }
    Some(over_white(
        r.round().clamp(0.0, 255.0) as u8,
        g.round().clamp(0.0, 255.0) as u8,
        b.round().clamp(0.0, 255.0) as u8,
        a,
    ))
}

fn parse_hsl(rest: &str) -> Option<(u8, u8, u8)> {
    let (comps, alpha) = split_components(rest);
    if comps.len() < 3 {
        return None;
    }
    let h = parse_hue(comps[0])? / 360.0;
    let s = comps[1].strip_suffix('%')?.trim().parse::<f32>().ok()? / 100.0;
    let l = comps[2].strip_suffix('%')?.trim().parse::<f32>().ok()? / 100.0;
    let a = alpha.unwrap_or(1.0).clamp(0.0, 1.0);
    if a <= 0.0 {
        return None;
    }
    let (r, g, b) = hsl_to_rgb(h, s.clamp(0.0, 1.0), l.clamp(0.0, 1.0));
    Some(over_white(r, g, b, a))
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (u8, u8, u8) {
    if s == 0.0 {
        let v = (l * 255.0).round() as u8;
        return (v, v, v);
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let hue = |mut t: f32| -> f32 {
        if t < 0.0 { t += 1.0; }
        if t > 1.0 { t -= 1.0; }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    let r = (hue(h + 1.0 / 3.0) * 255.0).round() as u8;
    let g = (hue(h) * 255.0).round() as u8;
    let b = (hue(h - 1.0 / 3.0) * 255.0).round() as u8;
    (r, g, b)
}

/// Parse `oklch(L C H)` (L in 0–1 or %, C, H in degrees) → sRGB.
fn parse_oklch(rest: &str) -> Option<(u8, u8, u8)> {
    let (comps, alpha) = split_components(rest);
    if comps.len() < 3 {
        return None;
    }
    let l = if let Some(p) = comps[0].strip_suffix('%') {
        p.trim().parse::<f32>().ok()? / 100.0
    } else {
        comps[0].trim().parse::<f32>().ok()?
    };
    let c = comps[1].trim().parse::<f32>().ok()?;
    let h = parse_hue(comps[2])?.to_radians();
    let a = alpha.unwrap_or(1.0).clamp(0.0, 1.0);
    if a <= 0.0 {
        return None;
    }
    let (r, g, b) = oklch_to_srgb(l, c, h);
    Some(over_white(r, g, b, a))
}

fn oklch_to_srgb(l: f32, c: f32, h_rad: f32) -> (u8, u8, u8) {
    // OKLCH -> OKLab
    oklab_to_srgb(l, c * h_rad.cos(), c * h_rad.sin())
}

/// Parse `oklab(L a b)` (L in 0–1 or %, a/b as numbers) → sRGB.
fn parse_oklab(rest: &str) -> Option<(u8, u8, u8)> {
    let (comps, alpha) = split_components(rest);
    if comps.len() < 3 {
        return None;
    }
    let l = if let Some(p) = comps[0].strip_suffix('%') {
        p.trim().parse::<f32>().ok()? / 100.0
    } else {
        comps[0].trim().parse::<f32>().ok()?
    };
    let a_axis = comps[1].trim().parse::<f32>().ok()?;
    let b_axis = comps[2].trim().parse::<f32>().ok()?;
    let a = alpha.unwrap_or(1.0).clamp(0.0, 1.0);
    if a <= 0.0 {
        return None;
    }
    let (r, g, b) = oklab_to_srgb(l, a_axis, b_axis);
    Some(over_white(r, g, b, a))
}

fn oklab_to_srgb(l: f32, a: f32, b: f32) -> (u8, u8, u8) {
    // OKLab -> LMS (nonlinear)
    let l_ = l + 0.3963377774 * a + 0.2158037573 * b;
    let m_ = l - 0.1055613458 * a - 0.0638541728 * b;
    let s_ = l - 0.0894841775 * a - 1.2914855480 * b;
    let (l3, m3, s3) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
    // LMS -> linear sRGB
    let r = 4.0767416621 * l3 - 3.3077115913 * m3 + 0.2309699292 * s3;
    let g = -1.2684380046 * l3 + 2.6097574011 * m3 - 0.3413193965 * s3;
    let bl = -0.0041960863 * l3 - 0.7034186147 * m3 + 1.7076147010 * s3;
    let enc = |x: f32| -> u8 {
        let x = x.clamp(0.0, 1.0);
        let s = if x <= 0.0031308 { 12.92 * x } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 };
        (s * 255.0).round().clamp(0.0, 255.0) as u8
    };
    (enc(r), enc(g), enc(bl))
}

fn parse_hwb(rest: &str) -> Option<(u8, u8, u8)> {
    let (comps, alpha) = split_components(rest);
    if comps.len() < 3 {
        return None;
    }
    let h = parse_hue(comps[0])? / 360.0;
    let w = comps[1].strip_suffix('%')?.trim().parse::<f32>().ok()? / 100.0;
    let bl = comps[2].strip_suffix('%')?.trim().parse::<f32>().ok()? / 100.0;
    let a = alpha.unwrap_or(1.0).clamp(0.0, 1.0);
    if a <= 0.0 {
        return None;
    }
    // HWB -> RGB: start from pure hue, mix with white then black.
    let (r0, g0, b0) = hsl_to_rgb(h, 1.0, 0.5);
    let mix = |c: u8| -> f32 {
        let cf = c as f32 / 255.0;
        let v = cf * (1.0 - w - bl) + w;
        v.clamp(0.0, 1.0) * 255.0
    };
    let r = mix(r0) as u8;
    let g = mix(g0) as u8;
    let b = mix(b0) as u8;
    Some(over_white(r, g, b, a))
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

/// Evaluate a `calc()` expression to px: sums, products, quotients, unary
/// signs and parentheses, with each number carrying its own unit.
///
/// A plain split on `+`/`-` is wrong here: the minus of a negative divisor
/// (`calc(650px / -2 - 21px)`, the way a centred card pulls itself back) is a
/// sign, not a subtraction. This walks the expression instead.
fn eval_sum(s: &str, fs: f32, c: f32) -> Option<f32> {
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    let value = calc_sum(&chars, &mut i, fs, c)?;
    skip_calc_space(&chars, &mut i);
    if i != chars.len() {
        return None; // trailing junk is not a valid expression
    }
    Some(value)
}

fn skip_calc_space(chars: &[char], i: &mut usize) {
    while *i < chars.len() && chars[*i].is_whitespace() {
        *i += 1;
    }
}

fn calc_sum(chars: &[char], i: &mut usize, fs: f32, c: f32) -> Option<f32> {
    let mut total = calc_product(chars, i, fs, c)?;
    loop {
        skip_calc_space(chars, i);
        match chars.get(*i) {
            Some('+') => {
                *i += 1;
                total += calc_product(chars, i, fs, c)?;
            }
            Some('-') => {
                *i += 1;
                total -= calc_product(chars, i, fs, c)?;
            }
            _ => return Some(total),
        }
    }
}

fn calc_product(chars: &[char], i: &mut usize, fs: f32, c: f32) -> Option<f32> {
    let mut value = calc_factor(chars, i, fs, c)?;
    loop {
        skip_calc_space(chars, i);
        match chars.get(*i) {
            Some('*') => {
                *i += 1;
                value *= calc_factor(chars, i, fs, c)?;
            }
            Some('/') => {
                *i += 1;
                let divisor = calc_factor(chars, i, fs, c)?;
                // Division by zero is invalid at computed-value time; the whole
                // expression is unusable rather than a made-up number.
                if divisor == 0.0 {
                    return None;
                }
                value /= divisor;
            }
            _ => return Some(value),
        }
    }
}

fn calc_factor(chars: &[char], i: &mut usize, fs: f32, c: f32) -> Option<f32> {
    skip_calc_space(chars, i);
    match chars.get(*i) {
        Some('-') => {
            *i += 1;
            Some(-calc_factor(chars, i, fs, c)?)
        }
        Some('+') => {
            *i += 1;
            calc_factor(chars, i, fs, c)
        }
        Some('(') => {
            *i += 1;
            let value = calc_sum(chars, i, fs, c)?;
            skip_calc_space(chars, i);
            if chars.get(*i) != Some(&')') {
                return None;
            }
            *i += 1;
            Some(value)
        }
        _ => calc_number(chars, i, fs, c),
    }
}

fn calc_number(chars: &[char], i: &mut usize, fs: f32, c: f32) -> Option<f32> {
    let start = *i;
    while *i < chars.len() && (chars[*i].is_ascii_digit() || chars[*i] == '.') {
        *i += 1;
    }
    if start == *i {
        return None;
    }
    let number: f32 = chars[start..*i].iter().collect::<String>().parse().ok()?;
    let unit_start = *i;
    while *i < chars.len() && (chars[*i].is_ascii_alphabetic() || chars[*i] == '%') {
        *i += 1;
    }
    let unit: String = chars[unit_start..*i].iter().collect();
    Some(match unit.as_str() {
        "" | "px" => number,
        "em" => number * fs,
        "rem" => number * 16.0,
        "%" => number / 100.0 * c,
        // An unknown unit makes the whole expression invalid, as in CSS.
        _ => return None,
    })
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
    // weights (default 50/50)
    let w1 = parts[0].split_whitespace().nth(1).and_then(|x| x.strip_suffix('%')).and_then(|x| x.parse::<f32>().ok()).unwrap_or(50.0);
    let w2 = parts[1].split_whitespace().nth(1).and_then(|x| x.strip_suffix('%')).and_then(|x| x.parse::<f32>().ok()).unwrap_or(50.0);
    let total = (w1 + w2).max(1.0);
    let is_transparent = |t: &str| {
        t.split_whitespace()
            .next()
            .map(|x| x.eq_ignore_ascii_case("transparent"))
            .unwrap_or(false)
    };
    // `color-mix(in oklab, X 45%, transparent)` is X at 45% alpha.
    let (c1, c2) = (parse_color(parts[0]), parse_color(parts[1]));
    if let (Some(c), true) = (c1, is_transparent(parts[1])) {
        let al = (w1 / total).clamp(0.0, 1.0);
        let (r, g, bl) = over_white(c.0, c.1, c.2, al);
        return Some(Value::ColorA(r, g, bl, al));
    }
    if let (Some(c), true) = (c2, is_transparent(parts[0])) {
        let al = (w2 / total).clamp(0.0, 1.0);
        let (r, g, bl) = over_white(c.0, c.1, c.2, al);
        return Some(Value::ColorA(r, g, bl, al));
    }
    let c1 = c1?;
    let c2 = c2?;
    let a = w1 / total;
    let b = w2 / total;
    let r = (c1.0 as f32 * a + c2.0 as f32 * b).round() as u8;
    let g = (c1.1 as f32 * a + c2.1 as f32 * b).round() as u8;
    let bl = (c1.2 as f32 * a + c2.2 as f32 * b).round() as u8;
    Some(Value::Color(r, g, bl))
}
