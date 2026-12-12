//! The scalar values one computed style answers for one box.
//!
//! `build_box` asks each question once, here, and keeps the answers in a
//! [`Metrics`]: the box model, the four size bounds, the flex item, the
//! position, the text flow and the grid. Grouping them by CSS family keeps each
//! resolver short and keeps a name like `margin` from meaning two things.

use super::*;
use crate::{RadiusLength, RadiusSpec};

/// Everything a box reads from its style before it builds anything.
pub(crate) struct Metrics {
    pub font_size: f32,
    pub font: swiftforge_text::FontSpec,
    pub color: (u8, u8, u8),
    pub background: Option<(u8, u8, u8, f32)>,
    pub background_gradients: Vec<swiftforge_css::Gradient>,
    /// `filter`: the blur and the colour functions the box's own paint takes.
    pub filter: crate::Filter,
    /// `scroll-snap-type` and `scroll-snap-align` of one box.
    pub snap: Snap,
    /// The decorations that sit beside the box's own chrome.
    pub decor: Decor,
    pub edges: Edges,
    pub sizing: Sizing,
    pub item: Item,
    pub placement: Placement,
    pub text: TextStyle,
    pub grid: Grid,
    pub replaced: Replaced,
}

/// How a replaced box fits its picture inside its content box.
pub(crate) struct Replaced {
    /// 0 fill, 1 contain, 2 cover, 3 none, 4 scale-down.
    pub fit: u8,
    /// `object-position` on each axis.
    pub position: (crate::Origin, crate::Origin),
}

/// The box model of one box: its edges, its border, its outline and its corners.
pub(crate) struct Edges {
    pub margin: Spacing,
    pub padding: Spacing,
    pub border: Spacing,
    pub border_colors: [Option<(u8, u8, u8, f32)>; 4],
    pub border_styles: [u8; 4],
    pub outline: Outline,
    /// `border-radius` before the box's own size is known: a percentage can
    /// only resolve against the final border box.
    pub corners: RadiusSpec,
    /// `margin-left: auto` / `margin-right: auto`, so flex and block layout can
    /// absorb free space with them.
    pub margin_auto_left: bool,
    pub margin_auto_right: bool,
}

/// The size bounds and the width this box uses. Every length here is a
/// content-box length: a `border-box` style has its padding and border taken out
/// once, in [`sizing`].
pub(crate) struct Sizing {
    pub min_width: f32,
    pub max_width: f32,
    pub min_height: f32,
    pub max_height: f32,
    /// `width / height`, written `16 / 9`, `16/9` or `1.5`.
    pub aspect_ratio: Option<f32>,
    /// The authored `width` and `height`, when each is a positive length.
    pub declared_width: Option<f32>,
    pub declared_height: Option<f32>,
    /// The content width the box uses.
    pub width: f32,
}

/// The flex item properties of one box, used when it is a child of a flex
/// container.
pub(crate) struct Item {
    pub grow: f32,
    pub shrink: f32,
    pub basis: Option<f32>,
    /// The box's own cross-axis alignment, overriding the container's
    /// `align-items`. `None` is `align-self: auto`.
    pub align_self: Option<u8>,
}

/// Where a box goes: its position mode, its stacking index and its offsets.
pub(crate) struct Placement {
    pub position: u8,
    pub fixed: bool,
    pub z_index: Option<i32>,
    /// Offsets in px; NaN when the property is absent or a percentage.
    pub top: f32,
    pub left: f32,
    pub right: f32,
    pub bottom: f32,
    /// `top`/`bottom` written as a percentage: a fraction of the containing
    /// block's height, kept until that height is known.
    pub top_pct: f32,
    pub bottom_pct: f32,
}

/// The text properties of one box: alignment, line height, decoration, the
/// ellipsis and the flow its own text is broken with.
pub(crate) struct TextStyle {
    /// 0=left, 1=center, 2=right.
    pub align: u8,
    /// Line height in px; 0 = default (1.2em).
    pub line_height: f32,
    pub decoration: bool,
    /// 0 = cut the overflow at the line edge, 1 = ellipsis.
    pub overflow: u8,
    pub flow: TextFlow,
}

/// The grid properties of one box: the column count, the gap and the item's
/// span.
pub(crate) struct Grid {
    pub columns: u32,
    pub span: u32,
    pub col_gap: f32,
    pub row_gap: f32,
}

/// The snap properties of one box: whether it makes its scroll offsets stop on
/// points, and whether it is itself one of those points.
pub(crate) struct Snap {
    /// `scroll-snap-type`: 0 = none, 1 = x, 2 = y, 3 = both.
    pub axis: u8,
    /// `mandatory` (true) or `proximity` (false).
    pub mandatory: bool,
    /// `scroll-snap-align`: 0 = none, 1 = start, 2 = center, 3 = end.
    pub align: u8,
}

/// What a box adds beside its own chrome: a backdrop filter, a float, a subgrid,
/// and the pseudo-elements whose paint the box itself drives.
pub(crate) struct Decor {
    /// `backdrop-filter: blur(<n>px)`; 0 = none.
    pub backdrop: f32,
    /// `float`: 0 = none, 1 = left, 2 = right.
    pub float: u8,
    /// `grid-template-columns: subgrid`.
    pub subgrid: bool,
    /// The `::marker` text and colour, when this box paints one.
    pub marker: Option<(String, (u8, u8, u8))>,
    /// `::first-line` colour.
    pub first_line: Option<(u8, u8, u8)>,
    /// `::selection` text colour.
    pub selection_colour: Option<(u8, u8, u8)>,
    /// `::selection` background colour.
    pub selection_background: Option<(u8, u8, u8)>,
    /// `::first-letter` colour.
    pub first_letter: Option<(u8, u8, u8)>,
    /// `::backdrop` fill: its `background-color` as RGB plus source alpha.
    pub modal_backdrop: Option<((u8, u8, u8), f32)>,
}

impl<'a> Builder<'a> {
    /// Resolve every scalar the style answers for `id`, at `avail_width`.
    pub(super) fn metrics(&self, id: NodeId, style: &ComputedStyle, avail_width: f32) -> Metrics {
        let font_size = style
            .get("font-size")
            .map(|v| v.to_px(16.0, avail_width))
            .unwrap_or(16.0);
        let color = style
            .get("color")
            .and_then(|v| v.to_rgb())
            .unwrap_or((0, 0, 0));
        let edges = self.edges(style, font_size, avail_width, color);
        Metrics {
            font_size,
            font: resolve_font(style),
            color,
            background: self.background(id, style),
            background_gradients: resolve_gradients(style),
            filter: filter(style, font_size),
            snap: snap(style),
            decor: self.decor(id, style, font_size, color),
            sizing: sizing(style, font_size, avail_width, &edges),
            item: item(style, font_size, avail_width),
            placement: placement(style, font_size, avail_width),
            text: text_style(style, font_size),
            grid: grid(style, font_size, avail_width),
            replaced: replaced(style, font_size),
            edges,
        }
    }

    /// Margins, padding, border, outline and corners.
    fn edges(
        &self,
        style: &ComputedStyle,
        font_size: f32,
        avail_width: f32,
        color: (u8, u8, u8),
    ) -> Edges {
        let margin = self.spacing(style, "margin", font_size, avail_width);
        let padding = self.spacing(style, "padding", font_size, avail_width);
        // Borders need per-side width/style/color resolution: `border` is a
        // shorthand (`1px solid #ccc`), not a spacing value.
        let (border, border_colors, border_styles) =
            resolve_border(style, font_size, avail_width, color);
        Edges {
            margin,
            padding,
            border,
            border_colors,
            border_styles,
            // `outline` is painted outside the border box and takes no space,
            // so nothing below subtracts it from the authored size.
            outline: resolve_outline(style, font_size, avail_width, color),
            corners: radius_spec(style, font_size),
            margin_auto_left: is_auto(style.get("margin-left")) || is_auto(style.get("margin")),
            margin_auto_right: is_auto(style.get("margin-right")) || is_auto(style.get("margin")),
        }
    }

    /// The decorations of one box: its backdrop filter, its float, its subgrid,
    /// its list marker and the two pseudo-element colours it paints.
    fn decor(
        &self,
        id: NodeId,
        style: &ComputedStyle,
        font_size: f32,
        color: (u8, u8, u8),
    ) -> Decor {
        Decor {
            backdrop: style_text(style, "backdrop-filter")
                .map(|text| largest_blur(&text, font_size))
                .unwrap_or(0.0),
            float: float_side(style),
            subgrid: style_text(style, "grid-template-columns")
                .map(|text| text.to_ascii_lowercase().contains("subgrid"))
                .unwrap_or(false),
            marker: self.marker(id, style, color),
            first_line: pseudo_colour(style, "__first-line:color"),
            first_letter: pseudo_colour(style, "__first-letter:color"),
            selection_colour: pseudo_colour(style, "__selection:color"),
            selection_background: pseudo_colour(style, "__selection:background-color"),
            modal_backdrop: style
                .get("__backdrop:background-color")
                .and_then(|v| v.to_rgba())
                .map(|(r, g, b, a)| ((r, g, b), a)),
        }
    }

    /// The marker a `<li>` paints before its content: `•` in a `ul`/`menu`,
    /// `n.` in an `ol`, in the `::marker` colour when a rule sets one, or the
    /// item's own colour. `list-style-type: none` paints nothing.
    fn marker(
        &self,
        id: NodeId,
        style: &ComputedStyle,
        color: (u8, u8, u8),
    ) -> Option<(String, (u8, u8, u8))> {
        if self.doc.node(id).tag() != Some("li") {
            return None;
        }
        let list_style = ["list-style-type", "list-style"]
            .iter()
            .filter_map(|name| style_text(style, name))
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase();
        if list_style.contains("none") {
            return None;
        }
        let parent = self.doc.node(id).parent()?;
        let ordered = matches!(self.doc.node(parent).tag(), Some("ol"));
        let siblings = self.doc.node(parent).children();
        let at = siblings.iter().position(|&s| s == id)?;
        let index = siblings[..at]
            .iter()
            .filter(|&&s| self.doc.node(s).tag() == Some("li"))
            .count()
            + 1;
        let text = if ordered {
            format!("{index}.")
        } else {
            "•".to_string()
        };
        Some((text, pseudo_colour(style, "__marker:color").unwrap_or(color)))
    }

    /// The fill this box paints, including the browser's own chrome for a form
    /// control an author left without a background.
    ///
    /// An authored `background-color: transparent` (resolved to no fill) is a
    /// real choice, not a missing one: a transparent button on a dark card must
    /// show the card, not the browser's grey chrome.
    fn background(&self, id: NodeId, style: &ComputedStyle) -> Option<(u8, u8, u8, f32)> {
        let mut background = resolve_background(style);
        let author_background = ["background", "background-color", "background-image"]
            .iter()
            .any(|name| style.get(name).is_some());
        if background.is_none() && !author_background {
            match self.doc.node(id).tag() {
                Some("input") | Some("textarea") | Some("select") => {
                    background = Some((0xF1, 0xF3, 0xF4, 1.0))
                }
                Some("button") => background = Some((0xE8, 0xEA, 0xED, 1.0)),
                _ => {}
            }
        }
        background
    }
}

/// The four bounds, the ratio and the width this box resolves to.
fn sizing(
    style: &ComputedStyle,
    font_size: f32,
    avail_width: f32,
    edges: &Edges,
) -> Sizing {
    // `box-sizing: border-box` measures `width`, `height`, `min-*` and `max-*`
    // from the border box: padding and border come out of the authored size
    // instead of adding to it. Every length below is therefore kept as a
    // content-box length, with the edges subtracted once here.
    let border_box = matches!(
        style.get("box-sizing"),
        Some(Value::Ident(s)) | Some(Value::Raw(s))
            if s.trim() == "border-box"
    );
    let horizontal_edges = edges.padding.horizontal() + edges.border.horizontal();
    let vertical_edges = edges.padding.vertical() + edges.border.vertical();
    let content_size = |value: f32, edges: f32| {
        if border_box {
            (value - edges).max(0.0)
        } else {
            value
        }
    };
    let (min_width, max_width, min_height, max_height) = bounds(style, font_size, avail_width);
    let min_width = content_size(min_width, horizontal_edges);
    let max_width = if max_width.is_finite() {
        content_size(max_width, horizontal_edges)
    } else {
        max_width
    };
    let min_height = content_size(min_height, vertical_edges);
    let max_height = if max_height.is_finite() {
        content_size(max_height, vertical_edges)
    } else {
        max_height
    };

    // Resolve content width.
    let outer = avail_width;
    let used_by_edges =
        edges.margin.horizontal() + edges.padding.horizontal() + edges.border.horizontal();
    let content_width = (outer - used_by_edges).max(0.0);
    let aspect_ratio = aspect_ratio(style);
    let declared_height = style
        .get("height")
        .map(|v| v.to_px(font_size, 0.0))
        .filter(|h| *h > 0.0)
        .map(|h| content_size(h, vertical_edges));
    let declared_width = style
        .get("width")
        .map(|v| v.to_px(font_size, outer))
        .filter(|w| *w > 0.0)
        .map(|w| content_size(w, horizontal_edges));
    // A lone height plus a ratio gives the width.
    let width = declared_width
        .or_else(|| aspect_ratio.zip(declared_height).map(|(ratio, h)| h * ratio))
        .unwrap_or(content_width);
    Sizing {
        min_width,
        max_width,
        min_height,
        max_height,
        aspect_ratio,
        declared_width,
        declared_height,
        width,
    }
}

/// The four authored bounds in px, before `box-sizing` takes the edges out:
/// `(min-width, max-width, min-height, max-height)`.
fn bounds(style: &ComputedStyle, font_size: f32, avail_width: f32) -> (f32, f32, f32, f32) {
    // `min-width`/`max-width` bound the used width, like the height bounds below.
    let min_width = style
        .get("min-width")
        .map(|v| v.to_px(font_size, avail_width))
        .unwrap_or(0.0)
        .max(0.0);
    let max_width = style
        .get("max-width")
        .filter(|v| !matches!(v, Value::Ident(s) if s.trim() == "none"))
        .map(|v| v.to_px(font_size, avail_width))
        .filter(|w| *w > 0.0)
        .unwrap_or(f32::INFINITY);
    // `min-height`/`max-height` bound the used height whatever its source: an
    // authored height, the content's height, or a stretch.
    let min_height = style
        .get("min-height")
        .map(|v| v.to_px(font_size, 0.0))
        .unwrap_or(0.0)
        .max(0.0);
    let max_height = style
        .get("max-height")
        .filter(|v| !matches!(v, Value::Ident(s) if s.trim() == "none"))
        .map(|v| v.to_px(font_size, 0.0))
        .filter(|h| *h > 0.0)
        .unwrap_or(f32::INFINITY);
    (min_width, max_width, min_height, max_height)
}


/// `aspect-ratio`: the ratio is width / height, written `16 / 9`, `16/9` or
/// `1.5`.
fn aspect_ratio(style: &ComputedStyle) -> Option<f32> {
    style
        .get("aspect-ratio")
        .and_then(|v| match v {
            Value::Number(n) => Some(*n),
            Value::Ident(s) | Value::Raw(s) => {
                let mut parts = s.split('/');
                let first = parts.next()?.trim().parse::<f32>().ok()?;
                match parts.next() {
                    Some(second) => {
                        let second = second.trim().parse::<f32>().ok()?;
                        (second > 0.0).then_some(first / second)
                    }
                    None => Some(first),
                }
            }
            _ => None,
        })
        .filter(|ratio| *ratio > 0.0)
}

/// The flex item properties of one box.
fn item(style: &ComputedStyle, font_size: f32, avail_width: f32) -> Item {
    Item {
        grow: css_num(style.get("flex-grow")).unwrap_or(0.0),
        shrink: css_num(style.get("flex-shrink")).unwrap_or(1.0),
        // `None` = auto (content size); `Some(0.0)` is a real basis from
        // `flex: 1`, which must replace the content size before flexing.
        basis: style.get("flex-basis").map(|v| v.to_px(font_size, avail_width)),
        align_self: align_self(style),
    }
}

/// `align-self` overrides the container's `align-items` for this item; any
/// other value (including `auto`) leaves the container's choice in place.
///
/// Both `Ident` and `Raw` are accepted: a value substituted through a custom
/// property comes back as `Raw`, and dropping it would silently ignore the
/// item's alignment.
fn align_self(style: &ComputedStyle) -> Option<u8> {
    match style.get("align-self") {
        Some(Value::Ident(value)) | Some(Value::Raw(value)) => match value.trim() {
            "stretch" => Some(0),
            "flex-start" | "start" => Some(1),
            "center" => Some(2),
            "flex-end" | "end" => Some(3),
            _ => None,
        },
        _ => None,
    }
}

/// A `number`, a `px` length or a bare number as text, as `f32`.
fn css_num(value: Option<&Value>) -> Option<f32> {
    match value {
        Some(Value::Number(n)) => Some(*n),
        Some(Value::Length(n, _)) => Some(*n),
        Some(Value::Raw(s)) => s.trim().parse::<f32>().ok(),
        _ => None,
    }
}

/// Whether a margin says `auto`.
fn is_auto(value: Option<&Value>) -> bool {
    matches!(value, Some(Value::Ident(s)) if s == "auto")
}

/// Position mode, `z-index` and the four offsets.
fn placement(style: &ComputedStyle, font_size: f32, avail_width: f32) -> Placement {
    let position = match style.get("position") {
        Some(Value::Ident(s)) if s == "relative" => 1,
        Some(Value::Ident(s)) if s == "absolute" => 2,
        Some(Value::Ident(s)) if s == "fixed" => 3,
        Some(Value::Ident(s)) if s == "sticky" => 4,
        _ => 0,
    };
    // A percentage `top`/`bottom` is a fraction of the containing block's
    // height, which is not known while the box is built (a height follows its
    // content). Keep those as fractions and resolve them when the parent is
    // placed; `left`/`right` already know their basis, the width.
    let vertical_offset = |name: &str| -> (f32, f32) {
        match style.get(name) {
            Some(Value::Length(n, swiftforge_css::LengthUnit::Percent)) => (f32::NAN, n / 100.0),
            Some(v) => (v.to_px(font_size, avail_width), f32::NAN),
            None => (f32::NAN, f32::NAN),
        }
    };
    let (top, top_pct) = vertical_offset("top");
    let (bottom, bottom_pct) = vertical_offset("bottom");
    Placement {
        position,
        fixed: position == 3,
        z_index: z_index(style),
        top,
        left: style.get("left").map(|v| v.to_px(font_size, avail_width)).unwrap_or(f32::NAN),
        right: style.get("right").map(|v| v.to_px(font_size, avail_width)).unwrap_or(f32::NAN),
        bottom,
        top_pct,
        bottom_pct,
    }
}

/// `z-index` is an integer; `auto` (the default) carries no index.
fn z_index(style: &ComputedStyle) -> Option<i32> {
    match style.get("z-index") {
        Some(Value::Number(n)) => Some(*n as i32),
        Some(Value::Ident(s)) | Some(Value::Raw(s)) => {
            let t = s.trim();
            if t == "auto" { None } else { t.parse::<i32>().ok() }
        }
        _ => None,
    }
}

/// Alignment, line height, decoration, the ellipsis and the text flow.
fn text_style(style: &ComputedStyle, font_size: f32) -> TextStyle {
    TextStyle {
        align: text_align(style),
        line_height: resolve_line_height(style, font_size),
        decoration: text_decoration(style),
        overflow: text_overflow(style),
        flow: text_flow(style, font_size),
    }
}

/// `text-align`: 0=left, 1=center, 2=right.
///
/// `Raw` counts too: a value substituted through a custom property comes back
/// as text, and dropping it would silently left-align the box.
fn text_align(style: &ComputedStyle) -> u8 {
    match style.get("text-align") {
        Some(Value::Ident(s)) | Some(Value::Raw(s)) if s.trim() == "center" => 1,
        Some(Value::Ident(s)) | Some(Value::Raw(s)) if s.trim() == "right" || s.trim() == "end" => 2,
        _ => 0,
    }
}

/// `text-overflow: ellipsis` — `clip` is the default, and any other keyword cuts
/// at the edge like it.
fn text_overflow(style: &ComputedStyle) -> u8 {
    match style.get("text-overflow") {
        Some(Value::Ident(s)) | Some(Value::Raw(s)) if s.contains("ellipsis") => 1,
        _ => 0,
    }
}

/// `text-decoration: underline` (or a shorthand that names it).
fn text_decoration(style: &ComputedStyle) -> bool {
    style
        .get("text-decoration")
        .map(|v| match v {
            Value::Ident(s) | Value::Raw(s) => s.contains("underline"),
            _ => false,
        })
        .unwrap_or(false)
}

/// `object-fit` and `object-position` of a replaced box.
///
/// The picture is fitted when it paints, not when it lays out: its intrinsic
/// size comes from the decoder, which runs before the first frame.
fn replaced(style: &ComputedStyle, font_size: f32) -> Replaced {
    let fit = match style_text(style, "object-fit").as_deref() {
        Some("contain") => 1,
        Some("cover") => 2,
        Some("none") => 3,
        Some("scale-down") => 4,
        _ => 0,
    };
    let tokens: Vec<String> = style_text(style, "object-position")
        .map(|text| text.split_whitespace().map(str::to_string).collect())
        .unwrap_or_default();
    let x = tokens.first().map(String::as_str).unwrap_or("50%");
    let y = tokens.get(1).map(String::as_str).unwrap_or("50%");
    Replaced {
        fit,
        position: (
            axis_position(x, font_size),
            axis_position(y, font_size),
        ),
    }
}

/// One `object-position` token: a keyword, a percentage of the free space, or
/// a length from the box's start edge.
fn axis_position(token: &str, font_size: f32) -> crate::Origin {
    let center = crate::Origin::Fraction(0.5);
    match token.trim() {
        "left" | "top" => crate::Origin::Fraction(0.0),
        "center" => center,
        "right" | "bottom" => crate::Origin::Fraction(1.0),
        text => {
            if let Some(percent) = text.strip_suffix('%') {
                percent
                    .trim()
                    .parse::<f32>()
                    .map(|p| crate::Origin::Fraction(p / 100.0))
                    .unwrap_or(center)
            } else if let Some(px) = text.strip_suffix("px") {
                px.trim()
                    .parse::<f32>()
                    .map(crate::Origin::Px)
                    .unwrap_or(center)
            } else if let Some(em) = text.strip_suffix("em") {
                em.trim()
                    .parse::<f32>()
                    .map(|n| crate::Origin::Px(n * font_size))
                    .unwrap_or(center)
            } else {
                center
            }
        }
    }
}

/// `filter: <function list>`: the blur, and the colour functions that remap
/// every colour the box's own paint uses.
///
/// The list applies left to right in CSS; the paint stores one value per
/// function family, so `brightness()` always runs before `grayscale()`. A
/// function beyond this set (`contrast()`, `hue-rotate()`, …) is left out, so a
/// box that asks for it paints as if it had not written it.
fn filter(style: &ComputedStyle, font_size: f32) -> crate::Filter {
    let Some(text) = style_text(style, "filter") else {
        return crate::Filter::NONE;
    };
    let lower = text.to_ascii_lowercase();
    let mut out = crate::Filter::NONE;
    let mut rest = lower.as_str();
    while let Some(open) = rest.find('(') {
        let name = rest[..open]
            .rsplit(|c: char| c.is_whitespace() || c == ',')
            .next()
            .unwrap_or("");
        let Some(close) = rest[open..].find(')') else {
            break;
        };
        let arg = rest[open + 1..open + close].trim();
        match name {
            "blur" => {
                if let Some(RadiusLength::Px(px)) = radius_length(arg, font_size) {
                    out.blur = out.blur.max(px);
                }
            }
            // Repeated functions compose, as they do in CSS.
            "brightness" => out.brightness *= filter_factor(arg),
            "opacity" => out.opacity *= filter_factor(arg),
            // Two `grayscale()` values cannot make a pixel more grey than either
            // alone, so the largest wins.
            "grayscale" => out.grayscale = out.grayscale.max(filter_factor(arg).clamp(0.0, 1.0)),
            _ => {}
        }
        rest = &rest[open + close + 1..];
    }
    out.blur = out.blur.max(0.0);
    out
}

/// The largest `blur(<length>)` in a filter list or a `backdrop-filter`.
fn largest_blur(text: &str, font_size: f32) -> f32 {
    let lower = text.to_ascii_lowercase();
    let mut largest: f32 = 0.0;
    let mut rest = lower.as_str();
    while let Some(at) = rest.find("blur(") {
        let after = &rest[at + 5..];
        let Some(end) = after.find(')') else {
            break;
        };
        if let Some(RadiusLength::Px(px)) = radius_length(after[..end].trim(), font_size) {
            largest = largest.max(px);
        }
        rest = &after[end + 1..];
    }
    largest.max(0.0)
}

/// One pseudo-element colour stored by the cascade under `key`.
fn pseudo_colour(style: &ComputedStyle, key: &str) -> Option<(u8, u8, u8)> {
    style.get(key).and_then(|v| v.to_rgb())
}

/// `float`, mapped to the side the box takes: 1 = left, 2 = right.
fn float_side(style: &ComputedStyle) -> u8 {
    match style_text(style, "float").map(|t| t.trim().to_ascii_lowercase()) {
        Some(side) if side == "left" || side == "inline-start" => 1,
        Some(side) if side == "right" || side == "inline-end" => 2,
        _ => 0,
    }
}

/// A `brightness()`/`opacity()`/`grayscale()` argument: a number, or a
/// percentage where 100% is 1.
fn filter_factor(arg: &str) -> f32 {
    if let Some(percent) = arg.strip_suffix('%') {
        return percent.trim().parse::<f32>().map(|n| n / 100.0).unwrap_or(1.0);
    }
    arg.parse::<f32>().unwrap_or(1.0)
}

/// `scroll-snap-type` on a container and `scroll-snap-align` on an item.
fn snap(style: &ComputedStyle) -> Snap {
    let mut snap = Snap {
        axis: 0,
        mandatory: false,
        align: 0,
    };
    if let Some(text) = style_text(style, "scroll-snap-type") {
        for token in text.split_whitespace() {
            match token.to_ascii_lowercase().as_str() {
                "x" | "inline" => snap.axis |= 1,
                "y" | "block" => snap.axis |= 2,
                "both" => snap.axis |= 3,
                "mandatory" => snap.mandatory = true,
                // `proximity`, and `none` which leaves the axis at 0.
                _ => {}
            }
        }
    }
    if let Some(text) = style_text(style, "scroll-snap-align") {
        // The first token names the block/inline axis rule; both axes take it.
        let first = text.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
        snap.align = match first.as_str() {
            "start" => 1,
            "center" => 2,
            "end" => 3,
            other if other.ends_with("start") => 1,
            other if other.ends_with("end") => 3,
            _ => 0,
        };
    }
    snap
}

/// The four corner radii an author asks for, before the box's size is known.
///
/// `border-radius` takes one to four values, and an optional `/` splits the
/// horizontal radii from the vertical ones (`10px / 20px` makes an ellipse).
/// A longhand overrides the shorthand for its own corner, as the cascade says.
fn radius_spec(style: &ComputedStyle, font_size: f32) -> RadiusSpec {
    let shorthand = style_text(style, "border-radius").unwrap_or_default();
    let (horizontal, vertical) = match shorthand.split_once('/') {
        Some((h, v)) => (h.trim(), Some(v.trim())),
        None => (shorthand.trim(), None),
    };
    let h = expand_radius_group(horizontal, font_size);
    let v = match vertical {
        Some(text) => expand_radius_group(text, font_size),
        // One group of values means circular corners: the same radii on both axes.
        None => h,
    };
    let mut corners = [(h[0], v[0]), (h[1], v[1]), (h[2], v[2]), (h[3], v[3])];
    let names = [
        "border-top-left-radius",
        "border-top-right-radius",
        "border-bottom-right-radius",
        "border-bottom-left-radius",
    ];
    for (slot, name) in corners.iter_mut().zip(names) {
        let Some(text) = style_text(style, name) else {
            continue;
        };
        let mut parts = text.split_whitespace();
        let Some(x) = parts.next().and_then(|t| radius_length(t, font_size)) else {
            continue;
        };
        // `border-top-left-radius: 10px` rounds both axes; `10px 20px` is the
        // elliptical form.
        let y = parts
            .next()
            .and_then(|t| radius_length(t, font_size))
            .unwrap_or(x);
        *slot = (x, y);
    }
    RadiusSpec {
        tl: corners[0],
        tr: corners[1],
        br: corners[2],
        bl: corners[3],
    }
}

/// Expand one group of one to four radii over the four corners, as CSS does:
/// the missing corners copy the ones that are present.
fn expand_radius_group(text: &str, font_size: f32) -> [RadiusLength; 4] {
    let values: Vec<RadiusLength> = text
        .split_whitespace()
        .filter_map(|token| radius_length(token, font_size))
        .collect();
    let at = |i: usize| values.get(i).copied().unwrap_or(RadiusLength::Px(0.0));
    match values.len() {
        0 => [RadiusLength::Px(0.0); 4],
        1 => [at(0); 4],
        2 => [at(0), at(1), at(0), at(1)],
        3 => [at(0), at(1), at(2), at(1)],
        _ => [at(0), at(1), at(2), at(3)],
    }
}

/// One radius token: a length, a percentage of the box's own axis, or zero.
fn radius_length(token: &str, font_size: f32) -> Option<RadiusLength> {
    let token = token.trim();
    if let Some(fraction) = token.strip_suffix('%') {
        return fraction
            .trim()
            .parse::<f32>()
            .ok()
            .map(|percent| RadiusLength::Percent(percent / 100.0));
    }
    let split = token
        .find(|c: char| c.is_ascii_alphabetic())
        .unwrap_or(token.len());
    let number = token[..split].parse::<f32>().ok()?;
    let px = match &token[split..] {
        "" if number == 0.0 => 0.0,
        "" => return None,
        "px" => number,
        "em" => number * font_size,
        "pt" => number * 96.0 / 72.0,
        _ => return None,
    };
    Some(RadiusLength::Px(px))
}

/// A property as text, whether the cache kept it typed or raw. A value that
/// came through a custom property is `Raw`, and dropping it would silently
/// ignore the author's choice.
fn style_text(style: &ComputedStyle, name: &str) -> Option<String> {
    use swiftforge_css::{LengthUnit, Value};
    match style.get(name)? {
        Value::Ident(text) | Value::Raw(text) => Some(text.trim().to_string()),
        // A one-value length stays typed in the cache; give it back its unit so
        // the callers that parse text (`border-radius`) see what the author wrote.
        Value::Length(n, unit) => {
            let suffix = match unit {
                LengthUnit::Px => "px",
                LengthUnit::Em => "em",
                LengthUnit::Rem => "rem",
                LengthUnit::Percent => "%",
            };
            Some(format!("{n}{suffix}"))
        }
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// The grid tracks, the gap and this item's span.
fn grid(style: &ComputedStyle, font_size: f32, avail_width: f32) -> Grid {
    Grid {
        columns: parse_grid_columns(style.get("grid-template-columns")),
        span: parse_grid_span(style.get("grid-column")),
        col_gap: style
            .get("column-gap")
            .or_else(|| style.get("gap"))
            .map(|v| v.to_px(font_size, avail_width))
            .unwrap_or(0.0),
        row_gap: style
            .get("row-gap")
            .or_else(|| style.get("gap"))
            .map(|v| v.to_px(font_size, avail_width))
            .unwrap_or(0.0),
    }
}
