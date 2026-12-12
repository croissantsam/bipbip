//! Layout boxes and their geometry.

use swiftforge_dom::NodeId;

use crate::geometry::{Corners, Rect};

/// The kind of a layout box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxKind {
    /// A block-level box (div, p, etc.).
    Block,
    /// An inline box (span, etc.).
    Inline,
    /// A run of text within an inline box.
    Text,
    /// A flex container (row or column).
    Flex,
    /// A grid container.
    Grid,
    /// A `display: table` box: its children are rows, whose children are cells.
    Table,
    /// A `display: table-row` box. Transparent: only its cells paint.
    TableRow,
    /// An image element.
    Image,
    /// A `<canvas>`: a replaced box whose pixels come from its 2D context.
    Canvas,
    /// A `<video>`: a replaced box whose pixels are the decoded picture the
    /// element's playhead is on.
    Video,
    /// An `<iframe>`: a nested document painted into the box.
    Frame,
}

/// A box in the browser's top layer (a modal `<dialog>` or an open popover): it
/// paints above the whole page, and its `::backdrop` fills `backdrop` before it
/// does. A zero `opacity` means the box has no backdrop.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TopLayer {
    /// The rectangle the `::backdrop` covers, in viewport coordinates.
    pub backdrop: Rect,
    pub colour: (u8, u8, u8),
    pub opacity: f32,
}

/// One `box-shadow` layer, in the box's own coordinate space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shadow {
    /// How far the shadow's silhouette is moved, in px.
    pub dx: f32,
    pub dy: f32,
    /// Width of the soft edge, in px; 0 = a hard silhouette.
    pub blur: f32,
    /// How much the silhouette grows before it is offset (negative shrinks it).
    pub spread: f32,
    /// Paint color, with its source alpha (`currentColor` when the layer names
    /// no color).
    pub color: (u8, u8, u8, f32),
    /// `inset`: the shadow is cast inwards from the padding box instead of
    /// outwards from the border box.
    pub inset: bool,
}

/// One grid track before it is resolved against the container: its minimum, a
/// fixed size, or a share of the free space (`fr`). A plain `100px` track is a
/// fixed size that is also its minimum; `1fr` is a flex share with no minimum;
/// `auto` is neither; `minmax(80px, 1fr)` is a minimum plus a flex share.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GridTrack {
    /// The track's minimum size in px.
    pub min: f32,
    /// A fixed size in px, already resolved against the container width. 0 when
    /// the track has no fixed size.
    pub fixed: f32,
    /// The `fr` weight. 0 when the track has no flex share.
    pub flex: f32,
}

impl GridTrack {
    /// A track with no authored size: it shares the free space, as `auto` does.
    pub fn auto() -> Self {
        GridTrack { min: 0.0, fixed: 0.0, flex: 0.0 }
    }
}

/// One axis of `transform-origin`: a fraction of the box's border box, or an
/// offset in px from its start edge. `50%` is a fraction, `2px` an offset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Origin {
    Fraction(f32),
    Px(f32),
}

impl Origin {
    /// The offset from the border box's start edge, given its size on this axis.
    pub fn resolve(self, size: f32) -> f32 {
        match self {
            Origin::Fraction(fraction) => fraction * size,
            Origin::Px(px) => px,
        }
    }
}

/// A layout box. Distinct from the DOM node; references it by id.
#[derive(Debug, Clone)]
pub struct LayoutBox {
    pub node: NodeId,
    pub kind: BoxKind,
    /// Content-box rectangle in absolute coordinates.
    pub rect: Rect,
    /// Resolved margins/padding/border widths (content-box model).
    pub margin: Spacing,
    pub padding: Spacing,
    pub border: Spacing,
    pub font_size: f32,
    /// The face this box's text is set in (family, weight, slope), resolved from
    /// the cascade and carried to the display list unchanged. Runs that carry
    /// their own face override it; this is the block's own.
    pub font: swiftforge_text::FontSpec,
    pub color: (u8, u8, u8),
    /// Styled stretches of `text`, in order, covering it completely. Empty when
    /// the whole text is drawn in this box's face and colour.
    pub runs: Vec<TextRunSpec>,
    pub background: Option<(u8, u8, u8, f32)>,
    /// `background-image` gradient layers, topmost first.
    pub background_gradients: Vec<swiftforge_css::Gradient>,
    /// The largest corner radius (px), kept for the one-number users: an
    /// `overflow` clip and the dash pattern of a border.
    pub border_radius: f32,
    /// The four corner radii, resolved against the final border box. Background
    /// and border paint read these; a mixed or elliptical radius has no single
    /// number to fall back on.
    pub border_corners: Corners,
    /// Resolved border color per side — top, right, bottom, left — as RGB plus
    /// source alpha; `None` for a side that does not paint.
    pub border_colors: [Option<(u8, u8, u8, f32)>; 4],
    /// Line style per side — top, right, bottom, left: 0 solid (and every style
    /// we paint as a line), 1 dashed, 2 dotted. Each side cuts its own dashes, so
    /// a box can mix them.
    pub border_styles: [u8; 4],
    /// `outline` width (px), painted just outside the border box. An outline
    /// takes no space: it never changes this box's size or its siblings' place.
    pub outline_width: f32,
    /// `outline-offset` (px): how far outside the border box the ring starts, so
    /// the gap between the border and the outline is this wide. Negative pulls
    /// the ring inside the border box, over the border. Not part of the `outline`
    /// shorthand, and, like the ring itself, no part of layout.
    pub outline_offset: f32,
    /// `outline` color (RGB plus source alpha); `None` when no outline paints.
    pub outline_color: Option<(u8, u8, u8, f32)>,
    /// `outline` line style, as in `border_styles`.
    pub outline_style: u8,
    /// `box-shadow` layers, first listed (painted on top) first.
    pub shadows: Vec<Shadow>,
    /// For flex containers: true = column direction.
    pub flex_column: bool,
    /// For flex containers: wrap onto multiple lines.
    pub flex_wrap: bool,
    /// For flex containers: 0=start 1=center 2=end 3=space-between 4=space-around 5=space-evenly.
    pub justify_content: u8,
    /// For flex containers: 0=stretch 1=start 2=center 3=end.
    pub align_items: u8,
    /// For wrapping flex containers: how the lines share the cross axis.
    /// 0=stretch/start 1=center 2=end 3=space-between 4=space-around 5=space-evenly.
    pub align_content: u8,
    /// For a flex item: its own cross-axis alignment, overriding the container's
    /// `align-items`. `None` is `align-self: auto`.
    /// 0=stretch 1=start 2=center 3=end.
    pub align_self: Option<u8>,
    /// `min-width` in px: the box never gets narrower than this.
    pub min_width: f32,
    /// `max-width` in px: never wider; `f32::INFINITY` when unset.
    pub max_width: f32,
    /// `min-height` in px: the box never gets shorter than this.
    pub min_height: f32,
    /// `max-height` in px: never taller; `f32::INFINITY` when unset.
    pub max_height: f32,
    /// Gap between flex children (px).
    pub gap: f32,
    /// Gap between flex lines on the cross axis (px): `row-gap` for a row
    /// container, `column-gap` for a column one.
    pub cross_gap: f32,
    /// flex-grow (default 0): share of positive free space.
    pub flex_grow: f32,
    /// flex-shrink (default 1): share of negative free space (overflow).
    pub flex_shrink: f32,
    /// flex-basis main size in px; 0 = auto (use content size).
    pub flex_basis: Option<f32>,
    /// Text alignment: 0=left,1=center,2=right.
    pub text_align: u8,
    /// Line height in px; 0 = default (1.2em).
    pub line_height: f32,
    /// margin-left: auto
    pub margin_auto_left: bool,
    /// margin-right: auto
    pub margin_auto_right: bool,
    /// underline text
    pub text_decoration: bool,
    /// `letter-spacing` in px: added between the characters of this box's text.
    pub letter_spacing: f32,
    /// `word-spacing` in px: added at every word gap of this box's text.
    pub word_spacing: f32,
    /// For grid containers: number of columns.
    pub grid_columns: u32,
    /// For grid items: how many column tracks this item spans (`grid-column`).
    pub grid_span: u32,
    /// `grid-template-columns` track specs, resolved to px / `fr` weights.
    /// Empty = use grid_columns auto tracks.
    pub grid_tracks: Vec<GridTrack>,
    /// `grid-template-rows` track specs. Empty = every row sizes to its content.
    pub grid_row_tracks: Vec<GridTrack>,
    /// `grid-template-areas` as a row-major matrix of area names; `.` is an
    /// empty cell. Empty when the container declares no areas.
    pub grid_areas: Vec<Vec<String>>,
    /// For grid items: the `grid-area` name, or empty when it names none.
    pub grid_area: String,
    /// For grid containers: column gap px.
    pub grid_col_gap: f32,
    /// For grid containers: row gap px.
    pub grid_row_gap: f32,
    /// For image elements: source URL.
    pub image_src: String,
    /// `object-fit` of a replaced box: 0 fill, 1 contain, 2 cover, 3 none,
    /// 4 scale-down. The size inside the content box is decided when the box
    /// paints, because the picture's own size is only known after decoding.
    pub object_fit: u8,
    /// `object-position` on each axis, as a fraction of the free space or a px
    /// offset from the box's start edge. Defaults to 50% 50%.
    pub object_position: (Origin, Origin),
    /// For `<iframe>` elements: the `src` as written (empty when absent).
    pub frame_src: String,
    /// Position mode: 0=static,1=relative,2=absolute,3=fixed,4=sticky.
    pub position: u8,
    /// `z-index` when authored as an integer; `None` is `auto`.
    pub z_index: Option<i32>,
    /// Whether this box paints as one atomic stacking context: a positioned box
    /// with a `z-index`, `opacity` below 1, or a non-identity `transform`.
    pub stacking_context: bool,
    /// `position: fixed`: the box is anchored to the viewport, not the document.
    pub fixed: bool,
    /// `text-overflow`: 0 = clip (cut at the line edge), 1 = ellipsis.
    pub text_overflow: u8,
    /// Offsets for positioned elements (NaN = auto).
    pub off_top: f32,
    /// `top`, when written as a percentage: a fraction (0.5 = 50%) of the
    /// containing block's height, kept until that height is known. `NaN` when
    /// the offset is not a percentage.
    pub off_top_pct: f32,
    pub off_left: f32,
    pub off_right: f32,
    pub off_bottom: f32,
    /// `bottom` as a percentage, as in [`LayoutBox::off_top_pct`].
    pub off_bottom_pct: f32,
    /// Text content for text boxes (already line-broken if wrapped).
    pub text: String,
    /// Line boxes: (y_offset_from_rect_top, width) for text boxes.
    pub lines: Vec<LineBox>,
    pub children: Vec<LayoutBox>,
    /// visibility:hidden — skip painting this box (children may override).
    pub hidden: bool,
    /// transform: translate/scale offsets (px) and scale factors.
    pub tx: f32,
    pub ty: f32,
    /// `translate` percentages, kept as fractions of the box's own border box:
    /// the size is not known when the style is read, so `translate(-50%, -50%)`
    /// waits for layout (see `position_children`).
    pub tx_pct: f32,
    pub ty_pct: f32,
    pub sx: f32,
    pub sy: f32,
    /// `transform: rotate()` in radians, clockwise — the direction a positive
    /// CSS angle turns. The box keeps its layout rect and its flow slot; the
    /// turn is applied when it paints.
    pub rotate: f32,
    /// `transform-origin` on each axis, relative to the box's border box.
    pub rotate_origin: (Origin, Origin),
    /// opacity (0..1), 1 = opaque.
    pub opacity: f32,
    /// `filter`: the blur and the colour functions the box's own paint takes.
    pub filter: Filter,
    /// `scroll-snap-type`: 0 = none, 1 = x, 2 = y, 3 = both. A non-zero axis
    /// makes this scroll container stop on its children's snap points.
    pub snap_axis: u8,
    /// `scroll-snap-type` strictness: true = `mandatory` (always snap), false =
    /// `proximity` (snap only when the offset is near a point).
    pub snap_mandatory: bool,
    /// `scroll-snap-align` of this box inside its scroll container: 0 = none,
    /// 1 = start, 2 = center, 3 = end.
    pub snap_align: u8,
    /// `backdrop-filter: blur(<n>px)`: the pixels already painted under this
    /// box soften over this distance before the box paints itself; 0 = none.
    pub backdrop: f32,
    /// `float`: 0 = none, 1 = left, 2 = right.
    pub float: u8,
    /// `grid-template-columns: subgrid`: this grid takes its parent's column
    /// tracks instead of making its own.
    pub grid_subgrid: bool,
    /// The list marker this box paints before its content (`::marker`): the
    /// text (a bullet, or `n.`) and its colour. `None` = no marker.
    pub marker: Option<(String, (u8, u8, u8))>,
    /// `::first-line` colour: the box's first line of text takes it.
    pub first_line: Option<(u8, u8, u8)>,
    /// `::first-letter` colour: the first letter of the first line takes it.
    pub first_letter: Option<(u8, u8, u8)>,
    /// `::selection` text colour: the glyphs of a selected range take it.
    pub selection_colour: Option<(u8, u8, u8)>,
    /// `::selection` background colour: the band a selected range paints.
    pub selection_background: Option<(u8, u8, u8)>,
    /// The byte range of this text box's own `text` the user selected. The page
    /// sets it on the copy the display list is built from; `None` = nothing
    /// selected here.
    pub selection_range: Option<(usize, usize)>,
    /// `::backdrop` of a modal dialog: its `background-color` as RGB plus alpha.
    /// `None` when the rule sets none; the page then uses the UA's dim.
    pub backdrop_colour: Option<((u8, u8, u8), f32)>,
    /// Set on the page's copy of the tree when this box is a modal dialog: it
    /// paints in the top layer, over everything (see [`TopLayer`]).
    pub top_layer: Option<TopLayer>,
    /// `overflow`: 0 = visible, 1 = hidden (paint is clipped to the padding box).
    pub overflow: u8,
    /// `column-count` this box asked for, or the count `column-width` implies;
    /// 0 or 1 means one column. The fragmentation itself runs after the box's
    /// children are positioned (`tree/columns.rs`), because a column's place
    /// depends on the box's final content origin.
    pub columns: u8,
    /// `column-gap` between the columns, in px, resolved from the cascade when
    /// the style was read (1 em when unset).
    pub column_gap: f32,
}

impl LayoutBox {
    /// An empty box for `node`: no size, no text, no paint. Every box starts
    /// here, and `tree::builder` then applies what the style says.
    pub(crate) fn blank(node: NodeId) -> LayoutBox {
        LayoutBox {
            node,
            kind: BoxKind::Block,
            rect: Rect::new(0.0, 0.0, 0.0, 0.0),
            margin: Spacing::all(0.0),
            padding: Spacing::all(0.0),
            border: Spacing::all(0.0),
            font_size: 0.0,
            font: swiftforge_text::FontSpec::default(),
            color: (0, 0, 0),
            runs: Vec::new(),
            background: None,
            background_gradients: Vec::new(),
            border_radius: 0.0,
            border_corners: Corners::default(),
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
            line_height: 0.0,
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
            object_position: (Origin::Fraction(0.5), Origin::Fraction(0.5)),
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
            text: String::new(),
            lines: Vec::new(),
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
            filter: Filter::NONE,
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
}

/// The colour functions of one box's `filter`, applied to the paint the box
/// itself emits: its background, gradient stops, shadows, border, outline and
/// text. The functions are per-pixel colour maps, so remapping each painted
/// colour gives the same pixels as filtering the box's flattened subtree would
/// for `brightness()`, `grayscale()` and `opacity()`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Filter {
    /// `blur(<n>px)`: each edge of the box's own shapes ramps over this
    /// distance instead of stepping; 0 = sharp.
    pub blur: f32,
    /// `brightness(<n>)`: every colour channel is multiplied by this; 1 keeps
    /// the authored colour.
    pub brightness: f32,
    /// `grayscale(<n>)`: 0 = the authored colour, 1 = fully grey.
    pub grayscale: f32,
    /// `opacity(<n>)`: the box's own paint is drawn at this alpha; 1 = opaque.
    pub opacity: f32,
}

impl Default for Filter {
    fn default() -> Self {
        Filter::NONE
    }
}

impl Filter {
    /// No filter at all: the value every box starts with.
    pub const NONE: Filter = Filter {
        blur: 0.0,
        brightness: 1.0,
        grayscale: 0.0,
        opacity: 1.0,
    };

    /// Whether the filter leaves every painted pixel as authored.
    pub fn is_none(&self) -> bool {
        self.blur <= 0.0 && !self.recolours() && self.opacity >= 1.0
    }

    /// Whether some function remaps a colour, so a painter may skip the work.
    pub fn recolours(&self) -> bool {
        self.brightness != 1.0 || self.grayscale > 0.0
    }

    /// The colour one painted shape takes: `brightness()` scales each channel,
    /// then `grayscale()` mixes it towards its luminance.
    pub fn colour(&self, (r, g, b): (u8, u8, u8)) -> (u8, u8, u8) {
        let [r, g, b] = self.colour_f([r as f32, g as f32, b as f32]);
        (
            r.round().clamp(0.0, 255.0) as u8,
            g.round().clamp(0.0, 255.0) as u8,
            b.round().clamp(0.0, 255.0) as u8,
        )
    }

    /// The same remap on a floating-point colour (a gradient stop).
    pub fn colour_f(&self, c: [f32; 3]) -> [f32; 3] {
        if !self.recolours() {
            return c;
        }
        let scale = |v: f32| (v * self.brightness).clamp(0.0, 255.0);
        let (r, g, b) = (scale(c[0]), scale(c[1]), scale(c[2]));
        if self.grayscale <= 0.0 {
            return [r, g, b];
        }
        // Rec. 709 luminance, the weights CSS's `grayscale()` filter uses.
        let grey = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let mix = |v: f32| v + (grey - v) * self.grayscale;
        [mix(r), mix(g), mix(b)]
    }

    /// The alpha one painted shape is drawn at.
    pub fn alpha(&self, alpha: f32) -> f32 {
        (alpha * self.opacity).clamp(0.0, 1.0)
    }
}

/// One styled stretch of a text box's text: a byte range, and the face and
/// colour it is drawn with. A paragraph folds its inline children into one
/// string, so this is what keeps a bold `<span>` bold and a red one red.
#[derive(Debug, Clone, PartialEq)]
pub struct TextRunSpec {
    pub start: usize,
    pub end: usize,
    pub font: swiftforge_text::FontSpec,
    pub color: (u8, u8, u8),
    pub font_size: f32,
    /// `letter-spacing` of this stretch (px), so a span can add its own tracking.
    pub letter_spacing: f32,
    /// `word-spacing` of this stretch (px).
    pub word_spacing: f32,
}

/// A stretch of one painted line. Lines are split at run boundaries, so every
/// piece is drawn in a single face and colour.
#[derive(Debug, Clone, PartialEq)]
pub struct TextPiece {
    /// Byte range inside the owning box's `text`.
    pub start: usize,
    pub end: usize,
    /// Left edge relative to the line's left edge.
    pub x: f32,
    /// Advance of this piece, tracking and word spacing included.
    pub width: f32,
    pub font: swiftforge_text::FontSpec,
    pub color: (u8, u8, u8),
    pub font_size: f32,
    /// `letter-spacing` (px) this piece is set with.
    pub letter_spacing: f32,
    /// `word-spacing` (px) this piece is set with.
    pub word_spacing: f32,
}

/// A single line of text within a text box.
#[derive(Debug, Clone, PartialEq)]
pub struct LineBox {
    /// Top edge, relative to the text box, so lines stack by their own heights.
    pub y: f32,
    /// The line's own height: `line-height` (or 1.2 em), grown when a run is
    /// taller than that so two lines can never overlap.
    pub height: f32,
    pub width: f32,
    /// Offset from the line's top to the baseline: half-leading, then the
    /// ascent, as CSS's line box model puts it.
    pub baseline: f32,
    /// Byte range of this line's text inside the owning box's `text`.
    /// Painting the whole box text once per line would repeat every wrapped
    /// line (and every folded inline fragment) on top of each other.
    pub start: usize,
    pub end: usize,
    /// Ascent of the shaped line, so the baseline sits where the font puts it
    /// rather than at a fixed fraction of the font size.
    pub ascent: f32,
    /// The line split at run boundaries, in paint order. Empty for a line drawn
    /// in the box's own face (the single-run case, and generated content).
    pub pieces: Vec<TextPiece>,
    /// `text-overflow: ellipsis` truncated this line: `…` paints after the kept
    /// text, at `ellipsis_x`, instead of the source text that does not fit.
    pub ellipsis: bool,
    /// Where the `…` starts, relative to the line's left edge.
    pub ellipsis_x: f32,
    /// Width of the `…` the line reserves, so the line stays inside its box.
    pub ellipsis_width: f32,
}

/// Edge spacing (top/right/bottom/left) in pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Spacing {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl Spacing {
    pub fn all(v: f32) -> Self {
        Spacing {
            top: v,
            right: v,
            bottom: v,
            left: v,
        }
    }

    pub fn horizontal(&self) -> f32 {
        self.left + self.right
    }

    pub fn vertical(&self) -> f32 {
        self.top + self.bottom
    }
}

impl LayoutBox {
    /// Whether this box asks for a scroll container: `overflow: auto` (2) or
    /// `overflow: scroll` (3).
    pub fn is_scroll_container(&self) -> bool {
        self.overflow == 2 || self.overflow == 3
    }

    /// How far this box's content reaches past its own padding box, as
    /// `(x, y)`: the scrollable extent it would need if it were scrolled. A box
    /// with nothing overflowing gives `(0, 0)`.
    ///
    /// Measured from the children's border boxes, which already carry absolute
    /// coordinates, so an out-of-flow child counts as well: what a user can
    /// scroll to is every painted descendant, not only the in-flow ones.
    pub fn scroll_extent(&self) -> (f32, f32) {
        let pb = self.padding_rect();
        let mut right = pb.x + pb.width;
        let mut bottom = pb.y + pb.height;
        fn walk(b: &LayoutBox, right: &mut f32, bottom: &mut f32) {
            let br = b.border_rect();
            *right = right.max(br.x + br.width);
            *bottom = bottom.max(br.y + br.height);
            for child in &b.children {
                walk(child, right, bottom);
            }
        }
        for child in &self.children {
            walk(child, &mut right, &mut bottom);
        }
        ((right - (pb.x + pb.width)).max(0.0), (bottom - (pb.y + pb.height)).max(0.0))
    }

    /// The border-box rectangle (content rect expanded by padding + border).
    /// The padding box: the border box inset by the borders. This is what
    /// `overflow: hidden` clips to.
    pub fn padding_rect(&self) -> Rect {
        let br = self.border_rect();
        Rect {
            x: br.x + self.border.left,
            y: br.y + self.border.top,
            width: (br.width - self.border.horizontal()).max(0.0),
            height: (br.height - self.border.vertical()).max(0.0),
        }
    }

    pub fn border_rect(&self) -> Rect {
        Rect {
            x: self.rect.x - self.padding.left - self.border.left,
            y: self.rect.y - self.padding.top - self.border.top,
            width: self.rect.width + self.padding.horizontal() + self.border.horizontal(),
            height: self.rect.height + self.padding.vertical() + self.border.vertical(),
        }
    }
}