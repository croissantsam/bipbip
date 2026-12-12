use super::*;

/// `width: min-content | max-content | fit-content`: the box is as wide as its
/// content asks for, not as the line it sits in.
#[derive(Clone, Copy)]
pub(crate) enum IntrinsicWidth {
    Min,
    Max,
    Fit,
}

impl IntrinsicWidth {
    /// How the measuring pass reads the content: unwrapped for `max-content`,
    /// which `fit-content` also starts from (it clamps afterwards), and broken
    /// at every word for `min-content`.
    pub(crate) fn measure(self) -> Measure {
        match self {
            Self::Min => Measure::MinContent,
            Self::Max | Self::Fit => Measure::Line,
        }
    }
}

pub(crate) fn intrinsic_width(style: &ComputedStyle) -> Option<IntrinsicWidth> {
    match style.get("width")? {
        Value::Ident(s) | Value::Raw(s) => match s.trim() {
            "min-content" => Some(IntrinsicWidth::Min),
            "max-content" => Some(IntrinsicWidth::Max),
            "fit-content" => Some(IntrinsicWidth::Fit),
            _ => None,
        },
        _ => None,
    }
}

/// `overflow` as layout stores it: 0 visible, 1 hidden/clip (paint clips to the
/// padding box), 2 `auto`, 3 `scroll`. The last two name a scroll container:
/// `LayoutBox::is_scroll_container` and `scroll_extent` read them. Neither
/// scrolls yet, so neither clips either — a page that overflows an `auto` box
/// today keeps the picture it had.
pub(crate) fn overflow_mode(style: &ComputedStyle) -> u8 {
    match style.get("overflow") {
        Some(Value::Ident(s)) | Some(Value::Raw(s)) => match s.trim() {
            "hidden" | "clip" => 1,
            "auto" => 2,
            "scroll" => 3,
            _ => 0,
        },
        _ => 0,
    }
}

/// Resolve per-side border widths and color from longhands, the
/// `border-width`/`border-style`/`border-color` shorthands and the `border`
/// shorthand itself. A side only exists when its style is not `none`.
/// Resolve a box's background paint (the `background-color` layer). Gradient
/// layers are resolved separately by [`resolve_gradients`] and painted on top.
pub(crate) fn resolve_background(style: &ComputedStyle) -> Option<(u8, u8, u8, f32)> {
    if let Some(c) = style.get("background-color").and_then(|v| v.to_rgba()) {
        return Some(c);
    }
    // `background: #ff0000` is stored as a colour, not as raw text, so the
    // colour form has to be tried before giving up on the declaration.
    if let Some(c) = style.get("background").and_then(|v| v.to_rgba()) {
        return Some(c);
    }
    let shorthand = style.get("background").and_then(css_text)?;
    if shorthand.to_ascii_lowercase().contains("gradient(") {
        return None;
    }
    background_shorthand_color(&shorthand)
}

/// The colour layer of a `background` shorthand: the first token that parses
/// as a colour, so `url(a.png) no-repeat #fff` still yields white.
fn background_shorthand_color(shorthand: &str) -> Option<(u8, u8, u8, f32)> {
    if let Some(c) = swiftforge_css::parse_value(shorthand).and_then(|v| v.to_rgba()) {
        return Some(c);
    }
    shorthand
        .split_whitespace()
        .filter_map(|token| swiftforge_css::parse_value(token).and_then(|v| v.to_rgba()))
        .next()
}

/// Resolve `background-image` (or a gradient in the `background` shorthand) to
/// its gradient layers, topmost first.
pub(crate) fn resolve_gradients(style: &ComputedStyle) -> Vec<swiftforge_css::Gradient> {
    for prop in ["background-image", "background"] {
        let Some(text) = style.get(prop).and_then(css_text) else { continue };
        if !swiftforge_css::gradient::has_gradient(&text) {
            continue;
        }
        let layers = swiftforge_css::gradient::parse_background_image(&text);
        if !layers.is_empty() {
            return layers;
        }
    }
    Vec::new()
}

pub(crate) fn resolve_border(
    style: &ComputedStyle,
    font_size: f32,
    container: f32,
    current_color: (u8, u8, u8),
) -> (Spacing, [Option<(u8, u8, u8, f32)>; 4], [u8; 4]) {
    let shorthand = style.get("border").and_then(css_text);
    let mut widths = Spacing::default();
    // One color per side, in the order top, right, bottom, left: a box can paint
    // a different color on each edge, and a side that does not paint has none.
    let mut colors: [Option<(u8, u8, u8, f32)>; 4] = [None; 4];
    // The line style code per side (0 solid, 1 dashed, 2 dotted), in the same
    // order: each side cuts its own dashes, so the sides need not agree.
    let mut styles: [u8; 4] = [0; 4];

    for (idx, side) in ["top", "right", "bottom", "left"].into_iter().enumerate() {
        // `border-left: 2px dashed #f00` is a shorthand of its own. The cascade
        // keeps one computed value per property name, so the source order between
        // a side's shorthand and the box-wide longhands is gone; it is replaced by
        // form, narrowest first:
        //   border-left-style > border-left > border-style > border
        //   border-left-width > border-left > border-width > border
        //   border-left-color > border-left > border-color > border
        // (`border-left: solid` therefore beats a box-wide `border-style: dashed`,
        // exactly like `border-left-style: solid` does.)
        let side_shorthand = style.get(&format!("border-{side}")).and_then(css_text);
        let side_style = style
            .get(&format!("border-{side}-style"))
            .and_then(css_text)
            .or_else(|| side_shorthand.as_deref().and_then(shorthand_style))
            .or_else(|| {
                style.get("border-style").map(|v| match css_text(v) {
                    Some(s) => pick_shorthand(&s, idx),
                    None => String::new(),
                })
            })
            .or_else(|| shorthand.as_deref().and_then(shorthand_style))
            .unwrap_or_default();
        let side_style = side_style.trim().to_ascii_lowercase();
        if !is_border_style(&side_style) || side_style == "none" || side_style == "hidden" {
            continue;
        }
        let side_width = style
            .get(&format!("border-{side}-width"))
            .map(|v| v.to_px(font_size, container))
            .or_else(|| {
                side_shorthand
                    .as_deref()
                    .and_then(|s| shorthand_width(s, font_size, container))
            })
            .or_else(|| {
                style.get("border-width").map(|v| match css_text(v) {
                    Some(s) => length_token_px(&pick_shorthand(&s, idx), font_size, container)
                        .unwrap_or(0.0),
                    None => v.to_px(font_size, container),
                })
            })
            .or_else(|| shorthand.as_deref().and_then(|s| shorthand_width(s, font_size, container)))
            .unwrap_or(0.0);
        if side_width <= 0.0 {
            continue;
        }
        // The style belongs to the side, like the color: `border-style: dashed`
        // with a solid left side is a dashed ring with a solid left edge, and a
        // widthless side simply has no style of its own to contribute.
        styles[idx] = match side_style.as_str() {
            "dashed" => 1,
            "dotted" => 2,
            _ => 0,
        };
        match side {
            "top" => widths.top = side_width,
            "right" => widths.right = side_width,
            "bottom" => widths.bottom = side_width,
            _ => widths.left = side_width,
        }

        let side_color = style
            .get(&format!("border-{side}-color"))
            .and_then(|v| v.to_rgba())
            .or_else(|| {
                side_shorthand
                    .as_deref()
                    .and_then(shorthand_color)
                    .map(|c| (c.0, c.1, c.2, 1.0))
            })
            .or_else(|| {
                style.get("border-color").and_then(|v| match css_text(v) {
                    Some(s) => {
                        let picked = pick_shorthand(&s, idx);
                        // `border-color: red transparent`: the side paints nothing,
                        // so it gets a transparent color rather than the box's.
                        if picked.trim().eq_ignore_ascii_case("transparent") {
                            return Some((0, 0, 0, 0.0));
                        }
                        swiftforge_css::Value::Raw(picked).to_rgba()
                    }
                    None => v.to_rgba(),
                })
            })
            .or_else(|| shorthand.as_deref().and_then(shorthand_color).map(|c| (c.0, c.1, c.2, 1.0)))
            .unwrap_or((current_color.0, current_color.1, current_color.2, 1.0));
        colors[idx] = Some(side_color);
    }
    (widths, colors, styles)
}

/// A resolved `outline`: the ring's width, how far outside the border box it
/// starts, its color and its line style code (0 solid, 1 dashed, 2 dotted).
pub(crate) struct Outline {
    pub width: f32,
    pub offset: f32,
    pub color: Option<(u8, u8, u8, f32)>,
    pub style: u8,
}

/// No ring: `outline-style: none`, or a width of 0.
const NO_OUTLINE: Outline = Outline {
    width: 0.0,
    offset: 0.0,
    color: None,
    style: 0,
};

/// Resolve `outline`: one ring outside the border box, with a width, an offset, a
/// color and a line style. `outline-style` is `none` by default, so
/// `outline-width` alone paints nothing — and, as for a border side, a shorthand
/// that names no width gives width 0 (a browser would fall back to `medium`).
pub(crate) fn resolve_outline(
    style: &ComputedStyle,
    font_size: f32,
    container: f32,
    current_color: (u8, u8, u8),
) -> Outline {
    let shorthand = style.get("outline").and_then(css_text);
    let outline_style = style
        .get("outline-style")
        .and_then(css_text)
        .or_else(|| shorthand.as_deref().and_then(shorthand_style))
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if !is_border_style(&outline_style) || outline_style == "none" || outline_style == "hidden" {
        return NO_OUTLINE;
    }
    let width = style
        .get("outline-width")
        .map(|v| v.to_px(font_size, container))
        .or_else(|| shorthand.as_deref().and_then(|s| shorthand_width(s, font_size, container)))
        .unwrap_or(0.0);
    if width <= 0.0 {
        return NO_OUTLINE;
    }
    // `outline-offset` is a property of its own — the `outline` shorthand does not
    // set it — and it may be negative, which pulls the ring inside the border box.
    let offset = style
        .get("outline-offset")
        .map(|v| v.to_px(font_size, container))
        .unwrap_or(0.0);
    let color = style
        .get("outline-color")
        .and_then(|v| v.to_rgba())
        .or_else(|| {
            shorthand
                .as_deref()
                .and_then(shorthand_color)
                .map(|c| (c.0, c.1, c.2, 1.0))
        })
        .unwrap_or((current_color.0, current_color.1, current_color.2, 1.0));
    let code = match outline_style.as_str() {
        "dashed" => 1,
        "dotted" => 2,
        _ => 0,
    };
    Outline {
        width,
        offset,
        color: Some(color),
        style: code,
    }
}

/// Parse a bare length token (`2px`, `0.125rem`, `50%`) to pixels.
pub(crate) fn length_token_px(token: &str, font_size: f32, container: f32) -> Option<f32> {
    let t = token.trim();
    let (number, unit) = if let Some(n) = t.strip_suffix("px") {
        (n, "px")
    } else if let Some(n) = t.strip_suffix("rem") {
        (n, "rem")
    } else if let Some(n) = t.strip_suffix("em") {
        (n, "em")
    } else if let Some(n) = t.strip_suffix('%') {
        (n, "%")
    } else {
        (t, "")
    };
    let value: f32 = number.trim().parse().ok()?;
    Some(match unit {
        "px" => value,
        "rem" => value * 16.0,
        "em" => value * font_size,
        "%" => value / 100.0 * container,
        _ => value,
    })
}

/// Split a value on the commas that are not inside parentheses.
fn split_top_level(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut cur = String::new();
    for ch in s.chars() {
        match ch {
            '(' => {
                depth += 1;
                cur.push(ch);
            }
            ')' => {
                depth -= 1;
                cur.push(ch);
            }
            ',' if depth == 0 => out.push(std::mem::take(&mut cur)),
            _ => cur.push(ch),
        }
    }
    out.push(cur);
    out.into_iter()
        .map(|part| part.trim().to_string())
        .filter(|part| !part.is_empty())
        .collect()
}

/// Split on whitespace, keeping a functional value (`rgba(0, 0, 0, .2)`) whole.
fn split_tokens(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut cur = String::new();
    for ch in s.chars() {
        match ch {
            '(' => {
                depth += 1;
                cur.push(ch);
            }
            ')' => {
                depth -= 1;
                cur.push(ch);
            }
            c if c.is_whitespace() && depth == 0 => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// A color token as straight (rgb, alpha).
///
/// `Value::ColorA` carries its RGB composited over white, which is what an opaque
/// consumer wants; a shadow is blended with the alpha, so the white is taken back
/// out here — otherwise `rgba(0, 0, 0, 0.2)` would paint as 20% of `#ccc`.
fn straight_rgba(v: &swiftforge_css::Value) -> Option<(u8, u8, u8, f32)> {
    let (r, g, b, a) = v.to_rgba()?;
    // Undoing the over-white composite divides by the alpha, so it is only exact
    // for a color that was composited with enough alpha to survive 8 bits: below
    // 1/255 the source color is unrecoverable (and invisible anyway).
    if a >= 0.999 || a < 1.0 / 255.0 {
        return Some((r, g, b, a));
    }
    let straight = |c: u8| ((c as f32 - 255.0 * (1.0 - a)) / a).clamp(0.0, 255.0) as u8;
    Some((straight(r), straight(g), straight(b), a))
}

/// Parse `box-shadow` into its layers: `[inset] dx dy [blur] [spread] [color]`,
/// one layer per top-level comma. A layer without the two offsets is invalid, as
/// CSS says.
pub(crate) fn resolve_shadows(
    style: &ComputedStyle,
    font_size: f32,
    container: f32,
    current_color: (u8, u8, u8),
) -> Vec<crate::layout_box::Shadow> {
    let Some(text) = style.get("box-shadow").and_then(css_text) else {
        return Vec::new();
    };
    let text = text.trim();
    if text.is_empty() || text.eq_ignore_ascii_case("none") {
        return Vec::new();
    }
    let mut shadows = Vec::new();
    for layer in split_top_level(text) {
        let tokens = split_tokens(&layer);
        // `inset` may come before or after the color, so it is not positional.
        let inset = tokens.iter().any(|t| t.eq_ignore_ascii_case("inset"));
        let mut lengths: Vec<f32> = Vec::new();
        let mut color: Option<(u8, u8, u8, f32)> = None;
        for token in tokens.iter().filter(|t| !t.eq_ignore_ascii_case("inset")) {
            if let Some(c) = swiftforge_css::parse_value(&token).and_then(|v| straight_rgba(&v)) {
                color = Some(c);
                continue;
            }
            if let Some(px) = length_token_px(&token, font_size, container) {
                lengths.push(px);
            }
        }
        if lengths.len() < 2 {
            continue;
        }
        let (r, g, b) = current_color;
        shadows.push(crate::layout_box::Shadow {
            dx: lengths[0],
            dy: lengths[1],
            blur: lengths.get(2).copied().unwrap_or(0.0).max(0.0),
            spread: lengths.get(3).copied().unwrap_or(0.0),
            color: color.unwrap_or((r, g, b, 1.0)),
            inset,
        });
    }
    shadows
}

pub(crate) fn css_text(v: &swiftforge_css::Value) -> Option<String> {
    match v {
        swiftforge_css::Value::Ident(s) | swiftforge_css::Value::Raw(s) => Some(s.trim().to_string()),
        _ => None,
    }
}

pub(crate) fn is_border_style(t: &str) -> bool {
    matches!(
        t,
        "none" | "hidden" | "dotted" | "dashed" | "solid" | "double" | "groove" | "ridge" | "inset" | "outset"
    )
}

/// Pick the value for side `idx` out of a 1–4 value CSS shorthand.
pub(crate) fn pick_shorthand(s: &str, idx: usize) -> String {
    let s = s.trim();
    if s.is_empty() {
        return String::new();
    }
    // A single functional value (`rgb(...)`, `oklch(...)`, `color-mix(...)`) is
    // one value even though it contains spaces.
    if let Some(open) = s.find('(') {
        if s.ends_with(')') && !s[..open].contains(' ') {
            return s.to_string();
        }
    }
    let parts: Vec<&str> = s.split_whitespace().collect();
    match parts.len() {
        0 => String::new(),
        1 => parts[0].to_string(),
        2 => if idx % 2 == 0 { parts[0] } else { parts[1] }.to_string(),
        3 => match idx {
            0 => parts[0],
            2 => parts[2],
            _ => parts[1],
        }
        .to_string(),
        _ => parts[idx.min(3)].to_string(),
    }
}

/// Width token inside a `border` shorthand (`1px solid #ccc`).
pub(crate) fn shorthand_width(s: &str, font_size: f32, container: f32) -> Option<f32> {
    for tok in s.split_whitespace() {
        match tok {
            "thin" => return Some(1.0),
            "medium" => return Some(3.0),
            "thick" => return Some(5.0),
            "0" => return Some(0.0),
            _ => {}
        }
        if is_border_style(tok) || tok.starts_with('#') || tok.contains('(') {
            continue;
        }
        if let Some(px) = length_token_px(tok, font_size, container) {
            return Some(px);
        }
    }
    None
}

/// Style keyword inside a `border` shorthand.
pub(crate) fn shorthand_style(s: &str) -> Option<String> {
    s.split_whitespace()
        .find(|t| is_border_style(t))
        .map(|t| t.to_string())
}

/// Color token inside a `border` shorthand.
pub(crate) fn shorthand_color(s: &str) -> Option<(u8, u8, u8)> {
    if let Some(open) = s.find('(') {
        if let Some(close) = s.rfind(')') {
            let name_start = s[..open]
                .rfind(|c: char| c.is_whitespace())
                .map(|i| i + 1)
                .unwrap_or(0);
            if let Some(c) = swiftforge_css::Value::Raw(s[name_start..=close].to_string()).to_rgb() {
                return Some(c);
            }
        }
    }
    for tok in s.split_whitespace() {
        if is_border_style(tok) || tok == "0" {
            continue;
        }
        if let Some(c) = swiftforge_css::Value::Raw(tok.to_string()).to_rgb() {
            return Some(c);
        }
    }
    None
}

/// Mark a box and everything below it as not painted.
pub(crate) fn hide_subtree(b: &mut LayoutBox) {
    b.hidden = true;
    for child in &mut b.children {
        hide_subtree(child);
    }
}

/// Tags that participate in a text flow (as opposed to laying out their own
/// box), so a parent can fold them into its own wrapped text stream.
pub(crate) fn is_inline_text_tag(tag: &str) -> bool {
    matches!(
        tag,
        "span" | "a" | "em" | "strong" | "b" | "i" | "small" | "code" | "mark" | "u"
            | "s" | "sub" | "sup" | "cite" | "abbr" | "q" | "time" | "del" | "ins" | "kbd"
            | "samp" | "var" | "label" | "legend" | "figcaption"
    )
}

/// How a text flow treats whitespace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WhiteSpace {
    /// Collapse whitespace, wrap at spaces (the default).
    Normal,
    /// Collapse whitespace, never wrap.
    NoWrap,
    /// Keep spaces and newlines, never wrap.
    Pre,
    /// Keep spaces and newlines, still wrap.
    PreWrap,
    /// Collapse spaces, keep newlines, still wrap.
    PreLine,
}

/// Everything `white-space`, `overflow-wrap`, `word-break`, `letter-spacing`
/// and `word-spacing` say about one text flow.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TextFlow {
    pub white_space: WhiteSpace,
    /// `overflow-wrap: break-word`/`anywhere` or `word-break: break-all`: a word
    /// that does not fit is broken at the line edge instead of overflowing.
    pub break_words: bool,
    pub letter_spacing: f32,
    pub word_spacing: f32,
}

impl Default for TextFlow {
    fn default() -> Self {
        TextFlow {
            white_space: WhiteSpace::Normal,
            break_words: false,
            letter_spacing: 0.0,
            word_spacing: 0.0,
        }
    }
}

/// Read the text-flow properties of a computed style.
pub(crate) fn text_flow(style: &swiftforge_css::ComputedStyle, font_size: f32) -> TextFlow {
    let ident = |name: &str| -> Option<String> {
        match style.get(name) {
            Some(swiftforge_css::Value::Ident(s)) => Some(s.trim().to_ascii_lowercase()),
            Some(swiftforge_css::Value::Raw(s)) => Some(s.trim().to_ascii_lowercase()),
            _ => None,
        }
    };
    // `white-space` can carry two keywords (`pre wrap`); the first is what the
    // engine needs, except that `nowrap` wins for wrapping.
    let ws = ident("white-space").unwrap_or_default();
    let white_space = if ws.contains("nowrap") {
        WhiteSpace::NoWrap
    } else if ws.contains("pre-wrap") || ws.contains("break-spaces") {
        WhiteSpace::PreWrap
    } else if ws.contains("pre-line") {
        WhiteSpace::PreLine
    } else if ws.split_whitespace().any(|part| part == "pre") {
        WhiteSpace::Pre
    } else {
        WhiteSpace::Normal
    };
    let break_words = matches!(
        ident("overflow-wrap").or_else(|| ident("word-wrap")).as_deref(),
        Some("break-word") | Some("anywhere")
    ) || matches!(
        ident("word-break").as_deref(),
        Some("break-all") | Some("break-word")
    );
    TextFlow {
        white_space,
        break_words,
        letter_spacing: style
            .get("letter-spacing")
            .map(|v| v.to_px(font_size, 0.0))
            .unwrap_or(0.0),
        word_spacing: style
            .get("word-spacing")
            .map(|v| v.to_px(font_size, 0.0))
            .unwrap_or(0.0),
    }
}

/// Split text into words, keeping trailing spaces attached to the word.
pub(crate) fn split_keep_space(text: &str) -> Vec<(&str, usize)> {
    // Group each word with the whitespace that follows it, keeping the byte
    // offset of every group so lines can carry exact text ranges.
    let mut marks: Vec<(usize, bool)> = text
        .char_indices()
        .map(|(i, c)| (i, c.is_whitespace()))
        .collect();
    marks.push((text.len(), false));
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 1 < marks.len() {
        let start = marks[i].0;
        if marks[i].1 {
            while i + 1 < marks.len() && marks[i].1 {
                i += 1;
            }
        } else {
            while i + 1 < marks.len() && !marks[i].1 {
                i += 1;
            }
            while i + 1 < marks.len() && marks[i].1 {
                i += 1;
            }
        }
        out.push((&text[start..marks[i].0], start));
    }
    out
}

/// Parse a transform string into `(tx, ty, tx_pct, ty_pct, sx, sy, rotate)`:
/// translate offsets in px (and in fractions of the box's own size for `%`),
/// scale factors and a turn in radians (clockwise, as CSS measures a positive
/// angle). Supports `translate`/`translateX`/`translateY`, `scale`/`scaleX`/
/// `scaleY` and `rotate`/`rotateZ`.
pub(crate) fn parse_transform(
    value: Option<&swiftforge_css::Value>,
    font_size: f32,
    basis: f32,
) -> (f32, f32, f32, f32, f32, f32, f32) {
    let s = match value {
        Some(swiftforge_css::Value::Ident(s)) => s.clone(),
        Some(swiftforge_css::Value::Raw(s)) => s.clone(),
        _ => return (0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0),
    };
    let s = s.trim();
    if s.is_empty() || s == "none" {
        return (0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0);
    }
    let (mut tx, mut ty, mut tx_pct, mut ty_pct) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    let (mut sx, mut sy) = (1.0f32, 1.0f32);
    let mut rotate = 0.0f32;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_alphabetic() {
            let mut name = String::from(c);
            while let Some(&n) = chars.peek() {
                if n.is_ascii_alphabetic() { name.push(n); chars.next(); } else { break; }
            }
            // skip to '('
            while let Some(&n) = chars.peek() { if n=='(' { chars.next(); break; } else { chars.next(); } }
            let mut args = String::new();
            let mut depth = 1;
            while let Some(n) = chars.next() {
                if n=='(' { depth+=1; }
                if n==')' { depth-=1; if depth==0 { break; } }
                args.push(n);
            }
            let toks: Vec<&str> = args.split(',').map(|t| t.trim()).collect();
            let num = |t: &str| -> f32 {
                let t = t.strip_suffix("px").or_else(|| t.strip_suffix("deg")).unwrap_or(t);
                t.parse().unwrap_or(0.0)
            };
            // A `%` argument is a share of the box's own width (x) or height
            // (y), so it cannot become a px offset here.
            let pct = |t: &str| -> Option<f32> {
                t.strip_suffix('%')
                    .and_then(|v| v.trim().parse::<f32>().ok())
                    .map(|v| v / 100.0)
            };
            let (x, y) = (toks.first().copied(), toks.get(1).copied());
            match name.as_str() {
                "translate" => {
                    match x.map(|t| (pct(t), num(t))) {
                        Some((Some(p), _)) => tx_pct += p,
                        Some((None, n)) => tx += n,
                        None => {}
                    }
                    match y.map(|t| (pct(t), num(t))) {
                        Some((Some(p), _)) => ty_pct += p,
                        Some((None, n)) => ty += n,
                        None => {}
                    }
                }
                "translateX" => match x.map(|t| (pct(t), num(t))) {
                    Some((Some(p), _)) => tx_pct += p,
                    Some((None, n)) => tx += n,
                    None => {}
                },
                "translateY" => match x.map(|t| (pct(t), num(t))) {
                    Some((Some(p), _)) => ty_pct += p,
                    Some((None, n)) => ty += n,
                    None => {}
                },
                "scale" => { let v=x.map(num).unwrap_or(1.0); sx*=v; sy*=y.map(num).unwrap_or(v); }
                "scaleX" => { sx*=x.map(num).unwrap_or(1.0); }
                "scaleY" => { sy*=x.map(num).unwrap_or(1.0); }
                // `rotate` and its longhand `rotateZ`. Turns add up, as the
                // functions do; `rotateX`/`rotateY` are 3D and paint nothing.
                "rotate" | "rotateZ" => {
                    rotate += x.and_then(angle_radians).unwrap_or(0.0);
                }
                _ => {}
            }
        }
    }
    let _ = (font_size, basis);
    (tx, ty, tx_pct, ty_pct, sx, sy, rotate)
}

/// A CSS angle in radians: `45deg`, `0.5turn`, `1.57rad` or `100grad`.
fn angle_radians(token: &str) -> Option<f32> {
    let token = token.trim();
    let number = |t: &str| t.trim().parse::<f32>().ok();
    if let Some(v) = token.strip_suffix("grad") {
        return number(v).map(|v| v * std::f32::consts::PI / 200.0);
    }
    if let Some(v) = token.strip_suffix("turn") {
        return number(v).map(|v| v * std::f32::consts::TAU);
    }
    if let Some(v) = token.strip_suffix("rad") {
        return number(v);
    }
    if let Some(v) = token.strip_suffix("deg") {
        return number(v).map(f32::to_radians);
    }
    None
}

/// `transform-origin` on each axis. A keyword (`left`, `right`, `top`,
/// `bottom`, `center`), a percentage of the border box, or a length. One value
/// sets both axes when it is a vertical keyword, and otherwise sets the x axis;
/// the other axis stays at its `50%` default.
pub(crate) fn parse_transform_origin(
    style: &ComputedStyle,
    font_size: f32,
) -> (Origin, Origin) {
    let centre = Origin::Fraction(0.5);
    let text = match style.get("transform-origin") {
        Some(swiftforge_css::Value::Ident(s)) | Some(swiftforge_css::Value::Raw(s)) => s.clone(),
        _ => return (centre, centre),
    };
    let axis = |token: &str| -> Option<Origin> {
        let token = token.trim().to_ascii_lowercase();
        match token.as_str() {
            "left" | "top" => Some(Origin::Fraction(0.0)),
            "center" => Some(Origin::Fraction(0.5)),
            "right" | "bottom" => Some(Origin::Fraction(1.0)),
            other => {
                if let Some(v) = other.strip_suffix('%') {
                    return v.trim().parse::<f32>().ok().map(|p| Origin::Fraction(p / 100.0));
                }
                if let Some(v) = other.strip_suffix("px") {
                    return v.trim().parse::<f32>().ok().map(Origin::Px);
                }
                if let Some(v) = other.strip_suffix("em") {
                    return v.trim().parse::<f32>().ok().map(|e| Origin::Px(e * font_size));
                }
                other.parse::<f32>().ok().map(Origin::Px)
            }
        }
    };
    let tokens: Vec<&str> = text.split_whitespace().collect();
    match tokens.as_slice() {
        [] => (centre, centre),
        [one] => {
            let lower = one.to_ascii_lowercase();
            if lower == "top" || lower == "bottom" {
                (centre, axis(one).unwrap_or(centre))
            } else {
                (axis(one).unwrap_or(centre), centre)
            }
        }
        [x, y, ..] => (axis(x).unwrap_or(centre), axis(y).unwrap_or(centre)),
    }
}

/// `line-height` in pixels; `0` means `normal` (1.2 em of the box's own font).
///
/// CSS lets this be a unitless multiplier (`1.5`), a length (`24px`, `1.5em`) or
/// `normal`, and the multiplier is *not* a px length — which is why this cannot
/// go through [`swiftforge_css::Value::to_px`].
pub(crate) fn resolve_line_height(
    style: &swiftforge_css::ComputedStyle,
    font_size: f32,
) -> f32 {
    let Some(value) = style.get("line-height") else {
        return 0.0;
    };
    match value {
        swiftforge_css::Value::Number(n) => (n * font_size).max(0.0),
        swiftforge_css::Value::Length(n, unit) => match unit {
            swiftforge_css::LengthUnit::Px => *n,
            swiftforge_css::LengthUnit::Em => n * font_size,
            swiftforge_css::LengthUnit::Rem => n * 16.0,
            swiftforge_css::LengthUnit::Percent => n / 100.0 * font_size,
        },
        swiftforge_css::Value::Ident(s) | swiftforge_css::Value::Raw(s) => {
            let text = s.trim().to_ascii_lowercase();
            if text.is_empty() || text == "normal" {
                return 0.0;
            }
            if let Ok(multiplier) = text.parse::<f32>() {
                return (multiplier * font_size).max(0.0);
            }
            length_token_px(&text, font_size, font_size).unwrap_or(0.0)
        }
        _ => 0.0,
    }
}

/// The CSS text of a value, for properties that are read as plain strings
/// (`font-family`, `font-weight`, `font-style`).
pub(crate) fn value_text(value: &swiftforge_css::Value) -> Option<String> {
    match value {
        swiftforge_css::Value::Ident(s) | swiftforge_css::Value::Raw(s) => Some(s.clone()),
        swiftforge_css::Value::Number(n) => Some(if n.fract() == 0.0 {
            format!("{}", *n as i64)
        } else {
            n.to_string()
        }),
        swiftforge_css::Value::Length(n, _) => Some(n.to_string()),
        _ => None,
    }
}

/// The face a box's text is set in, resolved from `font-family`, `font-weight`
/// and `font-style`. Absent properties keep the inherited/default face.
pub(crate) fn resolve_font(style: &swiftforge_css::ComputedStyle) -> swiftforge_text::FontSpec {
    let mut font = swiftforge_text::FontSpec::default();
    if let Some(family) = style.get("font-family").and_then(value_text) {
        font.family = swiftforge_text::parse_font_family(&family);
        // A family a `@font-face` loaded is known to the platform text system
        // under the file's PostScript name. Carry that name in the run so the
        // shell draws the face layout measured, not a namesake it falls back to.
        if let Some(face) = swiftforge_text::registered_face(&font.family) {
            font.family = face;
        }
    }
    if let Some(weight) = style.get("font-weight").and_then(value_text) {
        font.weight = swiftforge_text::parse_font_weight(&weight);
    }
    if let Some(style_kind) = style.get("font-style").and_then(value_text) {
        font.italic = swiftforge_text::parse_font_style(&style_kind);
    }
    font
}

/// Build a text LayoutBox (for generated ::before/::after content).
#[allow(clippy::too_many_arguments)]
pub(crate) fn make_text_box(
    text: String,
    lines: Vec<LineBox>,
    w: f32,
    h: f32,
    font_size: f32,
    line_height: f32,
    color: (u8, u8, u8),
    font: swiftforge_text::FontSpec,
) -> LayoutBox {
    LayoutBox {
        node: NodeId(0),
        kind: BoxKind::Text,
        rect: crate::geometry::Rect::new(0.0, 0.0, w, h),
        margin: Spacing::all(0.0),
        padding: Spacing::all(0.0),
        border: Spacing::all(0.0),
        font_size,
        font,
        runs: Vec::new(),
        color,
        background: None,
        background_gradients: Vec::new(),
        border_radius: 0.0,
        border_corners: crate::Corners::default(),
        border_colors: [None; 4],
        border_styles: [0; 4],
        outline_width: 0.0,
        outline_offset: 0.0,
        outline_color: None,
        outline_style: 0,
        shadows: Vec::new(),
        flex_column: false,
        flex_wrap: false,
        justify_content: 0,
        align_items: 0,
        align_content: 0,
        align_self: None,
        min_height: 0.0,
        min_width: 0.0,
        max_width: f32::INFINITY,
        max_height: f32::INFINITY,
        gap: 0.0,
        cross_gap: 0.0,
        flex_grow: 0.0,
        flex_shrink: 1.0,
        flex_basis: None,
        text_align: 0,
        line_height: line_height,
        margin_auto_left: false,
        margin_auto_right: false,
        text_decoration: false,
        letter_spacing: 0.0,
        word_spacing: 0.0,
        grid_columns: 1,
        grid_span: 1,
        grid_tracks: Vec::new(),
        grid_row_tracks: Vec::new(),
        grid_areas: Vec::new(),
        grid_area: String::new(),
        grid_col_gap: 0.0,
        grid_row_gap: 0.0,
        image_src: String::new(),
        object_fit: 0,
        object_position: (crate::Origin::Fraction(0.5), crate::Origin::Fraction(0.5)),
        frame_src: String::new(),
        position: 0,
        z_index: None,
        stacking_context: false,
        fixed: false,
        text_overflow: 0,
        off_top: f32::NAN,
        off_top_pct: f32::NAN,
        off_left: f32::NAN,
        off_right: f32::NAN,
        off_bottom: f32::NAN,
        off_bottom_pct: f32::NAN,
        text,
        lines,
        children: Vec::new(),
        hidden: false,
        overflow: 0,
        columns: 0,
        column_gap: 0.0,
        tx: 0.0,
        tx_pct: 0.0,
        ty_pct: 0.0,
        ty: 0.0,
        sx: 1.0,
        sy: 1.0,
        rotate: 0.0,
        rotate_origin: (Origin::Fraction(0.5), Origin::Fraction(0.5)),
        opacity: 1.0,
        filter: Default::default(),
        snap_axis: 0,
        snap_mandatory: false,
        snap_align: 0,
        backdrop: 0.0,
        float: 0,
        grid_subgrid: false,
        marker: None,
        first_line: None,
        first_letter: None,
        selection_colour: None,
        selection_background: None,
        selection_range: None,
        backdrop_colour: None,
        top_layer: None,
    }
}
