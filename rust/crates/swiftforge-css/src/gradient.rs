//! CSS gradient parsing and sampling.
//!
//! Supports `linear-gradient()` and `radial-gradient()` (plus their repeating
//! forms, whose stop range tiles along the gradient line), several comma-separated
//! `background-image` layers, and stops written with hex, `transparent`,
//! `rgb()`, `hsl()`, `oklch()`/`oklab()` colors, percentages and positions.

const SQRT2: f32 = std::f32::consts::SQRT_2;

/// One color stop. `color` is straight (non-premultiplied) sRGB 0–255 with
/// alpha 0–1; `pos` is a fraction of the gradient line (0 = start).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorStop {
    pub color: [f32; 4],
    pub pos: f32,
}

/// The geometry of a gradient, in fractions of the painted box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GradientKind {
    /// CSS angle in degrees: 0 = to top, 90 = to right.
    Linear { angle: f32 },
    /// Center and radii as fractions of the box width/height.
    Radial { cx: f32, cy: f32, rx: f32, ry: f32 },
}

/// A parsed gradient: its geometry plus its stops (sorted by position).
#[derive(Debug, Clone, PartialEq)]
pub struct Gradient {
    pub kind: GradientKind,
    pub stops: Vec<ColorStop>,
    /// `repeating-linear-gradient()` / `repeating-radial-gradient()`: the
    /// stop range repeats along the gradient line instead of ending there.
    pub repeating: bool,
}

impl Gradient {
    /// Sample the gradient at normalized box coordinates `u`/`v` (0–1).
    /// Returns straight sRGB 0–255 plus alpha.
    pub fn sample(&self, u: f32, v: f32) -> [f32; 4] {
        let mut t = match self.kind {
            GradientKind::Linear { angle } => {
                let (sin, cos) = angle.to_radians().sin_cos();
                let (dx, dy) = (sin, -cos);
                let norm = dx.abs() + dy.abs();
                if norm <= f32::EPSILON {
                    0.5
                } else {
                    0.5 + (u - 0.5) * dx / norm + (v - 0.5) * dy / norm
                }
            }
            GradientKind::Radial { cx, cy, rx, ry } => {
                let dx = (u - cx) / rx.max(1e-4);
                let dy = (v - cy) / ry.max(1e-4);
                (dx * dx + dy * dy).sqrt()
            }
        };
        if self.repeating {
            // The span between the first and last stop is one tile; a sample
            // outside it wraps back into it, which is what makes a repeating
            // gradient repeat instead of ending on its last colour.
            let first = self.stops.first().map(|s| s.pos).unwrap_or(0.0);
            let last = self.stops.last().map(|s| s.pos).unwrap_or(1.0);
            let span = last - first;
            if span > 1e-6 {
                t = first + (t - first).rem_euclid(span);
            }
        }
        self.color_at(t)
    }

    /// Color at gradient-line position `t`, interpolating stops in
    /// premultiplied space (so fades to transparent do not darken).
    fn color_at(&self, t: f32) -> [f32; 4] {
        let stops = &self.stops;
        let first = stops[0];
        if t <= first.pos {
            return first.color;
        }
        for w in stops.windows(2) {
            let (a, b) = (w[0], w[1]);
            if t <= b.pos {
                let span = b.pos - a.pos;
                let f = if span > 1e-6 { ((t - a.pos) / span).clamp(0.0, 1.0) } else { 1.0 };
                let (aa, ba) = (a.color[3], b.color[3]);
                let out_a = aa + (ba - aa) * f;
                if out_a <= 1e-4 {
                    return [0.0, 0.0, 0.0, 0.0];
                }
                let chan = |i: usize| -> f32 {
                    let prem = a.color[i] * aa * (1.0 - f) + b.color[i] * ba * f;
                    (prem / out_a).clamp(0.0, 255.0)
                };
                return [chan(0), chan(1), chan(2), out_a];
            }
        }
        stops[stops.len() - 1].color
    }
}

/// Parse a `background-image` value into its gradient layers, topmost first
/// (the CSS paint order).
pub fn parse_background_image(text: &str) -> Vec<Gradient> {
    let mut out = Vec::new();
    for layer in split_top_level(text) {
        if let Some(g) = parse_layer(layer) {
            out.push(g);
        }
    }
    out
}

/// Does this value contain a gradient layer?
pub fn has_gradient(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("gradient(")
}

fn parse_layer(layer: &str) -> Option<Gradient> {
    let layer = layer.trim();
    let lower = layer.to_ascii_lowercase();
    let (prefix, radial, repeating) = if lower.starts_with("repeating-linear-gradient(") {
        ("repeating-linear-gradient(", false, true)
    } else if lower.starts_with("repeating-radial-gradient(") {
        ("repeating-radial-gradient(", true, true)
    } else if lower.starts_with("linear-gradient(") {
        ("linear-gradient(", false, false)
    } else if lower.starts_with("radial-gradient(") {
        ("radial-gradient(", true, false)
    } else {
        return None;
    };
    if !layer.ends_with(')') {
        return None;
    }
    let inner = &layer[prefix.len()..layer.len() - 1];
    let args = split_top_level(inner);
    let mut gradient = if radial {
        parse_radial(&args)?
    } else {
        parse_linear(&args)?
    };
    gradient.repeating = repeating;
    Some(gradient)
}

fn parse_linear(args: &[&str]) -> Option<Gradient> {
    let mut angle = 180.0f32;
    let mut start = 0usize;
    if let Some(first) = args.first() {
        if let Some(a) = parse_direction(first) {
            angle = a;
            start = 1;
        }
    }
    let stops = parse_stops(&args[start.min(args.len())..])?;
    Some(Gradient { kind: GradientKind::Linear { angle }, stops, repeating: false })
}

/// `to right`, `to bottom left`, `135deg`, `0.25turn`, `100grad`.
fn parse_direction(s: &str) -> Option<f32> {
    let s = s.trim().to_ascii_lowercase();
    if let Some(rest) = s.strip_prefix("to ") {
        let (right, left) = (rest.contains("right"), rest.contains("left"));
        let (top, bottom) = (rest.contains("top"), rest.contains("bottom"));
        return Some(match (right, left, top, bottom) {
            (true, _, true, _) => 45.0,
            (true, _, _, true) => 135.0,
            (_, true, true, _) => 315.0,
            (_, true, _, true) => 225.0,
            (true, _, _, _) => 90.0,
            (_, true, _, _) => 270.0,
            (_, _, true, _) => 0.0,
            (_, _, _, true) => 180.0,
            // `to center` is not valid CSS; treat as bottom.
            _ => 180.0,
        });
    }
    if let Some(n) = s.strip_suffix("deg") {
        return n.trim().parse::<f32>().ok();
    }
    if let Some(n) = s.strip_suffix("turn") {
        return n.trim().parse::<f32>().ok().map(|t| t * 360.0);
    }
    if let Some(n) = s.strip_suffix("grad") {
        return n.trim().parse::<f32>().ok().map(|g| g * 0.9);
    }
    if let Some(n) = s.strip_suffix("rad") {
        return n.trim().parse::<f32>().ok().map(|r| r.to_degrees());
    }
    None
}

fn parse_radial(args: &[&str]) -> Option<Gradient> {
    let mut cx = 0.5f32;
    let mut cy = 0.5f32;
    let mut circle = false;
    let mut explicit: Vec<f32> = Vec::new();
    let mut start = 0usize;
    for arg in args {
        let a = arg.trim();
        if a.is_empty() || starts_with_color(a) {
            break;
        }
        start += 1;
        let lower = a.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("at ") {
            let (x, y) = parse_position(rest);
            cx = x;
            cy = y;
            continue;
        }
        for word in lower.split_whitespace() {
            match word {
                "circle" => circle = true,
                "ellipse" | "closest-side" | "closest-corner" | "farthest-side" | "farthest-corner"
                | "contain" | "cover" => {}
                _ => {
                    if let Some(v) = length_percent(word) {
                        if word.ends_with('%') || !explicit.is_empty() {
                            explicit.push(v);
                        }
                    }
                }
            }
        }
    }
    let stops = parse_stops(&args[start.min(args.len())..])?;
    // Default size: farthest-corner ellipse passing through the far corner.
    let fx = cx.max(1.0 - cx).max(1e-3);
    let fy = cy.max(1.0 - cy).max(1e-3);
    let (mut rx, mut ry) = (fx * SQRT2, fy * SQRT2);
    if circle {
        let r = rx.max(ry);
        rx = r;
        ry = r;
    }
    if let Some(v) = explicit.first() {
        rx = *v;
    }
    if let Some(v) = explicit.get(1) {
        ry = *v;
    } else if explicit.len() == 1 && !circle {
        ry = rx;
    }
    Some(Gradient {
        kind: GradientKind::Radial { cx, cy, rx, ry },
        stops,
        repeating: false,
    })
}

fn parse_position(text: &str) -> (f32, f32) {
    let mut x: Option<f32> = None;
    let mut y: Option<f32> = None;
    for word in text.split_whitespace() {
        match word {
            "left" => x = Some(0.0),
            "right" => x = Some(1.0),
            "top" => y = Some(0.0),
            "bottom" => y = Some(1.0),
            "center" => {}
            _ => {
                if let Some(v) = length_percent(word) {
                    if x.is_none() {
                        x = Some(v);
                    } else if y.is_none() {
                        y = Some(v);
                    }
                }
            }
        }
    }
    (x.unwrap_or(0.5), y.unwrap_or(0.5))
}

/// A percentage (`55%`) or bare number (`0.55`) as a fraction.
fn length_percent(word: &str) -> Option<f32> {
    let w = word.trim();
    if let Some(p) = w.strip_suffix('%') {
        return p.trim().parse::<f32>().ok().map(|n| n / 100.0);
    }
    w.parse::<f32>().ok()
}

fn starts_with_color(s: &str) -> bool {
    let s = s.trim();
    if s.starts_with('#') {
        return true;
    }
    if let Some(open) = s.find('(') {
        let name = s[..open].trim().to_ascii_lowercase();
        if matches!(name.as_str(), "rgb" | "rgba" | "hsl" | "hsla" | "oklch" | "oklab" | "hwb" | "color") {
            return true;
        }
    }
    let word = s.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
    keyword_color(&word).is_some()
}

fn parse_stops(args: &[&str]) -> Option<Vec<ColorStop>> {
    let mut raw: Vec<([f32; 4], Vec<f32>)> = Vec::new();
    for arg in args {
        let arg = arg.trim();
        if arg.is_empty() {
            continue;
        }
        let Some((color, rest)) = take_color(arg) else { continue };
        let mut positions = Vec::new();
        for word in rest.split_whitespace() {
            // Color hints (`20%` alone) are ignored; they only shift midpoints.
            if let Some(p) = length_percent(word) {
                positions.push(p);
            }
        }
        if positions.len() >= 2 {
            raw.push((color, vec![positions[0]]));
            raw.push((color, vec![positions[1]]));
        } else {
            raw.push((color, positions));
        }
    }
    if raw.len() < 2 {
        return None;
    }
    let mut stops: Vec<ColorStop> = raw
        .iter()
        .map(|(c, p)| ColorStop { color: *c, pos: p.first().copied().unwrap_or(f32::NAN) })
        .collect();
    // Resolve missing positions per CSS: endpoints default to 0/1, interior
    // stops are spread evenly between their known neighbours.
    if stops[0].pos.is_nan() {
        stops[0].pos = 0.0;
    }
    let n = stops.len();
    if stops[n - 1].pos.is_nan() {
        stops[n - 1].pos = 1.0;
    }
    let mut i = 0;
    while i < n {
        if stops[i].pos.is_nan() {
            let prev = i - 1;
            let mut j = i;
            while j < n && stops[j].pos.is_nan() {
                j += 1;
            }
            let (p0, p1) = (stops[prev].pos, stops[j].pos);
            let steps = (j - prev) as f32;
            for k in i..j {
                stops[k].pos = p0 + (p1 - p0) * ((k - prev) as f32 / steps);
            }
            i = j;
        } else {
            i += 1;
        }
    }
    // Positions must be non-decreasing.
    for i in 1..n {
        if stops[i].pos < stops[i - 1].pos {
            stops[i].pos = stops[i - 1].pos;
        }
    }
    Some(stops)
}

/// Split a stop into its leading color and the rest of the text.
fn take_color(s: &str) -> Option<([f32; 4], &str)> {
    let s = s.trim_start();
    if let Some(rest) = s.strip_prefix('#') {
        let end = rest
            .find(|c: char| !c.is_ascii_hexdigit())
            .unwrap_or(rest.len());
        let color = hex_color(&rest[..end])?;
        return Some((color, rest[end..].trim_start()));
    }
    if let Some(open) = s.find('(') {
        let name = s[..open].trim().to_ascii_lowercase();
        if matches!(name.as_str(), "rgb" | "rgba" | "hsl" | "hsla" | "oklch" | "oklab" | "hwb" | "color") {
            let close = matching_paren(s, open)?;
            let text = &s[..=close];
            let color = color_rgba(text)?;
            return Some((color, s[close + 1..].trim_start()));
        }
    }
    let end = s.find(char::is_whitespace).unwrap_or(s.len());
    let color = keyword_color(&s[..end])?;
    Some((color, s[end..].trim_start()))
}

fn matching_paren(s: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (i, c) in s.char_indices().skip_while(|(i, _)| *i < open) {
        match c {
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

fn hex_color(hex: &str) -> Option<[f32; 4]> {
    let h = hex.trim();
    let chan = |s: &str| -> Option<f32> { u8::from_str_radix(s, 16).ok().map(|v| v as f32) };
    match h.len() {
        3 => Some([
            chan(&h[0..1].repeat(2))?,
            chan(&h[1..2].repeat(2))?,
            chan(&h[2..3].repeat(2))?,
            1.0,
        ]),
        4 => Some([
            chan(&h[0..1].repeat(2))?,
            chan(&h[1..2].repeat(2))?,
            chan(&h[2..3].repeat(2))?,
            chan(&h[3..4].repeat(2))? / 255.0,
        ]),
        6 => Some([chan(&h[0..2])?, chan(&h[2..4])?, chan(&h[4..6])?, 1.0]),
        8 => Some([
            chan(&h[0..2])?,
            chan(&h[2..4])?,
            chan(&h[4..6])?,
            chan(&h[6..8])? / 255.0,
        ]),
        _ => None,
    }
}

fn keyword_color(word: &str) -> Option<[f32; 4]> {
    let c = match word.to_ascii_lowercase().as_str() {
        "transparent" => return Some([0.0, 0.0, 0.0, 0.0]),
        "black" => [0.0, 0.0, 0.0],
        "white" => [255.0, 255.0, 255.0],
        "red" => [255.0, 0.0, 0.0],
        "green" => [0.0, 128.0, 0.0],
        "blue" => [0.0, 0.0, 255.0],
        "gray" | "grey" => [128.0, 128.0, 128.0],
        _ => return None,
    };
    Some([c[0], c[1], c[2], 1.0])
}

/// Parse any color notation to straight RGB 0–255 plus alpha.
pub fn color_rgba(text: &str) -> Option<[f32; 4]> {
    let text = text.trim();
    if text.eq_ignore_ascii_case("transparent") {
        return Some([0.0, 0.0, 0.0, 0.0]);
    }
    if let Some(hex) = text.strip_prefix('#') {
        return hex_color(hex);
    }
    let lower = text.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("oklch(").and_then(|s| s.strip_suffix(')')) {
        let (comps, alpha) = split_components(rest);
        if comps.len() < 3 {
            return None;
        }
        let l = number_or_percent(comps[0])?;
        let c = comps[1].trim().parse::<f32>().ok()?;
        let h = comps[2].trim().trim_end_matches("deg").parse::<f32>().ok()?.to_radians();
        let rgb = oklab_to_rgb255(l, c * h.cos(), c * h.sin());
        return Some([rgb[0], rgb[1], rgb[2], alpha.unwrap_or(1.0).clamp(0.0, 1.0)]);
    }
    if let Some(rest) = lower.strip_prefix("oklab(").and_then(|s| s.strip_suffix(')')) {
        let (comps, alpha) = split_components(rest);
        if comps.len() < 3 {
            return None;
        }
        let l = number_or_percent(comps[0])?;
        let a = comps[1].trim().parse::<f32>().ok()?;
        let b = comps[2].trim().parse::<f32>().ok()?;
        let rgb = oklab_to_rgb255(l, a, b);
        return Some([rgb[0], rgb[1], rgb[2], alpha.unwrap_or(1.0).clamp(0.0, 1.0)]);
    }
    // Everything else (rgb/hsl/named) goes through the general value parser.
    match crate::value::parse_value(text) {
        Some(crate::value::Value::ColorA(r, g, b, a)) => Some([r as f32, g as f32, b as f32, a]),
        Some(crate::value::Value::Color(r, g, b)) => Some([r as f32, g as f32, b as f32, 1.0]),
        Some(crate::value::Value::NamedColor(crate::value::NamedColor::Transparent)) => {
            Some([0.0, 0.0, 0.0, 0.0])
        }
        Some(v) => v
            .to_rgb()
            .map(|(r, g, b)| [r as f32, g as f32, b as f32, 1.0]),
        None => None,
    }
}

fn number_or_percent(s: &str) -> Option<f32> {
    let s = s.trim();
    if let Some(p) = s.strip_suffix('%') {
        return p.trim().parse::<f32>().ok().map(|n| n / 100.0);
    }
    s.parse::<f32>().ok()
}

/// Split `L C H / A` or legacy comma forms into components and alpha.
fn split_components(rest: &str) -> (Vec<&str>, Option<f32>) {
    let rest = rest.trim();
    if let Some((main, a)) = rest.split_once('/') {
        let comps: Vec<&str> = main.split_whitespace().collect();
        return (comps, a.trim().trim_end_matches('%').parse::<f32>().ok());
    }
    if rest.contains(',') {
        let comps: Vec<&str> = rest.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
        if comps.len() == 4 {
            let alpha = comps[3].parse::<f32>().ok();
            return (comps[..3].to_vec(), alpha);
        }
        return (comps, None);
    }
    (rest.split_whitespace().collect(), None)
}

fn oklab_to_rgb255(l: f32, a: f32, b: f32) -> [f32; 3] {
    let l_ = l + 0.3963377774 * a + 0.2158037573 * b;
    let m_ = l - 0.1055613458 * a - 0.0638541728 * b;
    let s_ = l - 0.0894841775 * a - 1.2914855480 * b;
    let (l3, m3, s3) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
    let r = 4.0767416621 * l3 - 3.3077115913 * m3 + 0.2309699292 * s3;
    let g = -1.2684380046 * l3 + 2.6097574011 * m3 - 0.3413193965 * s3;
    let bl = -0.0041960863 * l3 - 0.7034186147 * m3 + 1.7076147010 * s3;
    let enc = |x: f32| -> f32 {
        let x = x.clamp(0.0, 1.0);
        let s = if x <= 0.0031308 { 12.92 * x } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 };
        s * 255.0
    };
    [enc(r), enc(g), enc(bl)]
}

/// Split a comma-separated list at top level only (commas inside functions
/// such as `oklch(78% .16 40 / .55)` stay with their layer).
fn split_top_level(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (i, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                out.push(text[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(text[start..].trim());
    out.into_iter().filter(|s| !s.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: &str = "radial-gradient(at 12% 8%, oklch(78% .16 40 / .55) 0, #0000 55%), \
                        radial-gradient(at 88% 15%, oklch(72% .14 300 / .5) 0, #0000 55%), \
                        radial-gradient(at 75% 85%, oklch(78% .16 75 / .55) 0, #0000 55%), \
                        radial-gradient(at 20% 90%, oklch(65% .13 220 / .45) 0, #0000 55%), \
                        radial-gradient(oklch(82% .12 25 / .35) 0, #0000 60%)";

    #[test]
    fn parses_multiple_radial_layers() {
        let layers = parse_background_image(BODY);
        assert_eq!(layers.len(), 5, "layers: {layers:#?}");
        for l in &layers {
            assert_eq!(l.stops.len(), 2);
            assert!((l.stops[1].color[3] - 0.0).abs() < 1e-3, "fade to transparent");
        }
        match layers[0].kind {
            GradientKind::Radial { cx, cy, .. } => {
                assert!((cx - 0.12).abs() < 1e-3, "cx {cx}");
                assert!((cy - 0.08).abs() < 1e-3, "cy {cy}");
            }
            other => panic!("expected radial, got {other:?}"),
        }
        // Last layer is centred (no `at`), stop at 60%.
        match layers[4].kind {
            GradientKind::Radial { cx, cy, .. } => {
                assert!((cx - 0.5).abs() < 1e-3 && (cy - 0.5).abs() < 1e-3);
            }
            other => panic!("expected radial, got {other:?}"),
        }
        assert!((layers[4].stops[1].pos - 0.60).abs() < 1e-3);
    }

    #[test]
    fn samples_radial_center_to_edge() {
        let layers = parse_background_image(BODY);
        let g = &layers[0];
        let center = g.sample(0.12, 0.08);
        assert!(center[3] > 0.5, "center is mostly opaque: {center:?}");
        let far = g.sample(0.95, 0.95);
        assert!(far[3] < 0.01, "far away is transparent: {far:?}");
    }

    #[test]
    fn parses_linear_glass_gradient() {
        let layers = parse_background_image(
            "linear-gradient(135deg, oklab(0.9 0.02 0.03 / 0.55), oklab(0.8 -0.02 0.05 / 0.15))",
        );
        assert_eq!(layers.len(), 1);
        match layers[0].kind {
            GradientKind::Linear { angle } => assert!((angle - 135.0).abs() < 1e-3),
            other => panic!("expected linear, got {other:?}"),
        }
        assert!((layers[0].stops[0].color[3] - 0.55).abs() < 1e-3);
        assert!((layers[0].stops[1].color[3] - 0.15).abs() < 1e-3);
    }

    #[test]
    fn parses_direction_keywords() {
        let g = &parse_background_image("linear-gradient(to right, #fff, #000)")[0];
        match g.kind {
            GradientKind::Linear { angle } => assert!((angle - 90.0).abs() < 1e-3),
            other => panic!("{other:?}"),
        }
        let g = &parse_background_image("linear-gradient(to bottom, red, blue)")[0];
        match g.kind {
            GradientKind::Linear { angle } => assert!((angle - 180.0).abs() < 1e-3),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn ignores_non_gradients() {
        assert!(parse_background_image("none").is_empty());
        assert!(parse_background_image("url(/a.png)").is_empty());
        assert!(has_gradient(BODY));
        assert!(!has_gradient("url(/a.png)"));
    }
}
