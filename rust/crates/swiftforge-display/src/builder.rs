//! Build a flat display list by walking the layout tree in paint order.

use std::collections::HashMap;

use swiftforge_layout::{BoxKind, LayoutBox};

/// A rectangle in device-independent pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// A paint operation.
#[derive(Debug, Clone, PartialEq)]
pub enum Paint {
    /// Fill a rectangle with an RGB color.
    FillRect {
        rect: Rect,
        color: (u8, u8, u8),
        border_radius: f32,
        opacity: f32,
    },
    /// Paint a `background-image` gradient layer over the box's background.
    Gradient {
        rect: Rect,
        gradient: swiftforge_css::Gradient,
        border_radius: f32,
        opacity: f32,
    },
    /// Paint one `box-shadow` layer: the box's silhouette, grown by `spread`,
    /// moved by `(dx, dy)` and softened over `blur` pixels.
    ///
    /// `inset` casts it inwards from `rect` (the padding box) instead of outwards
    /// from the border box.
    BoxShadow {
        rect: Rect,
        border_radius: f32,
        dx: f32,
        dy: f32,
        blur: f32,
        spread: f32,
        color: (u8, u8, u8),
        opacity: f32,
        inset: bool,
    },
    /// Draw a border ring around the box's border rect.
    ///
    /// `colors` and `styles` are one entry per side — top, right, bottom, left —
    /// with the color's source alpha; `opacity` is the box's own. A style is
    /// 0 = solid, 1 = dashed, 2 = dotted: each side is masked into dashes or dots
    /// of a length derived from its own width.
    BorderRect {
        rect: Rect,
        colors: [(u8, u8, u8, f32); 4],
        border_radius: f32,
        top: f32,
        right: f32,
        bottom: f32,
        left: f32,
        opacity: f32,
        styles: [u8; 4],
    },
    /// Draw an RGBA image scaled into rect.
    Image {
        rect: Rect,
        pixels: Vec<u8>,
        img_width: u32,
        img_height: u32,
    },
    /// Draw a run of text at a baseline position.
    TextRun {
        x: f32,
        baseline_y: f32,
        font_size: f32,
        /// The face this run is drawn with; the shell shapes with the same one.
        font: swiftforge_text::FontSpec,
        color: (u8, u8, u8),
        text: String,
        /// `letter-spacing` in px, added after every glyph. The layout already
        /// accounted for it in the line's advance; a host that shapes the text
        /// itself must apply it too, or glyphs overlap.
        letter_spacing: f32,
        /// `word-spacing` in px, added at every word gap.
        word_spacing: f32,
    },
}

/// A paint clip: a rect, optionally rounded (a `border-radius` on the box that
/// declared `overflow: hidden`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clip {
    pub rect: Rect,
    /// Corner radius in px; 0 = square corners.
    pub radius: f32,
}

impl Clip {
    /// The same clip moved vertically.
    fn shifted(self, dy: f32) -> Clip {
        Clip {
            rect: Rect {
                y: self.rect.y + dy,
                ..self.rect
            },
            ..self
        }
    }
}

/// A box turned about a point: `transform: rotate()` kept for paint time. The
/// box keeps its layout rect and its flow slot; only its pixels turn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rot {
    /// Radians, clockwise — the direction a positive CSS angle turns.
    pub angle: f32,
    /// The `transform-origin` point, in the list's own (CSS px) coordinates.
    pub cx: f32,
    pub cy: f32,
}

/// A display item: a node id (for hit testing / debugging) plus a paint op.
#[derive(Debug, Clone, PartialEq)]
pub struct DisplayItem {
    pub node: u32,
    pub paint: Paint,
    /// The area this op is clipped to (`overflow: hidden` on an ancestor, or on
    /// this box for its own content); `None` = unclipped.
    pub clip: Option<Clip>,
}

/// A `position: sticky` box in the list: the items it painted, and what makes it
/// stick.
#[derive(Debug, Clone)]
struct StickyRange {
    start: usize,
    end: usize,
    /// Where the box sits in the document, before any scroll.
    natural_top: f32,
    height: f32,
    /// Its `top` inset: how far below the viewport's top it sticks.
    offset: f32,
    /// The furthest it can be pushed before its containing block pulls it away.
    limit: f32,
    /// The push currently applied, so a scroll only moves it by the change.
    shift: f32,
}

/// An ordered display list.
#[derive(Debug, Clone, Default)]
pub struct DisplayList {
    pub items: Vec<DisplayItem>,
    /// Sticky boxes, whose items follow the scroll instead of moving with it.
    stickies: Vec<StickyRange>,
    /// The scroll offset the list has been translated for (0 = document top).
    scroll: f32,
    /// Whether some paint op is a `position: sticky` box, which follows the
    /// viewport instead of moving with the document. Such a frame cannot be
    /// reused by shifting its pixels.
    sticky_paint: bool,
    /// Item ranges painted by a `position: fixed` box (and the subtree it
    /// carries): they already sit in viewport coordinates, so a scroll must not
    /// translate them, and a frame with one cannot be recycled by a pixel copy.
    fixed_ranges: Vec<(usize, usize)>,
    /// Whether any op came from a fixed box.
    fixed_paint: bool,
    /// Turned boxes: the item range a rotated box and its subtree emitted, and
    /// the turn itself. The angle is not baked into the ops, so the rasterizer
    /// can rotate the whole silhouette of a box — fills, border, shadow, text —
    /// instead of each op guessing at a shape it cannot draw.
    rotations: Vec<(usize, usize, Rot)>,
}

/// The rendered pixels of a nested document (`<iframe>`), painted into the
/// frame's box at the position the frame occupies in paint order.
#[derive(Debug, Clone, PartialEq)]
pub struct FramePaint {
    /// RGBA8, row-major, `width * height * 4` bytes.
    pub pixels: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl DisplayList {
    /// A list made item by item, with no sticky boxes: for embedders and tests
    /// that build a list by hand.
    pub fn from_items(items: Vec<DisplayItem>) -> DisplayList {
        DisplayList {
            items,
            ..DisplayList::default()
        }
    }

    /// The turn item `index` is painted with, when it belongs to a rotated box.
    pub fn rotation_at(&self, index: usize) -> Option<Rot> {
        self.rotations
            .iter()
            .find(|&&(start, end, _)| index >= start && index < end)
            .map(|&(_, _, rot)| rot)
    }

    /// Whether any paint op stays put while the document scrolls, so a frame
    /// cannot be reused by shifting it.
    pub fn has_sticky_paint(&self) -> bool {
        self.sticky_paint
    }

    /// Whether any paint op is anchored to the viewport, so a scroll cannot be
    /// applied by shifting the pixels: the whole frame is repainted instead.
    pub fn has_fixed_paint(&self) -> bool {
        self.fixed_paint
    }

    /// Whether item `index` belongs to a `position: fixed` subtree.
    fn is_fixed_index(fixed_ranges: &[(usize, usize)], index: usize) -> bool {
        fixed_ranges
            .iter()
            .any(|&(start, end)| index >= start && index < end)
    }

    /// Shift every paint op vertically by `dy` (used to apply a scroll offset).
    ///
    /// A sticky box is placed by the scroll offset rather than shifted by it: its
    /// items are pushed just far enough to keep it in view (never past its
    /// containing block), so only the change in that push is applied here.
    pub fn translate_y(&mut self, dy: f32) {
        self.scroll -= dy;
        let fixed_ranges = &self.fixed_ranges;
        for (index, it) in self.items.iter_mut().enumerate() {
            // A fixed box is anchored to the viewport: it does not move with the
            // document, so neither it nor its descendants are translated.
            if DisplayList::is_fixed_index(fixed_ranges, index) {
                continue;
            }
            shift_y(&mut it.paint, dy);
            if let Some(clip) = it.clip {
                it.clip = Some(clip.shifted(dy));
            }
        }
        // A turn's pivot moves with the document too, so the pixels it paints
        // stay over the same content after a scroll.
        let fixed_ranges = &self.fixed_ranges;
        for (start, _, rot) in self.rotations.iter_mut() {
            if !DisplayList::is_fixed_index(fixed_ranges, *start) {
                rot.cy += dy;
            }
        }
        let scroll = self.scroll;
        let DisplayList { items, stickies, .. } = self;
        for sticky in stickies.iter_mut() {
            let shift = (scroll + sticky.offset - sticky.natural_top).clamp(0.0, sticky.limit);
            let delta = shift - sticky.shift;
            sticky.shift = shift;
            if delta == 0.0 {
                continue;
            }
            for item in &mut items[sticky.start..sticky.end] {
                shift_y(&mut item.paint, delta);
                if let Some(clip) = item.clip {
                    item.clip = Some(clip.shifted(delta));
                }
            }
        }
    }

    /// The lowest painted pixel row (max bottom edge) in document coordinates.
    /// Used as the scrollable content height.
    pub fn content_bottom(&self) -> f32 {
        let mut m = 0.0f32;
        for (index, it) in self.items.iter().enumerate() {
            // A fixed box hangs off the viewport; it is not part of the
            // document's scrollable height.
            if DisplayList::is_fixed_index(&self.fixed_ranges, index) {
                continue;
            }
            let bottom = match &it.paint {
                Paint::FillRect { rect, .. }
                | Paint::BorderRect { rect, .. }
                | Paint::Gradient { rect, .. }
                | Paint::Image { rect, .. } => rect.y + rect.height,
                // An outer shadow reaches past the box by its offset, spread and
                // blur; an inset one stays inside it.
                Paint::BoxShadow { rect, dy, blur, spread, inset: false, .. } => {
                    rect.y + rect.height + dy + spread + blur / 2.0
                }
                Paint::BoxShadow { rect, inset: true, .. } => rect.y + rect.height,
                Paint::TextRun { baseline_y, font_size, .. } => baseline_y + font_size,
            };
            // Content a clip cuts can never be scrolled to: a box that
            // overflows an `overflow: hidden` or `overflow: auto` ancestor does
            // not make the document taller on screen.
            let bottom = match it.clip {
                Some(clip) => bottom.min(clip.rect.y + clip.rect.height),
                None => bottom,
            };
            m = m.max(bottom);
        }
        m
    }
}

/// Walk `root` and emit paint commands in back-to-front order.
pub fn build_display_list(root: &LayoutBox) -> DisplayList {
    build_display_list_with(root, &HashMap::new())
}

/// Move a paint op vertically.
fn shift_y(paint: &mut Paint, dy: f32) {
    match paint {
        Paint::FillRect { rect, .. }
        | Paint::BorderRect { rect, .. }
        | Paint::Image { rect, .. }
        | Paint::BoxShadow { rect, .. }
        | Paint::Gradient { rect, .. } => rect.y += dy,
        Paint::TextRun { baseline_y, .. } => *baseline_y += dy,
    }
}

/// Walk `root` and emit paint commands, drawing each `<iframe>`'s rendered
/// document where the frame sits in the tree (not appended at the end, which
/// would put frames above absolutely positioned content that follows them).
pub fn build_display_list_with(root: &LayoutBox, frames: &HashMap<u32, FramePaint>) -> DisplayList {
    let mut painter = Painter {
        frames,
        deferred: Vec::new(),
        sticky_paint: false,
        fixed_ranges: Vec::new(),
        rotations: Vec::new(),
    };
    let mut items = Vec::new();
    painter.paint_context(root, &mut items, None, false, false, false);
    let fixed_paint = !painter.fixed_ranges.is_empty();
    let mut list = DisplayList {
        items,
        stickies: Vec::new(),
        scroll: 0.0,
        sticky_paint: painter.sticky_paint,
        fixed_ranges: std::mem::take(&mut painter.fixed_ranges),
        fixed_paint,
        rotations: std::mem::take(&mut painter.rotations),
    };
    // A sticky box is positioned, so it paints above the content around it: its
    // paint ops go on top, after everything that is merely in flow. (This is what
    // lets a sticky header sit over the content that scrolls beneath it.)
    for group in std::mem::take(&mut painter.deferred) {
        let start = list.items.len();
        list.items.extend(group.items);
        // The deferred ops land at `start`, so their turn ranges move with them.
        for (from, to, rot) in group.rotations {
            list.rotations.push((start + from, start + to, rot));
        }
        list.sticky_paint = true;
        list.stickies.push(StickyRange {
            start,
            end: list.items.len(),
            natural_top: group.natural_top,
            height: group.height,
            offset: group.offset,
            limit: group.limit,
            shift: 0.0,
        });
        if group.fixed {
            list.fixed_ranges.push((start, list.items.len()));
        }
    }
    list.fixed_paint |= !list.fixed_ranges.is_empty();
    list
}

/// A sticky box whose paint ops wait until the rest of the page is emitted.
struct DeferredSticky {
    items: Vec<DisplayItem>,
    natural_top: f32,
    height: f32,
    offset: f32,
    limit: f32,
    /// The box (or an ancestor) is `position: fixed`, so these ops stay put on
    /// scroll too.
    fixed: bool,
    /// Turned boxes inside this one, with indices into `items`.
    rotations: Vec<(usize, usize, Rot)>,
}

/// One box taking part in its parent stacking context's positioned phase.
struct Pending<'a> {
    z: i32,
    b: &'a LayoutBox,
    clip: Option<Clip>,
    fixed: bool,
}

/// The paint order of one stacking context: its in-flow descendants in document
/// order, and the positioned participants sorted into negative, zero and
/// positive `z-index` groups.
#[derive(Default)]
struct CtxOrder<'a> {
    flow: Vec<(&'a LayoutBox, Option<Clip>)>,
    negative: Vec<Pending<'a>>,
    zero: Vec<Pending<'a>>,
    positive: Vec<Pending<'a>>,
}

/// Walks the layout tree in CSS paint order, one stacking context at a time.
struct Painter<'a> {
    frames: &'a HashMap<u32, FramePaint>,
    deferred: Vec<DeferredSticky>,
    sticky_paint: bool,
    fixed_ranges: Vec<(usize, usize)>,
    rotations: Vec<(usize, usize, Rot)>,
}

/// The `transform-origin` point of `b` in absolute coordinates. It is measured
/// from the border box, which is the content rect grown by padding and border.
fn rotation_centre(b: &LayoutBox) -> (f32, f32) {
    let x = b.rect.x - b.padding.left - b.border.left;
    let y = b.rect.y - b.padding.top - b.border.top;
    let w = b.rect.width + b.padding.horizontal() + b.border.horizontal();
    let h = b.rect.height + b.padding.vertical() + b.border.vertical();
    (
        x + b.rotate_origin.0.resolve(w),
        y + b.rotate_origin.1.resolve(h),
    )
}

/// Whether `b` paints as one atomic unit in its parent: a positioned box (whose
/// `z-index` orders it) or a stacking context made without positioning
/// (`opacity`/`transform`), which takes the `z-index: 0` group.
fn participant_z(b: &LayoutBox) -> Option<i32> {
    if b.position != 0 {
        Some(b.z_index.unwrap_or(0))
    } else if b.stacking_context {
        Some(0)
    } else {
        None
    }
}

fn sticky_box(b: &LayoutBox) -> bool {
    b.position == 4 && !b.off_top.is_nan() && b.rect.height > 0.0 && !b.hidden
}

impl<'a> Painter<'a> {
    /// Paint a stacking context rooted at `b`: its own background and border,
    /// then negative `z-index` participants, in-flow content in document order,
    /// `z-index: auto`/`0` participants in source order, and positive ones by
    /// ascending `z-index` (source order at equal values). A participant is
    /// painted whole, so nothing inside it can escape the context.
    #[allow(clippy::too_many_arguments)]
    fn paint_context(
        &mut self,
        b: &'a LayoutBox,
        out: &mut Vec<DisplayItem>,
        clip: Option<Clip>,
        in_fixed: bool,
        inside_sticky: bool,
        in_rotation: bool,
    ) {
        let fixed = in_fixed || b.fixed;
        // A turn covers the box and everything it paints. A box inside an
        // already turned one is not turned again: nested transforms are not
        // composed yet (see docs/standards/css.md).
        let turned = !in_rotation && b.rotate != 0.0;
        let start = out.len();
        emit_self(b, out, self.frames, clip, &mut self.sticky_paint);
        // `overflow: hidden` clips this box's descendants to its padding box. The
        // box's own background and border are outside that clip, as in CSS:
        // overflow clips the content, not the box.
        let child_clip = if b.overflow == 1 && !b.hidden {
            Some(clipped(clip, to_rect(b.padding_rect()), b.border_radius))
        } else {
            clip
        };
        let mut order = CtxOrder::default();
        self.gather_children(b, child_clip, fixed, inside_sticky, &mut order);
        order.negative.sort_by_key(|p| p.z);
        for p in order.negative {
            self.paint_context(p.b, out, p.clip, p.fixed, true, in_rotation || turned);
        }
        for (child, child_clip) in order.flow {
            emit_self(child, out, self.frames, child_clip, &mut self.sticky_paint);
        }
        for p in order.zero {
            self.paint_context(p.b, out, p.clip, p.fixed, true, in_rotation || turned);
        }
        order.positive.sort_by_key(|p| p.z);
        for p in order.positive {
            self.paint_context(p.b, out, p.clip, p.fixed, true, in_rotation || turned);
        }
        if fixed && out.len() > start {
            self.fixed_ranges.push((start, out.len()));
        }
        if turned && out.len() > start {
            let (cx, cy) = rotation_centre(b);
            self.rotations.push((start, out.len(), Rot { angle: b.rotate, cx, cy }));
        }
    }

    /// Collect the participants of `parent`'s stacking context, recursing through
    /// in-flow descendants so a positioned box is lifted to the nearest context
    /// that actually owns it.
    fn gather_children(
        &mut self,
        parent: &'a LayoutBox,
        child_clip: Option<Clip>,
        in_fixed: bool,
        inside_sticky: bool,
        order: &mut CtxOrder<'a>,
    ) {
        for child in &parent.children {
            if !inside_sticky && sticky_box(child) {
                let mut own = Vec::new();
                let mut sub = Painter {
                    frames: self.frames,
                    deferred: Vec::new(),
                    sticky_paint: false,
                    fixed_ranges: Vec::new(),
                    rotations: Vec::new(),
                };
                sub.paint_context(child, &mut own, child_clip, in_fixed, true, false);
                self.sticky_paint |= sub.sticky_paint;
                self.deferred.push(DeferredSticky {
                    items: own,
                    rotations: std::mem::take(&mut sub.rotations),
                    natural_top: child.rect.y,
                    height: child.rect.height,
                    offset: child.off_top,
                    // It can follow the scroll until its bottom reaches its
                    // containing block's bottom, then it goes with the content.
                    limit: (parent.rect.y + parent.rect.height - child.rect.height - child.rect.y)
                        .max(0.0),
                    fixed: in_fixed || !sub.fixed_ranges.is_empty(),
                });
                continue;
            }
            let fixed = in_fixed || child.fixed;
            match participant_z(child) {
                Some(z) => {
                    let pending = Pending {
                        z,
                        b: child,
                        clip: child_clip,
                        fixed,
                    };
                    if z < 0 {
                        order.negative.push(pending);
                    } else if z > 0 {
                        order.positive.push(pending);
                    } else {
                        order.zero.push(pending);
                    }
                }
                None => {
                    order.flow.push((child, child_clip));
                    // Its descendants belong to the same context as it does, and
                    // `overflow: hidden` on this box clips them (not itself).
                    let grandchild_clip = if child.overflow == 1 && !child.hidden {
                        Some(clipped(
                            child_clip,
                            to_rect(child.padding_rect()),
                            child.border_radius,
                        ))
                    } else {
                        child_clip
                    };
                    self.gather_children(child, grandchild_clip, fixed, inside_sticky, order);
                }
            }
        }
    }
}

/// A layout rect as a paint rect.
fn to_rect(r: swiftforge_layout::Rect) -> Rect {
    Rect {
        x: r.x,
        y: r.y,
        width: r.width,
        height: r.height,
    }
}

/// Intersect a clip with another rect; an absent clip leaves the rect alone. The
/// innermost rounded corner wins, so a rounded box inside a square one stays round.
fn clipped(clip: Option<Clip>, inner: Rect, radius: f32) -> Clip {
    let rect = match clip {
        None => inner,
        Some(c) => {
            let x0 = c.rect.x.max(inner.x);
            let y0 = c.rect.y.max(inner.y);
            let x1 = (c.rect.x + c.rect.width).min(inner.x + inner.width);
            let y1 = (c.rect.y + c.rect.height).min(inner.y + inner.height);
            Rect {
                x: x0,
                y: y0,
                width: (x1 - x0).max(0.0),
                height: (y1 - y0).max(0.0),
            }
        }
    };
    let inherited = clip.map(|c| c.radius).unwrap_or(0.0);
    Clip {
        rect,
        radius: if radius > 0.0 { radius } else { inherited },
    }
}

/// The paint ops of `b` itself: background, gradients, border, text, a frame's
/// pixels. Children are the caller's business.
fn emit_self(
    b: &LayoutBox,
    out: &mut Vec<DisplayItem>,
    frames: &HashMap<u32, FramePaint>,
    clip: Option<Clip>,
    sticky_paint: &mut bool,
) {
    // A sticky box is placed by the scroll offset rather than shifted by it, so
    // a frame that contains one cannot be recycled by a pixel copy.
    if b.position == 4 {
        *sticky_paint = true;
    }
    // Outer `box-shadow` layers paint beneath the box, before its background.
    // The first layer listed is on top, so paint them back to front.
    if !b.hidden {
        for shadow in b.shadows.iter().rev().filter(|s| !s.inset) {
            let br = b.border_rect();
            out.push(DisplayItem {
                node: b.node.0,
                clip,
                paint: Paint::BoxShadow {
                    rect: Rect {
                        x: br.x,
                        y: br.y,
                        width: br.width,
                        height: br.height,
                    },
                    border_radius: b.border_radius,
                    dx: shadow.dx,
                    dy: shadow.dy,
                    blur: shadow.blur,
                    spread: shadow.spread,
                    color: (shadow.color.0, shadow.color.1, shadow.color.2),
                    opacity: b.opacity * shadow.color.3,
                    inset: false,
                },
            });
        }
    }

    // Background first (if any).
    if let Some((r, g, bl, alpha)) = b.background.filter(|_| !b.hidden) {
        let bg = (r, g, bl);
        let br = b.border_rect();
        out.push(DisplayItem {
            node: b.node.0,
            clip,
            paint: Paint::FillRect {
                rect: Rect {
                    x: br.x,
                    y: br.y,
                    width: br.width,
                    height: br.height,
                },
                color: bg,
                border_radius: b.border_radius,
                opacity: b.opacity * alpha,
            },
        });
    }

    // `background-image` layers paint over the background color; the first
    // layer in the list is on top, so paint them back to front.
    if !b.hidden {
        for gradient in b.background_gradients.iter().rev() {
            let br = b.border_rect();
            out.push(DisplayItem {
                node: b.node.0,
                clip,
                paint: Paint::Gradient {
                    rect: Rect {
                        x: br.x,
                        y: br.y,
                        width: br.width,
                        height: br.height,
                    },
                    gradient: gradient.clone(),
                    border_radius: b.border_radius,
                    opacity: b.opacity,
                },
            });
        }
    }

    // Inset `box-shadow` layers paint over the background and under the border,
    // inside the padding box — the same box `overflow: hidden` clips to.
    if !b.hidden {
        let bw = b.border;
        let inner_radius =
            (b.border_radius - bw.top.max(bw.right).max(bw.bottom).max(bw.left)).max(0.0);
        for shadow in b.shadows.iter().rev().filter(|s| s.inset) {
            let pb = b.padding_rect();
            out.push(DisplayItem {
                node: b.node.0,
                clip,
                paint: Paint::BoxShadow {
                    rect: Rect {
                        x: pb.x,
                        y: pb.y,
                        width: pb.width,
                        height: pb.height,
                    },
                    border_radius: inner_radius,
                    dx: shadow.dx,
                    dy: shadow.dy,
                    blur: shadow.blur,
                    spread: shadow.spread,
                    color: (shadow.color.0, shadow.color.1, shadow.color.2),
                    opacity: b.opacity * shadow.color.3,
                    inset: true,
                },
            });
        }
    }

    // Border ring, above the background and below the content.
    if !b.hidden {
        let bw = b.border;
        if bw.top > 0.0 || bw.right > 0.0 || bw.bottom > 0.0 || bw.left > 0.0 {
            // A side that does not paint carries no color; a transparent one is
            // the harmless stand-in for it.
            let colors = b.border_colors.map(|color| color.unwrap_or((0, 0, 0, 0.0)));
            let br = b.border_rect();
            out.push(DisplayItem {
                node: b.node.0,
                clip,
                paint: Paint::BorderRect {
                    rect: Rect {
                        x: br.x,
                        y: br.y,
                        width: br.width,
                        height: br.height,
                    },
                    colors,
                    border_radius: b.border_radius,
                    top: bw.top,
                    right: bw.right,
                    bottom: bw.bottom,
                    left: bw.left,
                    opacity: b.opacity,
                    styles: b.border_styles,
                },
            });
        }
    }

    // Outline: a ring *outside* the border box, so it is drawn above the border
    // and outside the box's own `overflow` clip — but inside the clip of an
    // ancestor, which is what `clip` already is here. It is the border ring of a
    // rect inflated by `outline-offset + width`, rounded like the box's border,
    // and no part of layout.
    if !b.hidden && b.outline_width > 0.0 {
        if let Some((r, g, bl, alpha)) = b.outline_color {
            let br = b.border_rect();
            let w = b.outline_width;
            // The band lies between the ring's rect and the same rect inset by
            // `w`, so laying that rect `offset + w` outside the border box puts
            // the band's inner edge exactly `offset` px outside it: the offset is
            // the gap between the border and the ring. A negative offset moves the
            // gap inside the border box, which is where the ring paints then.
            let d = b.outline_offset + w;
            // A large negative offset could shrink the rect past zero and invert
            // it; clamping per axis stops at zero width/height instead, so the
            // ring never paints as a mirrored band.
            let grow_x = d.max(-br.width / 2.0);
            let grow_y = d.max(-br.height / 2.0);
            // The ring follows the box's rounded corners: its outer radius is the
            // box's radius grown by the same `offset + width` its rect grows by, so
            // the band's inner edge keeps the border box's radius and the ring stays
            // concentric with the border. A square box stays square — a positive
            // offset must not round a radius-0 box, whatever it does to its edges.
            let ring_radius = if b.border_radius > 0.0 {
                (b.border_radius + b.outline_offset + w).max(0.0)
            } else {
                0.0
            };
            out.push(DisplayItem {
                node: b.node.0,
                clip,
                paint: Paint::BorderRect {
                    rect: Rect {
                        x: br.x - grow_x,
                        y: br.y - grow_y,
                        width: br.width + grow_x * 2.0,
                        height: br.height + grow_y * 2.0,
                    },
                    colors: [(r, g, bl, alpha); 4],
                    border_radius: ring_radius,
                    top: w,
                    right: w,
                    bottom: w,
                    left: w,
                    opacity: b.opacity,
                    styles: [b.outline_style; 4],
                },
            });
        }
    }

    // Text lines.
    if (b.kind == BoxKind::Text || !b.lines.is_empty()) && !b.hidden {
        for line in &b.lines {
            // The font's own ascent, measured by the shaper; the old fixed
            // 0.8 em put the baseline in the wrong place for most fonts.
            // The line carries its own baseline offset (half-leading, then the
            // ascent); generated content and older boxes fall back to the ascent.
            let baseline = b.rect.y
                + line.y
                + if line.baseline > 0.0 {
                    line.baseline
                } else if line.ascent > 0.0 {
                    line.ascent
                } else {
                    b.font_size * 0.8
                };
            let line_x = match b.text_align {
                1 => b.rect.x + (b.rect.width - line.width).max(0.0) / 2.0,
                2 => b.rect.x + (b.rect.width - line.width).max(0.0),
                _ => b.rect.x,
            };
            if line.pieces.is_empty() {
                // One face for the whole line: the box's own (generated content
                // and any line that was never split into runs).
                let text = match b.text.get(line.start..line.end) {
                    Some(t) if !t.trim().is_empty() => t,
                    _ => continue,
                };
                out.push(DisplayItem {
                    node: b.node.0,
                    clip,
                    paint: Paint::TextRun {
                        x: line_x,
                        baseline_y: baseline,
                        font_size: b.font_size,
                        font: b.font.clone(),
                        color: b.color,
                        text: text.to_string(),
                        letter_spacing: b.letter_spacing,
                        word_spacing: b.word_spacing,
                    },
                });
            } else {
                // Each stretch in its own face and colour: this is what keeps a
                // bold span inside a paragraph bold, and a link red.
                for piece in &line.pieces {
                    let text = match b.text.get(piece.start..piece.end) {
                        Some(t) if !t.trim().is_empty() => t,
                        _ => continue,
                    };
                    out.push(DisplayItem {
                        node: b.node.0,
                        clip,
                        paint: Paint::TextRun {
                            x: line_x + piece.x,
                            baseline_y: baseline,
                            font_size: piece.font_size,
                            font: piece.font.clone(),
                            color: piece.color,
                            text: text.to_string(),
                            letter_spacing: piece.letter_spacing,
                            word_spacing: piece.word_spacing,
                        },
                    });
                }
            }
            // `text-overflow: ellipsis` kept a prefix of the line: the `…`
            // paints where the source text stopped fitting.
            if line.ellipsis {
                let (font, font_size, color) = match line.pieces.last() {
                    Some(piece) => (piece.font.clone(), piece.font_size, piece.color),
                    None => (b.font.clone(), b.font_size, b.color),
                };
                out.push(DisplayItem {
                    node: b.node.0,
                    clip,
                    paint: Paint::TextRun {
                        x: line_x + line.ellipsis_x,
                        baseline_y: baseline,
                        font_size,
                        font,
                        color,
                        text: "…".to_string(),
                        letter_spacing: 0.0,
                        word_spacing: 0.0,
                    },
                });
            }
            if b.text_decoration {
                let uw = line.width.max(b.font_size * 0.5);
                out.push(DisplayItem {
                    node: b.node.0,
                    clip,
                    paint: Paint::FillRect {
                        rect: Rect { x: line_x, y: baseline + 1.0, width: uw, height: 1.0 },
                        color: b.color,
                        border_radius: 0.0,
                        opacity: b.opacity,
                    },
                });
            }
        }
    }

    // Nested document of an <iframe>, painted inside the frame's content box.
    // Its canvas was laid out at exactly this size, so it is neither scaled
    // nor allowed to paint outside the box.
    if b.kind == BoxKind::Frame && !b.hidden {
        if let Some(frame) = frames.get(&b.node.0) {
            out.push(DisplayItem {
                node: b.node.0,
                clip,
                paint: Paint::Image {
                    rect: Rect {
                        x: b.rect.x,
                        y: b.rect.y,
                        width: b.rect.width,
                        height: b.rect.height,
                    },
                    pixels: frame.pixels.clone(),
                    img_width: frame.width,
                    img_height: frame.height,
                },
            });
        }
    }

}