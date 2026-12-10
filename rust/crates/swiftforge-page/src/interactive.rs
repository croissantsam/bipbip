//! Interactive page: owns the DOM, JS context, and event loop, and can render
//! after script execution and DOM mutation. This is the M2 replacement for the
//! one-shot `load_html` for pages that run scripts.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use swiftforge_css::parse_stylesheet;
use swiftforge_display::{build_display_list_with, DisplayList, FramePaint, Rect};
use swiftforge_dom::Document;
use swiftforge_dom::NodeId;
use swiftforge_html::parse;
use swiftforge_js::{Interpreter, Value};
use swiftforge_layout::{layout_document_in_viewport, LayoutBox};
use swiftforge_render::{collect_text_runs_in_viewport, paint_without_text, Canvas, TextRun};
use swiftforge_webapi::{EventLoop, WebContext};

use crate::pipeline::Viewport;
use crate::scroll::hit_test;

/// A classic `<script>` element in document order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageScript {
    /// The script element (exposed as `document.currentScript` while it runs).
    pub node: NodeId,
    /// Absolute URL of `<script src>`; `None` for inline scripts.
    pub src: Option<String>,
    /// Inline source text; `None` for external scripts.
    pub inline: Option<String>,
}

/// A rendered `<iframe>` document: its own page, the URL it came from, and the
/// DOM fingerprint that page was last painted at, so a content change can be
/// noticed without re-rendering every frame on every parent paint.
struct FrameDoc {
    page: InteractivePage,
    url: String,
    signature: u64,
    /// Bumped every time the frame is painted again. The parent's display-list
    /// diff compares image ops by key, so a frame without one would look
    /// unchanged after a repaint and the page would keep the old pixels.
    version: u64,
}

/// An `<iframe>` from another site, which this page must not render: the
/// renderer reports the box and another process draws the frame there.
#[derive(Debug, Clone, PartialEq)]
pub struct IsolatedFrame {
    pub node: NodeId,
    /// Absolute URL of the frame document.
    pub url: String,
    /// Box in document coordinates, like the layout it came from; the renderer
    /// subtracts the scroll offset when it reports the box.
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// How many nested documents one page may render at once (a page with a
/// thousand iframes must not fork a thousand engines).
const MAX_FRAMES: usize = 16;
/// How deeply frames may nest. A page that embeds itself, directly or through
/// a cycle, stops rendering frames at this depth.
const MAX_FRAME_DEPTH: usize = 4;

/// An interactive page with a live DOM and JS runtime.
/// The device-pixel region a mutation frame has to repaint, or `None` when the
/// two lists are identical.
///
/// Only the items that differ count, old bounds and new: a box that moved has to
/// erase where it was. Repainting the whole list clipped to this region then
/// reproduces every pixel inside it — paint order is preserved and the region
/// starts from the background, so an op that overlaps a changed box is replayed
/// exactly as a full frame would replay it, and an unchanged op that comes
/// after a changed one costs nothing because it stays outside the region.
fn changed_region(
    previous: &DisplayList,
    previous_keys: &[u64],
    current: &DisplayList,
    current_keys: &[u64],
    scale: f32,
    width: usize,
    height: usize,
) -> Option<Rect> {
    let mut union: Option<Rect> = None;
    let (mut i, mut j) = (0usize, 0usize);
    while i < previous.items.len() || j < current.items.len() {
        match (previous.items.get(i), current.items.get(j)) {
            (Some(a), Some(b)) if same_op(a, key_at(previous_keys, i), b, key_at(current_keys, j)) => {
                i += 1;
                j += 1;
            }
            (Some(a), Some(b)) => {
                // An item present on one side only shifts every later index, so
                // a plain item-by-item walk would call the whole rest of the
                // document changed. If the two tails line up after skipping a
                // few items on exactly one side, only the skipped ones are new
                // or gone.
                if let Some((ni, nj)) = resync(
                    previous,
                    previous_keys,
                    i,
                    current,
                    current_keys,
                    j,
                ) {
                    for item in &previous.items[i..ni] {
                        union = grow(union, paint_bounds(&item.paint));
                    }
                    for item in &current.items[j..nj] {
                        union = grow(union, paint_bounds(&item.paint));
                    }
                    i = ni;
                    j = nj;
                } else {
                    // A replaced op (or an edit too tangled to realign): both
                    // versions are repainted.
                    union = grow(union, paint_bounds(&a.paint));
                    union = grow(union, paint_bounds(&b.paint));
                    i += 1;
                    j += 1;
                }
            }
            (Some(a), None) => {
                union = grow(union, paint_bounds(&a.paint));
                i += 1;
            }
            (None, Some(b)) => {
                union = grow(union, paint_bounds(&b.paint));
                j += 1;
            }
            (None, None) => break,
        }
    }
    let region = union?;
    // A rounded corner and a blurred shadow are coverage, so the pixel just
    // outside the box belongs to it: two device pixels of margin, clamped.
    let x0 = (region.x * scale - 2.0).max(0.0);
    let y0 = (region.y * scale - 2.0).max(0.0);
    let x1 = ((region.x + region.width) * scale + 2.0).min(width as f32);
    let y1 = ((region.y + region.height) * scale + 2.0).min(height as f32);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(Rect {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    })
}

/// Where the two lists line up again after one contiguous insertion or removal.
///
/// Accepted only when everything past that point is identical, so the guess can
/// never hide a changed op: the common frame (a box appeared or went away and
/// nothing else moved) realigns, anything more tangled does not and falls back
/// to repainting both versions item by item.
fn resync(
    previous: &DisplayList,
    previous_keys: &[u64],
    i: usize,
    current: &DisplayList,
    current_keys: &[u64],
    j: usize,
) -> Option<(usize, usize)> {
    /// A longer insertion than this is not worth realigning: it is not the
    /// "one box appeared" shape a frame usually has.
    const MAX_SKIP: usize = 4;
    for skip in 1..=MAX_SKIP {
        if tails_match(previous, previous_keys, i, current, current_keys, j + skip) {
            return Some((i, j + skip));
        }
        if tails_match(previous, previous_keys, i + skip, current, current_keys, j) {
            return Some((i + skip, j));
        }
    }
    None
}

/// Whether both lists hold the same ops from these indices to their end.
fn tails_match(
    previous: &DisplayList,
    previous_keys: &[u64],
    i: usize,
    current: &DisplayList,
    current_keys: &[u64],
    j: usize,
) -> bool {
    let (left, right) = (&previous.items, &current.items);
    i <= left.len()
        && j <= right.len()
        && left.len() - i == right.len() - j
        && (i..left.len()).zip(j..right.len()).all(|(a, b)| {
            same_op(
                &left[a],
                key_at(previous_keys, a),
                &right[b],
                key_at(current_keys, b),
            )
        })
}

/// The pixel identity of an op, when the op carries pixels of its own.
///
/// Two images are the same picture when they come from the same decoded source
/// at the same size and byte length; comparing the bytes themselves would walk
/// every pixel of every image on every frame, which is what a diff must not do.
/// An image re-fetched under the same source, size and length would go
/// unnoticed — inline SVG and data URLs are keyed by their own markup, so they
/// cannot hit that case.
fn image_key(src: &str, width: u32, height: u32, len: usize) -> u64 {
    // FNV-1a over the source, then the shape: both cheap and stable per frame.
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in src.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash ^ u64::from(width).wrapping_mul(0x9e37_79b9_7f4a_7c15)
        ^ u64::from(height).wrapping_mul(0xc2b2_ae3d_27d4_eb4f)
        ^ u64::try_from(len).unwrap_or(u64::MAX)
}

/// Whether two ops paint the same pixels.
///
/// Images are compared by their key and their geometry instead of their bytes;
/// every other op is plain data and compares directly.
fn same_op(
    a: &swiftforge_display::DisplayItem,
    a_key: u64,
    b: &swiftforge_display::DisplayItem,
    b_key: u64,
) -> bool {
    use swiftforge_display::Paint;
    match (&a.paint, &b.paint) {
        (
            Paint::Image {
                rect: ra,
                img_width: wa,
                img_height: ha,
                ..
            },
            Paint::Image {
                rect: rb,
                img_width: wb,
                img_height: hb,
                ..
            },
        ) => {
            a.node == b.node
                && a.clip == b.clip
                && ra == rb
                && wa == wb
                && ha == hb
                && a_key == b_key
        }
        _ => a == b,
    }
}

/// The key of the item at `index`, with `0` for ops that carry none.
fn key_at(keys: &[u64], index: usize) -> u64 {
    keys.get(index).copied().unwrap_or(0)
}

/// The smallest rect containing both, for the union above.
fn grow(union: Option<Rect>, r: Rect) -> Option<Rect> {
    Some(match union {
        None => r,
        Some(u) => {
            let x = u.x.min(r.x);
            let y = u.y.min(r.y);
            let x1 = (u.x + u.width).max(r.x + r.width);
            let y1 = (u.y + u.height).max(r.y + r.height);
            Rect {
                x,
                y,
                width: x1 - x,
                height: y1 - y,
            }
        }
    })
}

/// The area a paint op can touch, in CSS pixels.
fn paint_bounds(paint: &swiftforge_display::Paint) -> Rect {
    use swiftforge_display::Paint;
    match paint {
        Paint::FillRect { rect, .. }
        | Paint::Gradient { rect, .. }
        | Paint::BorderRect { rect, .. }
        | Paint::Image { rect, .. } => *rect,
        Paint::BoxShadow {
            rect,
            dx,
            dy,
            blur,
            spread,
            inset,
            ..
        } => {
            // An inset shadow is cast inwards and stays inside the box; an outer
            // one reaches past it by its blur, its spread and its offset.
            if *inset {
                return *rect;
            }
            let reach = blur.abs() + spread.abs();
            Rect {
                x: rect.x - reach - dx.abs(),
                y: rect.y - reach - dy.abs(),
                width: rect.width + 2.0 * (reach + dx.abs()),
                height: rect.height + 2.0 * (reach + dy.abs()),
            }
        }
        // The canvas carries no text (the host shapes it), but a run that
        // changed still widens the region, so the host redraws over fresh pixels.
        Paint::TextRun {
            x,
            baseline_y,
            font_size,
            text,
            ..
        } => {
            let width = font_size * text.chars().count() as f32;
            Rect {
                x: *x,
                y: baseline_y - font_size,
                width: width.max(*font_size),
                height: font_size * 2.0,
            }
        }
    }
}

/// What one `render` spent in each of its stages, in milliseconds.
///
/// Four clock reads per frame, always on: a page that renders in 0.08 ms pays
/// about 0.1 % for them, which is cheaper than a switch a caller has to set and
/// a parser that has to read a log line back.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FrameStages {
    /// Collecting and parsing the CSS, then the cascade over every node.
    pub cascade: f64,
    /// Layout, the intrinsic `<img>` sizes, inline `<svg>` and the observer
    /// snapshot.
    pub layout: f64,
    /// The display list, the images it carries and the content height.
    pub display: f64,
    /// Rasterising the frame: the whole canvas, or only the damaged region.
    pub raster: f64,
}

impl FrameStages {
    pub fn total(&self) -> f64 {
        self.cascade + self.layout + self.display + self.raster
    }
}

pub struct InteractivePage {
    dom: Rc<RefCell<Document>>,
    /// The web context over this page's state. Crate-visible so host-side
    /// modules of this crate (`permissions.rs`) reach the state the page's
    /// globals are bound to; not a public API, and never read by UI code.
    pub(crate) ctx: Rc<WebContext>,
    interp: Interpreter<'static>,
    viewport: Viewport,
    /// Device pixels per CSS pixel the frame is rasterized at (Retina). Layout
    /// stays in CSS pixels; only the raster and the host's text runs scale.
    device_scale: f32,
    last_canvas: Option<Canvas>,
    /// Scroll offset the pixels in `last_canvas` were painted for.
    last_canvas_scroll: f32,
    /// The four stage timings of the last render.
    frame_stages: FrameStages,
    /// The device-pixel region the last render repainted, or `None` when it
    /// painted the whole canvas (or nothing at all).
    frame_damage: Option<Rect>,
    display_items: usize,
    /// Security: maximum DOM nodes allowed (resource limit).
    max_nodes: usize,
    /// Text runs for host-side (CoreText) rasterization.
    text_runs: Vec<TextRun>,
    /// Display list from the last full render, with the scroll offset baked in.
    /// Scrolling re-translates and re-rasterizes this instead of re-running
    /// style and layout.
    display_list: Option<DisplayList>,
    /// The pixel identity of each op of `display_list` (`0` when it carries no
    /// pixels), so the frame diff never walks an image's bytes.
    display_keys: Vec<u64>,
    /// Scroll offset currently baked into `display_list`.
    list_scroll: f32,
    /// Viewport size `display_list` was laid out for.
    list_viewport: (usize, usize),
    /// Device pixels of scroll not yet applied to the frame: the canvas moves
    /// in whole pixels, so a trackpad's fractional deltas accumulate here.
    scroll_pending: f32,
    /// Whether any element in the last render had a CSS animation.
    has_animations: bool,
    /// When the last frame was drawn: the timer clock advances by the real time
    /// between frames, so `setTimeout` deadlines match wall time.
    last_frame_at: std::time::Instant,
    /// Vertical scroll offset in CSS pixels (applied to the display list).
    scroll_y: f32,
    /// Full scrollable content height in CSS pixels (from the last render).
    content_height: f32,
    /// Page creation time (animation clock origin).
    created: std::time::Instant,
    /// Layout tree from the last full render, in document coordinates and with
    /// no scroll container applied: the geometry a container's extent and the
    /// next scroll are measured from.
    pub(crate) layout: Option<LayoutBox>,
    /// The tree the last frame painted: [`layout`](Self::layout) with every
    /// scroll container's offset applied (`crate::scroll`). Hit tests read it,
    /// so a click lands on what is on screen. `None` when nothing scrolls.
    painted_layout: Option<LayoutBox>,
    /// Scroll containers' offsets by node id, in CSS pixels. The document's own
    /// scroll lives in [`scroll_y`](Self::scroll_y).
    pub(crate) scroll_offsets: std::collections::HashMap<u32, (f32, f32)>,
    /// Bumped for every frame published to the web API (a render or a scroll);
    /// observers skip a flush whose revision is unchanged.
    layout_revision: u64,
    /// Parsed stylesheet plus the CSS text it came from. Reparsing a
    /// Tailwind-sized sheet costs ~5 ms per render for an unchanged document.
    sheet_cache: Option<(String, swiftforge_css::Stylesheet)>,
    /// Source maps by module URL (for minified name linking).
    pub sourcemaps: RefCell<std::collections::HashMap<String, crate::sourcemap::SourceMap>>,
    /// Nested documents of this page's `<iframe>` elements, by iframe node.
    frames: HashMap<NodeId, FrameDoc>,
    /// How deeply this page is nested in frames (0 = top-level document).
    frame_depth: usize,
    /// The documents embedding this one, outermost first.
    ancestors: Vec<String>,
    /// Script budget frame documents inherit (0 = the interpreter default).
    step_budget: u64,
    /// Whether cross-site frames are left to another process (out-of-process
    /// iframes). Off by default: an embedder must be able to feed a child
    /// renderer before this can help.
    isolate_cross_site_frames: bool,
    /// The host's colour scheme, as `prefers-color-scheme` sees it. Frames
    /// inherit it: a dark page embeds dark frames.
    prefers_dark: bool,
    /// The colour no paint op covers: the root element's background (or the
    /// body's), which CSS propagates over the whole viewport.
    canvas_background: Option<[u8; 4]>,
    /// The cross-site frames of the last render, to be composited elsewhere.
    isolated_frames: Vec<IsolatedFrame>,
    /// The element a click last focused. Keys go here: a form control takes
    /// focus, anything else clears it (an approximation of `activeElement`).
    focus: Option<NodeId>,
    /// Whether this document's `DOMContentLoaded` and `load` have fired. A
    /// module script is deferred, so its evaluation must finish before them; the
    /// host asks for them once the module scripts have run.
    load_events_fired: bool,
    /// The element under the pointer, if the embedder reports one. Drives
    /// `:hover` through the cascade.
    hover_node: Option<NodeId>,
    /// The document's policy for scripts (CSP `script-src`), when it has one.
    script_policy: Option<crate::csp::ScriptPolicy>,
    frame_policy: Option<crate::csp::FramePolicy>,
    img_policy: Option<crate::csp::SubresourcePolicy>,
    style_policy: Option<crate::csp::SubresourcePolicy>,
    /// Whether a blocked `<style>` element was already reported.
    inline_style_refusal: std::cell::Cell<bool>,
    csp_from_header: bool,
    /// Whether the response named a `Referrer-Policy`, which then beats any
    /// `<meta name="referrer">` in the document.
    referrer_policy_from_header: bool,
    /// Whether the link the last click followed asked for `rel="noreferrer"`.
    link_no_referrer: bool,
    /// The `target` the link the last click followed named, if any.
    link_target: Option<String>,
}

/// A link under a viewport point: what a hover preview or a middle click needs,
/// without dispatching anything into the document.
pub struct LinkHit {
    pub url: String,
    pub no_referrer: bool,
    pub target: Option<String>,
}

/// The colour the canvas is painted with: the root element's background, or the
/// body's when the root has none. CSS propagates either over the whole viewport,
/// so a box shorter than the window does not leave white beneath it.
fn canvas_background_color(
    doc: &Document,
    styles: &HashMap<NodeId, swiftforge_css::ComputedStyle>,
) -> Option<[u8; 4]> {
    let (mut root, mut body) = (None, None);
    for id in doc.descendants(doc.root()) {
        match doc.node(id).tag() {
            Some("html") if root.is_none() => root = Some(id),
            Some("body") if body.is_none() => body = Some(id),
            _ => {}
        }
    }
    for id in [root, body].into_iter().flatten() {
        let Some((r, g, b, a)) = styles.get(&id).and_then(swiftforge_layout::background_color) else {
            continue;
        };
        if a <= 0.0 {
            continue;
        }
        // The canvas under the page is opaque white, so a translucent root
        // background is composited over white, as a browser shows it.
        let over = |c: u8| (c as f32 * a + 255.0 * (1.0 - a)).round().clamp(0.0, 255.0) as u8;
        return Some([over(r), over(g), over(b), 255]);
    }
    None
}

impl InteractivePage {
    /// Create a page from HTML, binding Web APIs. Scripts are not run yet.
    pub fn new(html: &str, viewport: Viewport) -> Self {
        // Security: cap input size before parsing to bound resource use.
        const MAX_HTML_BYTES: usize = 16 * 1024 * 1024;
        let src = if html.len() > MAX_HTML_BYTES {
            &html[..MAX_HTML_BYTES]
        } else {
            html
        };
        let dom = Rc::new(RefCell::new(parse(src)));
        let ctx: &'static WebContext = Box::leak(Box::new(WebContext::new_with_dom(dom.clone())));
        ctx.set_viewport(viewport.width, viewport.height);
        // Canvas `drawImage` reads pixels the engine already holds (the bytes of
        // a `data:` URL, or a response the page decoded). It never fetches: a
        // canvas draw is synchronous.
        ctx.set_canvas_image_decoder(Rc::new(decode_canvas_source));
        let ctx_rc = Rc::new(WebContext::from_state(ctx.state.clone()));
        let mut interp = Interpreter::new(ctx);
        ctx.install_globals(&mut interp);
        InteractivePage {
            dom,
            ctx: ctx_rc,
            interp,
            viewport,
            device_scale: 1.0,
            last_canvas: None,
            last_canvas_scroll: 0.0,
            frame_stages: FrameStages::default(),
            frame_damage: None,
            display_items: 0,
            max_nodes: 100_000,
            text_runs: Vec::new(),
            display_list: None,
            display_keys: Vec::new(),
            list_scroll: 0.0,
            list_viewport: (0, 0),
            scroll_pending: 0.0,
            has_animations: false,
            last_frame_at: std::time::Instant::now(),
            scroll_y: 0.0,
            content_height: 0.0,
            created: std::time::Instant::now(),
            layout: None,
            painted_layout: None,
            scroll_offsets: std::collections::HashMap::new(),
            layout_revision: 0,
            sheet_cache: None,
            sourcemaps: RefCell::new(std::collections::HashMap::new()),
            frames: HashMap::new(),
            frame_depth: 0,
            ancestors: Vec::new(),
            step_budget: 0,
            isolate_cross_site_frames: false,
            prefers_dark: false,
            canvas_background: None,
            isolated_frames: Vec::new(),
            focus: None,
            load_events_fired: false,
            hover_node: None,
            script_policy: None,
            frame_policy: None,
            img_policy: None,
            style_policy: None,
            inline_style_refusal: std::cell::Cell::new(false),
            csp_from_header: false,
            referrer_policy_from_header: false,
            link_no_referrer: false,
            link_target: None,
        }
    }

    /// Bound synchronous execution for this page (watchdog against infinite
    /// loops in untrusted scripts). A spent budget surfaces as a JS error.
    pub fn set_step_budget(&mut self, budget: u64) {
        self.step_budget = budget;
        self.interp.set_step_budget(budget);
        // A frame runs the page's scripts and deserves the page's allowance:
        // the engine default (2 M steps) is spent by a framework bundle alone,
        // and a script that runs out mid-call leaves its library's state broken.
        self.ctx.state.child_step_budget.set(budget);
    }

    /// Bound event-loop pumping for this page (timer/rAF watchdog).
    pub fn set_pump_budget(&mut self, budget: u64) {
        self.ctx.state.pump_budget.set(budget);
    }

    /// Whether the load has spent the whole timer allowance. The next frame or
    /// event dispatch renews it.
    pub fn pump_exhausted(&self) -> bool {
        self.ctx.state.pump_budget.get() == 0
    }

    /// Bound how long one pump call may fire timers, for this document. `None`
    /// (the default) leaves `SF_PUMP_MS` and the engine default in charge.
    pub fn set_pump_slice(&mut self, slice: std::time::Duration) {
        self.ctx.state.pump_slice.set(Some(slice));
    }

    /// Timer fires the document may still spend (diagnostics and tests).
    pub fn pump_budget_remaining(&self) -> u64 {
        self.ctx.state.pump_budget.get()
    }

    /// Timer callbacks the document has fired so far.
    pub fn pump_fires(&self) -> u64 {
        self.ctx.state.pump_fires.get()
    }

    /// Run an external classic `<script src>` body, exposing the script element
    /// as `document.currentScript` during execution.
    pub fn run_script_as(
        &mut self,
        src: &str,
        script_id: swiftforge_dom::NodeId,
    ) -> std::result::Result<Value, String> {
        self.ctx.state.current_script.set(Some(script_id));
        let r = self.run_script(src);
        self.ctx.state.current_script.set(None);
        r
    }

    /// Run a script (e.g. an inline <script>). Errors are returned as strings.
    pub fn run_script(&mut self, src: &str) -> std::result::Result<Value, String> {
        let program = swiftforge_js::parse(src).map_err(|e| e.to_string())?;
        EventLoop::run(&mut self.interp, &self.ctx, &program).map_err(|e| e.to_string())
    }

    /// Collect and run all inline classic <script> element contents in document order.
    pub fn run_inline_scripts(&mut self) -> Vec<String> {
        let scripts: Vec<(swiftforge_dom::NodeId, String)> = {
            let d = self.dom.borrow();
            d.descendants(d.root())
                .into_iter()
                .filter(|&id| {
                    let n = d.node(id);
                    n.tag() == Some("script")
                        && n.attributes().get("src").is_none()
                        && n.attributes()
                            .get("type")
                            .map(|t| is_js_mime(t))
                            .unwrap_or(true)
                        && self.allow_script(id, None)
                })
                .map(|id| (id, d.text_content(id)))
                .collect()
        };
        let mut errors = Vec::new();
        for (si, (id, s)) in scripts.into_iter().enumerate() {
            self.ctx.state.current_script.set(Some(id));
            let res = self.run_script(&s);
            self.ctx.state.current_script.set(None);
            if let Err(e) = res {
                if std::env::var("SF_DEBUG_SCRIPT").is_ok() {
                    let snip: String = s.chars().take(140).collect();
                    errors.push(format!("{e} [script#{si} len={}: {snip:?}]", s.len()));
                } else {
                    errors.push(e);
                }
            }
        }
        errors
    }

    /// Classic scripts in document order. Module scripts and non-JS types are
    /// skipped: they need the module graph, not a classic body.
    /// Adopt the document's CSP for scripts, from a header or a `<meta>`.
    /// Returns whether the policy says anything about scripts at all.
    pub fn set_csp(&mut self, policy: &str) -> bool {
        self.csp_from_header = true;
        self.script_policy = crate::csp::ScriptPolicy::parse(policy);
        self.frame_policy = crate::csp::FramePolicy::parse(policy);
        self.img_policy = crate::csp::SubresourcePolicy::images(policy);
        self.style_policy = crate::csp::SubresourcePolicy::styles(policy);
        *self.ctx.state.connect_policy.borrow_mut() =
            swiftforge_net::csp::ConnectPolicy::parse(policy);
        self.script_policy.is_some()
            || self.frame_policy.is_some()
            || self.ctx.state.connect_policy.borrow().is_some()
    }

    /// Adopt the document's cross-origin isolation, which the navigation reads
    /// from `Cross-Origin-Opener-Policy` and `Cross-Origin-Embedder-Policy`.
    ///
    /// `crossOriginIsolated` and the presence of `SharedArrayBuffer` both follow
    /// it. The navigation calls this before the document's scripts run, so a
    /// script never sees one value and then another.
    pub fn set_cross_origin_isolated(&mut self, isolated: bool) {
        self.ctx
            .set_cross_origin_isolated(&mut self.interp, isolated);
    }

    /// Whether this document is cross-origin isolated.
    pub fn is_cross_origin_isolated(&self) -> bool {
        self.ctx.cross_origin_isolated()
    }

    /// Adopt the document's `Referrer-Policy` for the requests its script
    /// makes (`fetch`). Subresource loads are the broker's job and get the same
    /// policy where the document is loaded.
    pub fn set_referrer_policy(&mut self, policy: swiftforge_origin::ReferrerPolicy) {
        self.referrer_policy_from_header = true;
        self.ctx.set_referrer_policy(policy);
    }

    /// A `<meta name="referrer">` sets the policy only when no response header
    /// carried one. Several such elements are read in tree order, the last one
    /// the engine understands winning, and an unknown `content` leaves the
    /// engine default in place rather than guessing.
    pub fn apply_meta_referrer_policy(&mut self) {
        if self.referrer_policy_from_header {
            return;
        }
        let policy = {
            let d = self.dom.borrow();
            d.descendants(d.root())
                .into_iter()
                .filter_map(|id| {
                    let n = d.node(id);
                    if n.tag() != Some("meta") {
                        return None;
                    }
                    let name = n.attributes().get("name")?;
                    if !name.eq_ignore_ascii_case("referrer") {
                        return None;
                    }
                    let content = n.attributes().get("content")?;
                    swiftforge_origin::ReferrerPolicy::from_header(content)
                })
                .last()
        };
        if let Some(policy) = policy {
            // Straight to the context: a `<meta>` must not make a later header
            // look like it was overridden.
            self.ctx.set_referrer_policy(policy);
        }
    }

    /// The document's current referrer policy, if it named one (tests and
    /// diagnostics; the engine derives the default when this is `None`).
    pub fn referrer_policy(&self) -> Option<swiftforge_origin::ReferrerPolicy> {
        *self.ctx.state.referrer_policy.borrow()
    }

    /// Whether a frame may load `url` under this document's `frame-src`; a
    /// refusal is reported once, on the console.
    pub fn allow_frame(&mut self, url: &str) -> bool {
        if self.is_mixed_content(url) {
            return false;
        }
        let Some(policy) = self.frame_policy.clone() else {
            return true;
        };
        let page_url = self.ctx.state.page_url.borrow().clone();
        if policy.allows_url(url, &page_url) {
            return true;
        }
        self.ctx
            .state
            .console
            .borrow_mut()
            .push(format!("CSP: frame blocked by frame-src ({url})"));
        false
    }

    /// Push a line onto the document's console. Used when a check happens
    /// before the page exists (a stylesheet fetched during navigation).
    pub fn log(&mut self, line: String) {
        self.ctx.state.console.borrow_mut().push(line);
    }

    /// The documents that embed this one, outermost first, plus this document
    /// itself: everything `frame-ancestors` of a frame must allow.
    fn ancestor_chain(&self) -> Vec<String> {
        let mut chain = self.ancestors.clone();
        chain.push(self.ctx.state.page_url.borrow().clone());
        chain
    }

    /// The documents embedding this page (a frame knows its own lineage).
    pub fn set_ancestors(&mut self, ancestors: Vec<String>) {
        self.ancestors = ancestors;
    }

    /// Whether `url` is mixed content for this document: an `https` document
    /// may not load `http` subresources. Reported once per load attempt, and
    /// checked before the policy, because no policy can re-enable it.
    fn is_mixed_content(&mut self, url: &str) -> bool {
        let page_url = self.ctx.state.page_url.borrow().clone();
        if !swiftforge_origin::is_mixed_content(&page_url, url) {
            return false;
        }
        self.ctx.state.console.borrow_mut().push(format!(
            "Mixed content: blocked {url} (loaded by an https document)"
        ));
        true
    }

    /// Whether the document's policy allows inline styles at all: a `<style>`
    /// element or a `style` attribute needs `style-src 'unsafe-inline'`.
    pub fn inline_styles_allowed(&self) -> bool {
        self.style_policy
            .as_ref()
            .map(|policy| policy.allows_inline())
            .unwrap_or(true)
    }

    /// Whether an image may load from `url`; a refusal is reported once.
    pub fn allow_image(&mut self, url: &str) -> bool {
        if self.is_mixed_content(url) {
            return false;
        }
        let page_url = self.ctx.state.page_url.borrow().clone();
        let Some(policy) = self.img_policy.clone() else {
            return true;
        };
        if policy.allows_url(url, &page_url) {
            return true;
        }
        self.ctx.state.console.borrow_mut().push(format!(
            "CSP: image blocked by {} ({url})",
            policy.directive()
        ));
        false
    }

    /// Whether a stylesheet may load from `url`; a refusal is reported once.
    pub fn allow_stylesheet(&mut self, url: &str) -> bool {
        if self.is_mixed_content(url) {
            return false;
        }
        let page_url = self.ctx.state.page_url.borrow().clone();
        let Some(policy) = self.style_policy.clone() else {
            return true;
        };
        if policy.allows_url(url, &page_url) {
            return true;
        }
        self.ctx.state.console.borrow_mut().push(format!(
            "CSP: stylesheet blocked by {} ({url})",
            policy.directive()
        ));
        false
    }

    /// A `<meta http-equiv="Content-Security-Policy">` adds a policy only when no
    /// header carried one.
    pub fn apply_meta_csp(&mut self) {
        if self.csp_from_header {
            return;
        }
        let content = {
            let d = self.dom.borrow();
            d.descendants(d.root()).into_iter().find_map(|id| {
                let n = d.node(id);
                if n.tag() != Some("meta") {
                    return None;
                }
                let equiv = n.attributes().get("http-equiv")?;
                if !equiv.eq_ignore_ascii_case("content-security-policy") {
                    return None;
                }
                n.attributes().get("content").map(|c| c.to_string())
            })
        };
        if let Some(content) = content {
            self.set_csp(&content);
        }
    }

    /// Whether an external script may load under the document's policy (the
    /// embedder's own script fetching asks here, so a blocked script is never
    /// fetched).
    pub fn allow_external_script(&mut self, url: &str) -> bool {
        if self.is_mixed_content(url) {
            return false;
        }
        self.allow_script(NodeId(0), Some(url))
    }

    /// The same for an inline script.
    pub fn allow_inline_script(&mut self) -> bool {
        self.allow_script(NodeId(0), None)
    }

    /// Whether the policy allows an inline script, without reporting anything
    /// (used where a count is taken, so a block is reported once).
    pub fn policy_allows_inline(&self) -> bool {
        self.script_policy
            .as_ref()
            .map(|policy| policy.allows_inline())
            .unwrap_or(true)
    }

    /// Whether a script may run under the document's policy. A blocked script is
    /// reported on the console and never executed.
    fn allow_script(&self, _node: NodeId, external: Option<&str>) -> bool {
        let Some(policy) = &self.script_policy else {
            return true;
        };
        let page_url = self.ctx.state.page_url.borrow().clone();
        let allowed = match external {
            Some(url) => policy.allows_url(url, &page_url),
            None => policy.allows_inline(),
        };
        if !allowed {
            self.ctx.state.console.borrow_mut().push(format!(
                "CSP: script blocked by script-src ({})",
                external.unwrap_or("inline")
            ));
        }
        allowed
    }

    pub fn scripts(&self, base: &str) -> Vec<PageScript> {
        let d = self.dom.borrow();
        d.descendants(d.root())
            .into_iter()
            .filter_map(|id| {
                let n = d.node(id);
                if n.tag() != Some("script") {
                    return None;
                }
                let attrs = n.attributes();
                let ty = attrs.get("type");
                if ty
                    .map(|t| t.eq_ignore_ascii_case("module"))
                    .unwrap_or(false)
                {
                    return None;
                }
                if !ty.map(is_js_mime).unwrap_or(true) {
                    return None;
                }
                match attrs.get("src") {
                    Some(src) if !src.is_empty() => {
                        let url = resolve_url(base, src);
                        if !self.allow_script(id, Some(&url)) {
                            return None;
                        }
                        Some(PageScript {
                            node: id,
                            src: Some(url),
                            inline: None,
                        })
                    }
                    Some(_) => None,
                    None => {
                        if !self.allow_script(id, None) {
                            return None;
                        }
                        Some(PageScript {
                            node: id,
                            src: None,
                            inline: Some(d.text_content(id)),
                        })
                    }
                }
            })
            .collect()
    }

    /// Run the document's classic scripts in order, taking external bodies from
    /// `bodies` (keyed by absolute URL). A missing body is reported and skipped
    /// rather than executed as empty source. Errors are returned in order.
    pub fn run_scripts(
        &mut self,
        bodies: &std::collections::HashMap<String, Vec<u8>>,
        base: &str,
    ) -> Vec<String> {
        let plan = self.scripts(base);
        let mut errors = Vec::new();
        for (i, script) in plan.into_iter().enumerate() {
            let (label, body) = match (&script.src, &script.inline) {
                (Some(url), _) => match bodies.get(url) {
                    Some(bytes) => (url.clone(), String::from_utf8_lossy(bytes).into_owned()),
                    None => {
                        errors.push(format!("script not fetched: {url}"));
                        continue;
                    }
                },
                (None, Some(text)) => (format!("inline#{i}"), text.clone()),
                _ => continue,
            };
            if let Err(e) = self.run_script_as(&body, script.node) {
                errors.push(format!("{label}: {e}"));
            }
        }
        errors
    }

    /// Run `<script type="module">` elements in document order. Each module's
    /// import graph is loaded through the page's fetcher — in an out-of-process
    /// renderer that is the browser, so module fetches are brokered too — and
    /// then evaluated. Errors are returned in order.
    pub fn run_module_scripts(&mut self, base: &str) -> Vec<String> {
        let specs: Vec<(String, Option<String>)> = {
            let d = self.dom.borrow();
            d.descendants(d.root())
                .into_iter()
                .filter_map(|id| {
                    let n = d.node(id);
                    if n.tag() != Some("script") {
                        return None;
                    }
                    let attrs = n.attributes();
                    if !attrs
                        .get("type")
                        .map(|t| t.eq_ignore_ascii_case("module"))
                        .unwrap_or(false)
                    {
                        return None;
                    }
                    Some(match attrs.get("src") {
                        Some(src) if !src.is_empty() => {
                            let url = resolve_url(base, src);
                            if !self.allow_script(id, Some(&url)) {
                                return None;
                            }
                            (url, None)
                        }
                        _ => {
                            if !self.allow_script(id, None) {
                                return None;
                            }
                            (String::new(), Some(d.text_content(id)))
                        }
                    })
                })
                .collect()
        };
        if specs.is_empty() {
            return Vec::new();
        }
        let fetcher = self.ctx.state.fetcher.borrow().clone();
        let Some(fetcher) = fetcher else {
            return vec!["module scripts need a fetcher".to_string()];
        };
        let mut errors = Vec::new();
        for (i, (url, inline)) in specs.into_iter().enumerate() {
            let entry = match inline {
                Some(src) => {
                    let key = format!("{base}#inline-module-{i}");
                    self.register_module(&key, &src);
                    key
                }
                None => url,
            };
            if let Err(e) = crate::navigation::load_module_graph(&mut *self, &*fetcher, &entry, "")
            {
                errors.push(e);
                continue;
            }
            if let Err(e) = self.run_module(&entry) {
                errors.push(format!("{entry}: module error: {e}"));
            }
        }
        errors
    }

    /// Run inline scripts, returning the first error (if any).
    pub fn run_inline_scripts_err(&mut self) -> std::result::Result<(), String> {
        let errors = self.run_inline_scripts();
        errors.into_iter().next().map_or(Ok(()), Err)
    }

    /// Inject author CSS (e.g. from linked stylesheets) as a <style> element so
    /// the cascade applies it. Idempotent per call (appends one style node).
    pub fn add_author_css(&mut self, css: &str) {
        let style = self.dom.borrow_mut().create_element("style");
        let text = self.dom.borrow_mut().create_text(css);
        self.dom.borrow_mut().append(style, text);
        // Append into <head> if present, else the root.
        let head = {
            let d = self.dom.borrow();
            d.descendants(d.root())
                .into_iter()
                .find(|&id| d.node(id).tag() == Some("head"))
        };
        let parent = head.unwrap_or_else(|| self.dom.borrow().root());
        self.dom.borrow_mut().append(parent, style);
    }

    /// Dispatch a DOM event to a node id (for host-driven input).
    ///
    /// The handler runs to its first `await` and returns: it must not pump the
    /// host loop to completion, or a click that starts a long job (Speedometer's
    /// Start Test) would run the whole job inside the click. The work resumes at
    /// the following frames.
    pub fn dispatch(&mut self, node: u32, event_type: &str) {
        let previous = self.interp.pump_host_on_await;
        let previous_deadline = self.interp.microtask_deadline;
        self.interp.pump_host_on_await = false;
        self.interp.microtask_deadline =
            Some(std::time::Instant::now() + std::time::Duration::from_millis(8));
        EventLoop::dispatch(
            &mut self.interp,
            &self.ctx,
            swiftforge_dom::NodeId(node),
            event_type,
        );
        self.interp.pump_host_on_await = previous;
        self.interp.microtask_deadline = previous_deadline;
    }

    /// Dispatch an event carrying string fields, so a handler sees
    /// `event.key` on a key event.
    fn dispatch_with(&mut self, node: u32, event_type: &str, fields: &[(&str, &str)]) {
        EventLoop::dispatch_with(
            &mut self.interp,
            &self.ctx,
            swiftforge_dom::NodeId(node),
            event_type,
            fields,
        );
    }

    pub fn set_viewport(&mut self, viewport: Viewport) {
        self.viewport = viewport;
        self.ctx.set_viewport(viewport.width, viewport.height);
    }

    pub fn dom(&self) -> Rc<RefCell<Document>> {
        self.dom.clone()
    }

    /// Evaluate a module by specifier (its source was registered).
    pub fn run_module(&mut self, spec: &str) -> std::result::Result<Value, String> {
        let source = self
            .ctx
            .state
            .modules
            .borrow()
            .get(spec)
            .cloned()
            .ok_or_else(|| format!("module not registered: {spec}"))?;
        // Expose `document.currentScript` as the <script src> element being
        // evaluated (webpack/Next.js read `currentScript.src` to derive the
        // public path for dynamic chunk loading).
        let script_id = {
            let d = self.dom.borrow();
            d.descendants(d.root()).into_iter().find(|&id| {
                d.node(id).tag() == Some("script")
                    && d.node(id)
                        .attributes()
                        .get("src")
                        .map(|s| s == spec || spec.ends_with(&*s))
                        .unwrap_or(false)
            })
        };
        if std::env::var("SF_DEBUG_CSCRIPT").is_ok() {
            eprintln!("run_module spec={} script_id={:?}", spec, script_id);
        }
        if let Some(id) = script_id {
            self.ctx.state.current_script.set(Some(id));
        }
        // Evaluate through the module cache (in the module's own scope) so a
        // later `import` of the same URL reuses this namespace instead of
        // re-running the module — which would fire side effects such as
        // `hydrateRoot` a second time and break hydration.
        //
        // Use the event loop (not a bare `interp.run`) so timers scheduled by
        // the module — e.g. React's scheduler defers rendering through
        // `setTimeout` when `MessageChannel` is unavailable — actually fire.
        let r = EventLoop::run_module_source(&mut self.interp, &self.ctx, &source, spec);
        self.ctx.state.current_script.set(None);
        r.map_err(|e| e.to_string())
    }

    /// Register a module source for ES `import` resolution.
    /// A cheap structural fingerprint of the document. Comparing it across an
    /// event tells the host whether a re-render is needed at all: a click on
    /// static content usually changes nothing, and a full pipeline run costs
    /// ~70 ms on a real page.
    pub fn dom_signature(&self) -> u64 {
        let d = self.dom.borrow();
        let mut h: u64 = 0xcbf29ce484222325;
        let mut mix = |bytes: &[u8]| {
            for b in bytes {
                h ^= *b as u64;
                h = h.wrapping_mul(0x100000001b3);
            }
        };
        for id in d.descendants(d.root()) {
            let n = d.node(id);
            mix(&id.0.to_le_bytes());
            if let Some(t) = n.tag() {
                mix(t.as_bytes());
            }
            for (k, v) in n.attributes().iter() {
                mix(k.as_bytes());
                mix(v.as_bytes());
            }
            if let Some(t) = n.text() {
                mix(t.as_bytes());
            }
        }
        // A frame's document is part of this page's rendered output: a change
        // inside a frame must count as a change here, or a click (or timer)
        // that only touched the frame would not repaint.
        for frame in self.frames.values() {
            mix(&frame.page.dom_signature().to_le_bytes());
        }
        h
    }

    /// Whether a module source is already registered (fetched).
    pub fn has_module(&self, spec: &str) -> bool {
        self.ctx.state.modules.borrow().contains_key(spec)
    }

    pub fn register_module(&mut self, spec: &str, source: &str) {
        self.ctx
            .state
            .modules
            .borrow_mut()
            .insert(spec.to_string(), source.to_string());
    }

    /// The tree a hit test reads: the frame the user sees, which is the layout
    /// with every scroll container's offset applied. `painted_layout` is only
    /// built when something is scrolled, so an unscrolled page reads `layout`.
    fn hit_root(&self) -> Option<&LayoutBox> {
        self.painted_layout.as_ref().or(self.layout.as_ref())
    }

    /// The innermost element under a viewport point (CSS px), if any.
    fn element_at(&self, x: f32, y: f32) -> Option<NodeId> {
        let root = self.hit_root()?;
        let mut best: Option<(usize, bool, NodeId)> = None;
        hit_test(root, x, y, self.scroll_y, 0, false, None, &mut best);
        best.map(|(_, _, node)| node)
    }

    /// The element under the pointer and its ancestors, innermost first, as
    /// `:hover` should match them.
    fn hover_chain(&self) -> Option<Vec<NodeId>> {
        ancestor_chain(&self.dom.borrow(), self.hover_node?)
    }

    /// The chain `:focus` and `:focus-within` match: the element the last click
    /// focused, then its ancestors.
    fn focus_chain(&self) -> Option<Vec<NodeId>> {
        ancestor_chain(&self.dom.borrow(), self.focus?)
    }

    /// Move the pointer to a viewport point (CSS px): the element under it and
    /// its ancestors match `:hover`, and a change repaints. Returns whether the
    /// page changed (a repaint is waiting to be picked up).
    pub fn set_hover_at(&mut self, x: f32, y: f32) -> bool {
        if self.hit_root().is_none() {
            return false;
        }
        let node = self.element_at(x, y);
        if node == self.hover_node {
            return false;
        }
        self.hover_node = node;
        self.render();
        true
    }

    /// The link at a viewport point (CSS px), if any, without clicking it: the
    /// resolved URL, the policy it names and its target. Hit-tests the last
    /// layout only, so a hover preview costs no render.
    pub fn link_at(&self, x: f32, y: f32) -> Option<LinkHit> {
        let node = self.element_at(x, y)?;
        let (_, href, no_referrer, target) = self.anchor_for(node)?;
        Some(LinkHit {
            url: self.resolve_href(&href)?,
            no_referrer,
            target,
        })
    }

    /// The link at a viewport point (CSS px), if any. Hit-tests the last
    /// layout, dispatches a `click` on the innermost element there (which
    /// bubbles to JS handlers), and returns the resolved URL of the nearest
    /// ancestor `<a href>` — `None` when the click was not on a link.
    ///
    /// A click inside an `<iframe>` is delivered to the frame's own document at
    /// frame-local coordinates, and a link there navigates **the frame**, never
    /// the top document (so this returns `None` for it).
    pub fn click_at(&mut self, x: f32, y: f32) -> Option<String> {
        // Layout coordinates are document coordinates; the point is in the
        // viewport, so `element_at` adds the scroll offset.
        // A click on empty page area hits no box, but it still takes focus away
        // from whatever had it, as in a browser.
        let Some(node) = self.element_at(x, y) else {
            self.focus = None;
            return None;
        };
        // The click moves focus the way a browser does: a form control or a link
        // takes it, anything else clears it.
        let tag = self.dom.borrow().node(node).tag().map(|t| t.to_string());
        self.focus = matches!(
            tag.as_deref(),
            Some("input") | Some("textarea") | Some("button") | Some("a")
        )
        .then_some(node);
        if tag.as_deref() == Some("iframe") {
            let frame_rect = self.hit_root().and_then(|root| find_box(root, node)).map(|b| b.rect);
            if let Some(rect) = frame_rect {
                let local_x = x - rect.x;
                let local_y = y + self.scroll_y - rect.y;
                if local_x >= 0.0
                    && local_y >= 0.0
                    && local_x <= rect.width
                    && local_y <= rect.height
                {
                    let followed = self.frames.get_mut(&node).and_then(|frame| {
                        let url = frame.page.click_at(local_x, local_y)?;
                        Some((url, frame.page.take_link_noreferrer()))
                    });
                    if let Some((url, no_referrer)) = followed {
                        self.navigate_frame(node, url, no_referrer);
                    }
                    return None;
                }
            }
        }
        self.dispatch(node.0, "click");
        // A submit control sends its form: the same request `form.submit()`
        // makes, so the browser loads it (a frame in its own process).
        if self.is_submit_control(node) {
            if let Some(form) = self.form_of(node) {
                self.submit_form_from(form, Some(node));
                return None;
            }
        }
        let (_, href, no_referrer, target) = self.anchor_for(node)?;
        // A top-level link is loaded by the embedder, which can read these
        // through `take_link_noreferrer` and `take_link_target`.
        self.link_no_referrer = no_referrer;
        self.link_target = target;
        self.resolve_href(&href)
    }

    /// Submit `form` (a click on its submit button, Enter in a field, or a
    /// script): the request is recorded exactly as `location.assign` records
    /// one, so the embedder loads it. Returns whether it asked for anything.
    pub fn submit_form(&mut self, form: NodeId) -> bool {
        self.submit_form_from(form, None)
    }

    /// Submit `form` with `submitter` as the button that was pressed (a submit
    /// button only sends its own name and value when it is the one pressed).
    fn submit_form_from(&mut self, form: NodeId, submitter: Option<NodeId>) -> bool {
        let before = self.ctx.state.pending_navigation.borrow().clone();
        swiftforge_webapi::forms::submit_from(&self.dom, &self.ctx.state, form, submitter);
        self.ctx.state.pending_navigation.borrow().clone() != before
    }

    /// The `<form>` a control belongs to, if any.
    fn form_of(&self, node: NodeId) -> Option<NodeId> {
        let d = self.dom.borrow();
        let mut cur = d.node(node).parent();
        while let Some(p) = cur {
            let n = d.node(p);
            if n.tag() == Some("form") {
                return Some(p);
            }
            cur = n.parent();
        }
        None
    }

    /// Whether a click on `node` submits its form: a submit button, or a
    /// `<button>` whose type is absent (its default) or `submit`.
    fn is_submit_control(&self, node: NodeId) -> bool {
        let d = self.dom.borrow();
        let n = d.node(node);
        match n.tag() {
            Some("button") => !matches!(n.attributes().get("type"), Some("button") | Some("reset")),
            Some("input") => matches!(n.attributes().get("type"), Some("submit") | Some("image")),
            _ => false,
        }
    }

    /// Deliver one key to the focused element, as a browser does: `keydown`
    /// first, then the edit a text control makes of it (a printable character
    /// is inserted, `Backspace` deletes one, `Enter` fires `change`). Returns
    /// whether a text control took the key, so the shell knows the page consumed
    /// it.
    pub fn key(&mut self, key: &str) -> bool {
        let Some(node) = self.focus else {
            return false;
        };
        let tag = self.dom.borrow().node(node).tag().map(|t| t.to_string());
        if tag.as_deref().is_none() {
            return false;
        }
        self.dispatch_with(node.0, "keydown", &[("key", key)]);
        if !matches!(tag.as_deref(), Some("input") | Some("textarea")) {
            return false;
        }
        let current = self
            .dom
            .borrow()
            .node(node)
            .attributes()
            .get("value")
            .unwrap_or("")
            .to_string();
        if key == "Enter" {
            // Enter in a textarea is a newline; in a field it submits the form.
            if tag.as_deref() == Some("textarea") {
                let next = format!("{current}\n");
                self.dom
                    .borrow_mut()
                    .node_mut(node)
                    .attributes_mut()
                    .set("value".into(), next);
                self.dispatch(node.0, "input");
                return true;
            }
            self.dispatch(node.0, "change");
            if let Some(form) = self.form_of(node) {
                self.submit_form(form);
            }
            return true;
        }
        let next = match key {
            "Backspace" => {
                let mut s = current.clone();
                s.pop();
                s
            }
            other if other.chars().count() == 1 => format!("{current}{other}"),
            // Named keys (arrows, modifiers, Escape) change no text.
            _ => current.clone(),
        };
        if next != current {
            self.dom
                .borrow_mut()
                .node_mut(node)
                .attributes_mut()
                .set("value".into(), next);
            self.dispatch(node.0, "input");
        }
        true
    }

    /// The URL the document's script asked to navigate to (`location.assign`,
    /// `replace`, `reload`), resolved against the page's own URL, if any.
    ///
    /// The embedder owns navigation: the renderer reports it, and the browser
    /// loads the new document — a frame in its own process.
    pub fn take_navigation(&mut self) -> Option<swiftforge_webapi::NavigationRequest> {
        let mut nav = self.ctx.state.pending_navigation.borrow_mut().take()?;
        let base = self.ctx.state.page_url.borrow().clone();
        // `location.reload()` names the current URL; loading it again is the
        // whole point, so a same-URL navigation is not filtered out here.
        nav.url = resolve_url(&base, &nav.url);
        Some(nav)
    }

    /// Load `url` into the frame at `node` (a link followed inside the frame),
    /// through the page's fetcher, and keep its new document.
    fn navigate_frame(&mut self, node: NodeId, url: String, no_referrer: bool) -> bool {
        let Some(fetcher) = self.ctx.state.fetcher.borrow().clone() else {
            return false;
        };
        let viewport = match self.frames.get(&node) {
            Some(frame) => frame.page.viewport(),
            None => return false,
        };
        // The link's `rel="noreferrer"` is a policy for this one navigation;
        // the broker still decides every other identity header.
        let referrer_policy = no_referrer.then_some(swiftforge_origin::ReferrerPolicy::NoReferrer);
        let Ok(response) = fetcher.fetch_with_referrer_policy(
            &url,
            swiftforge_net::RedirectPolicy::default(),
            referrer_policy,
        ) else {
            return false;
        };
        // `frame-ancestors`: the frame's new document may refuse this page — or
        // anything framing it.
        let chain = self.ancestor_chain();
        let ancestors: Vec<&str> = chain.iter().map(|url| url.as_str()).collect();
        if let Some(policy) =
            swiftforge_net::csp::framing_refused(&response.headers, &ancestors, &url)
        {
            self.ctx.state.console.borrow_mut().push(format!(
                "frame {url}: refused to be framed (Content-Security-Policy: {policy})"
            ));
            return false;
        }
        let resource = response.into_resource();
        let html = resource.text();
        let final_url = resource.url;
        let mut page = InteractivePage::new(&html, viewport);
        page.frame_depth = self.frame_depth + 1;
        page.set_prefers_dark(self.prefers_dark);
        page.set_ancestors(chain);
        page.set_page_url(final_url.clone());
        page.set_fetcher(fetcher.clone());
        page.load_linked_stylesheets(&*fetcher, &final_url);
        page.run_frame_scripts(Some(&*fetcher), &final_url);
        if self.step_budget > 0 {
            page.set_step_budget(self.step_budget);
        }
        page.render();
        let signature = page.dom_signature();
        // A new document is a new paint even when it lands on the same node:
        // the version must move on, or the parent's diff keeps the old pixels.
        let version = self.frames.get(&node).map_or(1, |f| f.version + 1);
        self.frames.insert(
            node,
            FrameDoc {
                page,
                url: final_url,
                signature,
                version,
            },
        );
        true
    }

    /// The nearest `<a href>` ancestor of `node` (or `node` itself): its href,
    /// whether it asked for `rel="noreferrer"`, and its `target`.
    fn anchor_for(&self, node: NodeId) -> Option<(NodeId, String, bool, Option<String>)> {
        let d = self.dom.borrow();
        let mut cur = Some(node);
        while let Some(id) = cur {
            let n = d.node(id);
            if n.tag() == Some("a") {
                if let Some(href) = n.attributes().get("href") {
                    if !href.trim().is_empty() {
                        let attrs = n.attributes();
                        let no_referrer = attrs
                            .get("rel")
                            .map(|rel| {
                                rel.split_whitespace()
                                    .any(|token| token.eq_ignore_ascii_case("noreferrer"))
                            })
                            .unwrap_or(false);
                        let target = attrs
                            .get("target")
                            .map(|t| t.trim().to_string())
                            .filter(|t| !t.is_empty());
                        return Some((id, href.to_string(), no_referrer, target));
                    }
                }
            }
            cur = n.parent();
        }
        None
    }

    /// Whether the link the last click followed asked for `rel="noreferrer"`,
    /// cleared by the read so a later click starts from `false`.
    pub fn take_link_noreferrer(&mut self) -> bool {
        std::mem::take(&mut self.link_no_referrer)
    }

    /// The `target` the link the last click followed named, cleared by the read
    /// so a later click starts from `None`.
    pub fn take_link_target(&mut self) -> Option<String> {
        self.link_target.take()
    }

    /// Resolve a link target against the page URL. In-page fragments and
    /// non-navigating schemes yield `None`.
    fn resolve_href(&self, href: &str) -> Option<String> {
        let href = href.trim();
        if href.is_empty() || href.starts_with('#') {
            return None;
        }
        let lower = href.to_ascii_lowercase();
        for scheme in ["javascript:", "mailto:", "tel:", "data:"] {
            if lower.starts_with(scheme) {
                return None;
            }
        }
        let base = self.ctx.state.page_url.borrow().clone();
        if let Ok(base_url) = url::Url::parse(&base) {
            if let Ok(u) = base_url.join(href) {
                return Some(u.to_string());
            }
        }
        Some(href.to_string())
    }

    /// Set the document's absolute URL (for resolving relative fetch/import).
    pub fn set_page_url(&mut self, url: String) {
        self.ctx.set_page_url(url);
    }

    /// The number of `<iframe>` documents this page has rendered.
    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    /// The nested page of an `<iframe>` node, once it has loaded.
    pub fn frame_document(&self, node: NodeId) -> Option<&InteractivePage> {
        self.frames.get(&node).map(|frame| &frame.page)
    }

    /// The URL a rendered frame document came from (the parent's URL for
    /// `srcdoc`).
    pub fn frame_url(&self, node: NodeId) -> Option<&str> {
        self.frames.get(&node).map(|frame| frame.url.as_str())
    }

    /// The first nested frame page, for tests and diagnostics.
    pub fn first_frame(&self) -> Option<&InteractivePage> {
        self.frames.values().next().map(|frame| &frame.page)
    }

    /// The node of the first rendered `<iframe>`, for tests and diagnostics.
    pub fn first_frame_node(&self) -> Option<NodeId> {
        self.frames.keys().next().copied()
    }

    /// Whether frames from another site are rendered in another process. When
    /// on, this page paints nothing in their box and reports them through
    /// [`Self::isolated_frames`]; same-site frames and `srcdoc` stay here.
    pub fn set_isolate_cross_site_frames(&mut self, on: bool) {
        self.isolate_cross_site_frames = on;
    }

    /// Tell this document which colour scheme the host uses: the cascade reads
    /// it for `prefers-color-scheme` and its `matchMedia` answers with it.
    /// Frames follow the page, so an embedder sets it once per page. The next
    /// `render` repaints with the new scheme.
    pub fn set_prefers_dark(&mut self, dark: bool) {
        self.prefers_dark = dark;
        self.ctx.set_prefers_dark(dark);
        for frame in self.frames.values_mut() {
            frame.page.set_prefers_dark(dark);
        }
    }

    /// Cross-site frames of the last render, in viewport coordinates.
    pub fn isolated_frames(&self) -> &[IsolatedFrame] {
        &self.isolated_frames
    }

    /// The nested page of an `<iframe>` node, for scripted tests and
    /// diagnostics that need to change the frame's document.
    pub fn frame_document_mut(&mut self, node: NodeId) -> Option<&mut InteractivePage> {
        self.frames.get_mut(&node).map(|frame| &mut frame.page)
    }

    /// Fetch and render the document of every `<iframe>` box in `root` that has
    /// none yet.
    ///
    /// A frame is an ordinary page: its own DOM, JS context and viewport, sized
    /// to its box so the content is clipped by construction. It shares the
    /// parent's fetcher — in the renderer process that is the browser, so the
    /// frame document and its subresources are brokered like everything else —
    /// and the parent's script budget. `srcdoc` needs no fetch.
    fn sync_frames(&mut self, root: &swiftforge_layout::LayoutBox) {
        self.isolated_frames.clear();
        if self.frame_depth >= MAX_FRAME_DEPTH {
            return;
        }
        let mut boxes: Vec<(NodeId, f32, f32, f32, f32, String)> = Vec::new();
        let mut stack = vec![root];
        while let Some(b) = stack.pop() {
            if b.kind == swiftforge_layout::BoxKind::Frame {
                let r = b.rect;
                boxes.push((b.node, r.x, r.y, r.width, r.height, b.frame_src.clone()));
            }
            for child in &b.children {
                stack.push(child);
            }
        }
        if boxes.is_empty() {
            return;
        }
        let fetcher = self.ctx.state.fetcher.borrow().clone();
        let base = self.ctx.state.page_url.borrow().clone();
        let page_site = swiftforge_origin::Site::from_url_str(&base);
        for (node, box_x, box_y, width, height, src) in boxes {
            let srcdoc = {
                let d = self.dom.borrow();
                d.node(node)
                    .attributes()
                    .get("srcdoc")
                    .map(|s| s.to_string())
            };
            // A frame from another site is not this page's to render: report
            // its box and leave the document to a process of its own.
            if self.isolate_cross_site_frames && srcdoc.is_none() && !src.trim().is_empty() {
                let url = resolve_url(&base, &src);
                if !self.allow_frame(&url) {
                    continue;
                }
                let isolated = match (&page_site, swiftforge_origin::Site::from_url_str(&url)) {
                    (Some(here), Some(there)) => here != &there,
                    // An opaque frame URL is not network content this page can
                    // show; leave it to the browser too.
                    _ => true,
                };
                if isolated {
                    if self.isolated_frames.len() < MAX_FRAMES {
                        self.frames.remove(&node);
                        self.isolated_frames.push(IsolatedFrame {
                            node,
                            url,
                            x: box_x,
                            y: box_y,
                            width,
                            height,
                        });
                    }
                    continue;
                }
            }
            // `frame-src` governs a frame this page renders itself too.
            if srcdoc.is_none() && !src.trim().is_empty() {
                let url = resolve_url(&base, &src);
                if !self.allow_frame(&url) {
                    continue;
                }
            }
            if self.frames.len() >= MAX_FRAMES {
                break;
            }
            let viewport = Viewport {
                width: width.max(1.0),
                height: height.max(1.0),
            };
            // An existing frame is repainted only when its box changed size or
            // its document changed (a handler ran, a timer fired, a link was
            // followed). A static frame costs nothing on a parent repaint.
            if let Some(frame) = self.frames.get_mut(&node) {
                let resized = frame.page.viewport() != viewport;
                if resized {
                    frame.page.set_viewport(viewport);
                }
                // A frame that still has work queued (an animation frame) gets
                // a frame boundary too, or its callbacks would never run.
                if resized || frame.page.dom_signature() != frame.signature || frame.page.has_animations() {
                    frame.page.render();
                    frame.signature = frame.page.dom_signature();
                    frame.version += 1;
                }
                continue;
            }
            let (url, html) = match srcdoc {
                Some(html) => (base.clone(), html),
                None if !src.trim().is_empty() => {
                    // No fetcher means no network: leave the frame blank instead
                    // of rendering a document nobody fetched.
                    let Some(fetcher) = fetcher.clone() else {
                        continue;
                    };
                    let url = resolve_url(&base, &src);
                    match fetcher.fetch(&url, swiftforge_net::RedirectPolicy::default()) {
                        Ok(response) => {
                            // `frame-ancestors`: the frame may refuse this page
                            // or anything framing it.
                            let chain = self.ancestor_chain();
                            let ancestors: Vec<&str> =
                                chain.iter().map(|url| url.as_str()).collect();
                            if let Some(policy) = swiftforge_net::csp::framing_refused(
                                &response.headers,
                                &ancestors,
                                &url,
                            ) {
                                self.ctx.state.console.borrow_mut().push(format!(
                                    "frame {url}: refused to be framed (Content-Security-Policy: {policy})"
                                ));
                                continue;
                            }
                            let resource = response.into_resource();
                            let text = resource.text();
                            (resource.url, text)
                        }
                        Err(_) => continue,
                    }
                }
                _ => continue,
            };
            let mut page = InteractivePage::new(&html, viewport);
            page.frame_depth = self.frame_depth + 1;
            page.set_prefers_dark(self.prefers_dark);
            page.set_ancestors(self.ancestor_chain());
            page.set_page_url(url.clone());
            match fetcher.clone() {
                Some(fetcher) => {
                    page.set_fetcher(fetcher.clone());
                    page.load_linked_stylesheets(&*fetcher, &url);
                    page.run_frame_scripts(Some(&*fetcher), &url);
                }
                // A `srcdoc` frame needs no network, but its inline scripts
                // are still its own and must run.
                None => page.run_frame_scripts(None, &url),
            }
            if self.step_budget > 0 {
                page.set_step_budget(self.step_budget);
            }
            page.render();
            let signature = page.dom_signature();
            // The frame shares this page's thread, so this page's pump drives
            // the frame's timers and animation frames. A reloaded frame replaces
            // its predecessor's loop.
            let child_state = page.ctx.state.clone();
            {
                let mut children = self.ctx.state.child_loops.borrow_mut();
                if let Some(old) = self.frames.get(&node) {
                    let stale = old.page.ctx.state.clone();
                    children.retain(|c| !Rc::ptr_eq(c, &stale));
                }
                children.push(child_state);
            }
            self.frames.insert(
                node,
                FrameDoc {
                    page,
                    url,
                    signature,
                    version: 1,
                },
            );
        }
    }

    /// Apply a frame document's `<link rel=stylesheet>` sheets. Frames do not go
    /// through `navigate`, so nobody else fetches these for them.
    fn load_linked_stylesheets(&mut self, fetcher: &dyn swiftforge_net::Fetcher, base: &str) {
        let hrefs: Vec<String> = {
            let d = self.dom.borrow();
            d.descendants(d.root())
                .into_iter()
                .filter_map(|id| {
                    let n = d.node(id);
                    if n.tag() != Some("link") {
                        return None;
                    }
                    let attrs = n.attributes();
                    let is_sheet = attrs
                        .get("rel")
                        .map(|rel| {
                            rel.split_whitespace()
                                .any(|t| t.eq_ignore_ascii_case("stylesheet"))
                        })
                        .unwrap_or(false);
                    if !is_sheet {
                        return None;
                    }
                    attrs.get("href").map(|href| href.to_string())
                })
                .collect()
        };
        let mut css = String::new();
        for href in hrefs {
            let url = resolve_url(base, &href);
            if !self.allow_stylesheet(&url) {
                continue;
            }
            if let Ok(response) = fetcher.fetch(&url, swiftforge_net::RedirectPolicy::default()) {
                css.push_str(&response.into_resource().text());
                css.push('\n');
            }
        }
        if !css.is_empty() {
            self.add_author_css(&css);
        }
    }

    /// Fetch and run a frame document's scripts. A frame's scripts are found by
    /// walking its own document, not the parent's; errors do not stop the frame
    /// from painting.
    fn run_frame_scripts(&mut self, fetcher: Option<&dyn swiftforge_net::Fetcher>, base: &str) {
        let plan = self.scripts(base);
        let mut bodies = HashMap::new();
        if let Some(fetcher) = fetcher {
            for script in &plan {
                if let Some(url) = &script.src {
                    if let Ok(response) =
                        fetcher.fetch(url, swiftforge_net::RedirectPolicy::default())
                    {
                        bodies.insert(url.clone(), response.into_resource().body);
                    }
                }
            }
        }
        let errors = self.run_scripts(&bodies, base);
        // A frame document is a document like any other: its scripts have run,
        // so it now gets `DOMContentLoaded` (at the document, bubbling) and the
        // window's `load`. Pages bootstrap from these; a frame that never fires
        // them leaves framework apps unstarted.
        self.fire_load_events();
        if std::env::var("SF_DEBUG_FRAMES").is_ok() {
            eprintln!("frame {}: {} scripts, errors={errors:?}", base, plan.len());
        }
    }

    /// Rendered frame pixels, keyed by iframe node, for the display list.
    fn frame_paints(&self) -> HashMap<u32, FramePaint> {
        let mut out = HashMap::new();
        for (node, frame) in &self.frames {
            if let Some(canvas) = frame.page.canvas() {
                out.insert(
                    node.0,
                    FramePaint {
                        pixels: canvas.pixels.clone(),
                        width: canvas.width as u32,
                        height: canvas.height as u32,
                    },
                );
            }
        }
        out
    }

    /// The four stages of the last render.
    pub fn last_frame_stages(&self) -> FrameStages {
        self.frame_stages
    }

    /// The device-pixel region the last render actually repainted.
    ///
    /// `None` means the frame took the full path (first frame, resize, zoom, a
    /// scrolled document) or that nothing changed at all. Anything else is the
    /// region the display-list diff narrowed the work to, once `damage` clipped
    /// it to the canvas.
    pub fn last_damage(&self) -> Option<Rect> {
        self.frame_damage
    }

    /// Recompute styles, layout, display list and pixels from the current DOM.
    pub fn render(&mut self) -> &Canvas {
        let mut marks = [std::time::Instant::now(); 5];
        // The frame this one replaces: a change that stays local is repainted
        // over its pixels instead of starting from an empty canvas.
        let previous_canvas = self.last_canvas.take();
        let previous_list = self.display_list.take();
        let previous_keys = std::mem::take(&mut self.display_keys);
        // A frame ends the load's pumping: hand the document a fresh timer
        // allowance, so a page that stays up keeps its animations and handlers
        // instead of running dry once the load has spent its thousand fires.
        self.ctx.renew_pump_allowance();
        // A frame boundary: run the `requestAnimationFrame` callbacks queued for
        // it before the cascade, so what they changed is what gets painted.
        self.run_animation_frame();
        swiftforge_css::set_anim_time(self.created.elapsed().as_secs_f64() as f32 * 1000.0);
        // `:hover` is a property of the document being cascaded, so the chain is
        // rebuilt from this page's DOM on every render rather than left behind
        // by whichever page rendered last.
        swiftforge_css::set_hover_chain(self.hover_chain());
        // Focus is a document property too, and the click that moved it may have
        // changed which `:focus` / `:focus-within` rules apply.
        swiftforge_css::set_focus_chain(self.focus_chain());
        // `style-src` without `'unsafe-inline'` suppresses `style` attributes;
        // `<style>` elements are skipped by `collect_css`.
        swiftforge_css::set_inline_styles(self.inline_styles_allowed());
        let css = self.collect_css();
        let sheet = match self.sheet_cache.take() {
            Some((text, sheet)) if text == css => sheet,
            _ => parse_stylesheet(&css),
        };
        let mut media =
            swiftforge_css::MediaContext::screen(self.viewport.width, self.viewport.height);
        media.prefers_dark = self.prefers_dark;
        let styles = {
            let d = self.dom.borrow();
            swiftforge_css::cascade_with_media(&d, &sheet, &media)
        };
        // The canvas takes the root element's background, or the body's when the
        // root has none. A browser paints it over the whole viewport, so a body
        // shorter than the window does not leave white under its content.
        self.canvas_background = canvas_background_color(&self.dom.borrow(), &styles);
        // Hosts re-run this (expensive) pipeline on a timer only while
        // something actually animates.
        self.has_animations = styles.values().any(|s| s.get("animation-name").is_some());
        marks[1] = std::time::Instant::now();
        // Give <img> elements their intrinsic decoded size when the author did
        // not specify width/height, so a small icon is not stretched to the
        // container width (which produced a large black square).
        {
            let cache = swiftforge_render::image_cache();
            let cache = cache.lock().unwrap();
            let mut d = self.dom.borrow_mut();
            let ids: Vec<_> = d.descendants(d.root());
            for id in ids {
                if d.node(id).tag() != Some("img") {
                    continue;
                }
                let (src, has_w, has_h) = {
                    let n = d.node(id);
                    let a = n.attributes();
                    (
                        a.get("src").map(|s| s.to_string()),
                        a.contains("width"),
                        a.contains("height"),
                    )
                };
                let src = match src {
                    Some(s) => s,
                    None => continue,
                };
                if has_w && has_h {
                    continue;
                }
                if let Some((w, h, _)) = cache.get(&src) {
                    let n = d.node_mut(id);
                    if !has_w {
                        n.attributes_mut().set("width".to_string(), w.to_string());
                    }
                    if !has_h {
                        n.attributes_mut().set("height".to_string(), h.to_string());
                    }
                }
            }
        }
        let mut root = {
            let d = self.dom.borrow();
            layout_document_in_viewport(&d, &styles, self.viewport.width, self.viewport.height)
        };
        // Cache inline SVG as rendered images, keyed by the serialized markup:
        // the layout's `__inline_svg_<node>` key is per document, so two pages
        // in one process (or two tests) would read each other's image, and a
        // key minted per render would grow the cache on every re-render.
        {
            let d = self.dom.borrow();
            for id in d.descendants(d.root()) {
                if d.node(id).tag() == Some("svg") {
                    let xml = serialize_svg(&d, id);
                    let key = inline_svg_key(&xml);
                    let _ = swiftforge_render::cache_image(&key, xml.as_bytes());
                    retarget_image_src(&mut root, id, &key);
                }
            }
        }
        self.layout = Some(root.clone());
        // A scroll container paints its content at its own offset and clips the
        // rest, which the document-scroll translation cannot express: the frame
        // paints a copy of the tree with those offsets applied. `layout` keeps
        // the unscrolled geometry the extent is measured from. The copy is a
        // local until the frame is built, so painting borrows no field.
        let scrolled_layout = if self.scroll_offsets.is_empty() {
            None
        } else {
            let mut scrolled = root.clone();
            crate::scroll::apply_scroll_offsets(&mut scrolled, &self.scroll_offsets);
            Some(scrolled)
        };
        let painted = scrolled_layout.as_ref().unwrap_or(&root);
        marks[2] = std::time::Instant::now();
        // Observers take their geometry from this frame and no other: publish
        // its boxes here, instead of letting the web API lay the document out a
        // second time (which would miss this cascade's CSP `style-src` policy,
        // external sheets and `matchMedia` decisions, and report rectangles no
        // one painted).
        self.layout_revision += 1;
        self.publish_layout_snapshot(self.layout_revision);
        // Nested documents first: they are laid out at their box size, and the
        // display list composites their pixels in tree order below.
        self.sync_frames(&root);
        let mut list = build_display_list_with(painted, &self.frame_paints());
        let mut keys = vec![0u64; list.items.len()];
        // Emit images from <img> elements backed by cached decoded RGBA.
        add_image_paints(painted, &mut list, &mut keys);
        // Canvas pixels come from the document's own contexts, so each op is
        // keyed by the version of the drawing state it was painted from.
        let canvases = self.ctx.canvas_snapshots();
        add_canvas_paints(painted, &mut list, &mut keys, &canvases);
        // The frame is built: keep the tree it painted so a hit test reads what
        // is on screen (`hit_root`), not the unscrolled geometry.
        self.painted_layout = scrolled_layout;
        // A frame's pixels are an image op like any other, and the diff compares
        // image ops by key. Without one, a repaint inside a frame would compare
        // equal to the previous frame and the page would keep the old pixels.
        for (i, item) in list.items.iter().enumerate() {
            if let swiftforge_display::Paint::Image {
                img_width,
                img_height,
                pixels,
                ..
            } = &item.paint
            {
                if let Some(frame) = self.frames.get(&NodeId(item.node)) {
                    keys[i] = image_key(
                        &format!("__frame_{}:{}", item.node, frame.version),
                        *img_width,
                        *img_height,
                        pixels.len(),
                    );
                }
            }
        }
        debug_assert_eq!(
            keys.len(),
            list.items.len(),
            "every op needs its key: the diff reads them by index"
        );
        self.display_items = list.items.len();
        // Full content height drives the host scroll range; never smaller than
        // the viewport (so there is nothing to scroll when content fits).
        self.content_height = list.content_bottom().max(self.viewport.height);
        // Keep the laid-out list around: scrolling only translates it, so it
        // can be re-rasterized without re-parsing CSS, re-running the cascade
        // or re-laying out (where nearly all of a real page's render time goes).
        self.list_viewport = (self.viewport.width as usize, self.viewport.height as usize);
        self.list_scroll = 0.0;
        self.sheet_cache = Some((css, sheet));
        self.scroll_pending = 0.0;
        let scale = self.device_scale;
        let (pw, ph) = (
            (self.viewport.width * scale).round() as usize,
            (self.viewport.height * scale).round() as usize,
        );
        let ms = |a: std::time::Instant, b: std::time::Instant| {
            b.duration_since(a).as_secs_f64() * 1000.0
        };
        // A frame that is the previous one plus a local change repaints only
        // that change onto the previous pixels. Anything else — a first frame,
        // a resize, a zoom, a scrolled document — keeps the full repaint below.
        let mut damaged = None;
        if self.scroll_y == 0.0 && self.last_canvas_scroll == 0.0 {
            if let (Some(canvas), Some(old)) = (previous_canvas, previous_list) {
                if canvas.width == pw && canvas.height == ph && canvas.scale == scale {
                    damaged = Some((canvas, old));
                }
            }
        }
        if let Some((mut canvas, old)) = damaged {
            marks[3] = std::time::Instant::now();
            self.frame_damage =
                changed_region(&old, &previous_keys, &list, &keys, scale, pw, ph);
            if let Some(region) = self.frame_damage {
                canvas.clear_rect(region);
                canvas.damage = Some(region);
                self.refresh_text_runs(&list);
                paint_without_text(&mut canvas, &list);
            }
            self.display_list = Some(list);
            self.display_keys = keys;
            self.last_canvas = Some(canvas);
            self.last_canvas_scroll = 0.0;
            self.frame_stages = FrameStages {
                cascade: ms(marks[0], marks[1]),
                layout: ms(marks[1], marks[2]),
                display: ms(marks[2], marks[3]),
                raster: ms(marks[3], std::time::Instant::now()),
            };
            return self.last_canvas.as_ref().unwrap();
        }
        // A full render is not a scroll: the content may have changed anywhere,
        // so the next frame must not be built by shifting the previous one.
        self.frame_damage = None;
        self.display_list = Some(list);
        self.display_keys = keys;
        self.last_canvas = None;
        marks[3] = std::time::Instant::now();
        // `redraw` paints and leaves its own raster time in `frame_stages`; the
        // reference it returns would keep `self` borrowed for the assignment.
        self.redraw();
        let raster = self.frame_stages.raster;
        self.frame_stages = FrameStages {
            cascade: ms(marks[0], marks[1]),
            layout: ms(marks[1], marks[2]),
            display: ms(marks[2], marks[3]),
            raster,
        };
        self.last_canvas.as_ref().unwrap()
    }

    /// The text runs the host shapes for `list`, in device pixels.
    fn refresh_text_runs(&mut self, list: &DisplayList) {
        let scale = self.device_scale;
        self.text_runs =
            collect_text_runs_in_viewport(list, self.viewport.width, self.viewport.height);
        if scale != 1.0 {
            for run in &mut self.text_runs {
                run.x *= scale;
                run.baseline_y *= scale;
                run.font_size *= scale;
                run.letter_spacing *= scale;
                run.word_spacing *= scale;
                if let Some(clip) = &mut run.clip {
                    clip.rect.x *= scale;
                    clip.rect.y *= scale;
                    clip.rect.width *= scale;
                    clip.rect.height *= scale;
                    clip.radius *= scale;
                }
            }
        }
    }

    /// Re-rasterize the last layout at the current scroll offset.
    ///
    /// A scroll changes nothing but the vertical translation of the display
    /// list, so this skips stylesheet parsing, the cascade and layout entirely
    /// (~1.5 ms instead of ~35 ms on a real page). Falls back to a full
    /// [`render`](Self::render) when there is no layout yet or the viewport
    /// changed since it was built.
    pub fn redraw(&mut self) -> &Canvas {
        let vw = self.viewport.width as usize;
        let vh = self.viewport.height as usize;
        let scale = self.device_scale;
        let (w, h) = (
            (vw as f32 * scale).round() as usize,
            (vh as f32 * scale).round() as usize,
        );
        let max_scroll = (self.content_height - self.viewport.height).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, max_scroll);
        let delta = self.list_scroll - self.scroll_y;
        self.list_scroll = self.scroll_y;
        // The cached frame can only be reused at the size it was built for.
        let reusable = self
            .last_canvas
            .as_ref()
            .is_some_and(|c| c.width == w && c.height == h);
        // Nothing moved: what is on screen is already the answer.
        if delta == 0.0 && reusable {
            return self.last_canvas.as_ref().unwrap();
        }
        let mut list = match self.display_list.take() {
            Some(list) if self.list_viewport == (vw, vh) => list,
            other => {
                self.display_list = other;
                return self.render();
            }
        };
        // Scroll is quantized to whole device pixels. The canvas can only be
        // shifted by whole pixels, so the list is translated by exactly what the
        // copy moves and the leftover fraction waits in `scroll_pending` for the
        // next event: boxes, images and the host's text runs then all sit on the
        // same grid, and a slow trackpad scroll cannot drift.
        self.scroll_pending += -delta * scale;
        let step = self.scroll_pending.round() as i32;
        let rows = step.unsigned_abs() as usize;
        // A sticky box moves with the viewport, not with the content, and a
        // fixed box is anchored to it: shifting the pixels would leave them
        // behind, so such a frame is repainted instead of copied.
        let damage = if reusable && rows == 0 {
            // Less than half a device pixel of travel: nothing to paint, the
            // frame stays as it is and the offset waits for the next event.
            self.display_list = Some(list);
            return self.last_canvas.as_ref().unwrap();
        } else if reusable && rows < h && !list.has_sticky_paint() && !list.has_fixed_paint() {
            self.scroll_pending -= step as f32;
            list.translate_y(-(step as f32) / scale);
            Some(rows)
        } else {
            // A jump, a first frame, or a viewport change repaints everything,
            // which accounts for the whole accumulated offset.
            list.translate_y(delta);
            self.scroll_pending = 0.0;
            None
        };
        // The list is in CSS pixels; the frame is rasterized at the display's
        // resolution, and the host's text runs are reported in those same
        // device pixels (its text scale is `raster / viewport`).
        // Only the runs the frame can show: shaping and drawing the rest would
        // make a scroll frame cost grow with the document, not the viewport.
        self.refresh_text_runs(&list);
        let raster_started = std::time::Instant::now();
        let mut canvas = match self.canvas_background {
            Some(bg) => Canvas::new_scaled_with_background(w, h, scale, bg),
            None => Canvas::new_scaled(w, h, scale),
        };
        // Scroll damage tracking: repainting the whole frame on every scroll is
        // what cost ~16 ms a frame at 2x on a loaded page, for content that did
        // not change. A scroll only reveals a strip, so the previous frame is
        // shifted into place and only that strip is painted.
        if let (Some(rows), Some(previous)) = (damage, self.last_canvas.take()) {
            // `step` is how far the content rises (positive when the page
            // scrolls down); the copy takes the opposite sign. The copy and the
            // list move by the same whole number of device pixels, so the copy
            // leaves exactly `rows` blank rows — no margin. The revealed strip
            // is at the bottom when the content rises, at the top when it falls.
            canvas.copy_scrolled(&previous, -step);
            let band_y = if step > 0 { (h - rows) as f32 } else { 0.0 };
            canvas.damage = Some(Rect {
                x: 0.0,
                y: band_y,
                width: w as f32,
                height: rows as f32,
            });
        }
        paint_without_text(&mut canvas, &list);
        self.display_list = Some(list);
        self.last_canvas = Some(canvas);
        self.last_canvas_scroll = self.scroll_y;
        self.frame_stages.raster = raster_started.elapsed().as_secs_f64() * 1000.0;
        self.last_canvas.as_ref().unwrap()
    }

    /// Scroll to `y` (CSS pixels) and re-rasterize from the cached layout.
    pub fn scroll_to(&mut self, y: f32) -> &Canvas {
        self.scroll_y = y.max(0.0);
        // A scroll moves the viewport without re-laying out: republish the same
        // boxes at the new offset so observers see the frame on screen.
        self.layout_revision += 1;
        self.publish_layout_snapshot(self.layout_revision);
        self.redraw()
    }

    /// Deliver pending `IntersectionObserver`/`ResizeObserver` entries from the
    /// frame this page last painted.
    pub fn flush_observers(&mut self) {
        let _ = self.ctx.flush_observers(&mut self.interp);
    }

    /// Hand the last layout's border boxes to the web API, which is the only
    /// place observers read geometry from.
    fn publish_layout_snapshot(&self, revision: u64) {
        fn walk(
            root: &LayoutBox,
            document: usize,
            out: &mut Vec<swiftforge_webapi::LayoutBoxRect>,
        ) {
            let rect = root.border_rect();
            out.push(swiftforge_webapi::LayoutBoxRect {
                document,
                node: root.node,
                x: rect.x,
                y: rect.y,
                width: rect.width,
                height: rect.height,
            });
            for child in &root.children {
                walk(child, document, out);
            }
        }
        let mut boxes = Vec::new();
        if let Some(root) = &self.layout {
            walk(root, 0, &mut boxes);
        }
        self.ctx.set_layout_snapshot(swiftforge_webapi::LayoutSnapshot::new(
            revision,
            (self.viewport.width, self.viewport.height),
            (0.0, self.scroll_y),
            boxes,
        ));
    }

    /// The viewport this page is currently laid out for.
    pub fn viewport(&self) -> Viewport {
        self.viewport
    }

    /// Device pixels per CSS pixel the last frame was rasterized at.
    pub fn device_scale(&self) -> f32 {
        self.device_scale
    }

    /// Rasterize at `scale` device pixels per CSS pixel. Layout stays in CSS
    /// pixels; the next render redraws at the new resolution, and scrolling
    /// reuses the cached display list at that scale.
    pub fn set_device_scale(&mut self, scale: f32) {
        if scale.is_finite() && (1.0..=3.0).contains(&scale) {
            self.device_scale = scale;
        }
    }

    /// Whether the host should keep drawing frames for this page: a CSS
    /// animation, an animation frame waiting to run, or a frame of its own that
    /// waits for one. The shell only ticks a page that answers `true`.
    ///
    /// A test runner that polls `requestAnimationFrame` (Speedometer's
    /// `waitForElement`) would otherwise stall after the load: its callbacks run
    /// at a frame boundary, and no frame was ever drawn again.
    pub fn has_animations(&self) -> bool {
        if self.has_animations {
            return true;
        }
        let timers = self.ctx.state.timers.borrow();
        if timers.has_raf() || timers.len() > 0 {
            return true;
        }
        drop(timers);
        self.frames.values().any(|frame| frame.page.has_animations())
    }

    /// Run the callbacks queued for this frame's `requestAnimationFrame`, then
    /// every timer that is due, then the microtasks they queued. The virtual
    /// clock moves one frame only when an animation frame was waiting.
    ///
    /// The shell only pumps a page it is drawing, so a page that waits on a
    /// timer between frames sleeps forever without this (Speedometer's runner
    /// awaits a timer between tests and stopped at the second one).
    fn run_animation_frame(&mut self) {
        // Callbacks that resume async work must hand control back to the host
        // rather than pump the loop to settlement: the work then continues in
        // the following frames, and the page stays responsive while it runs.
        let previous_pump = self.interp.pump_host_on_await;
        let previous_deadline = self.interp.microtask_deadline;
        self.interp.pump_host_on_await = false;
        self.interp.microtask_deadline =
            Some(std::time::Instant::now() + std::time::Duration::from_millis(8));
        // The clock moves by the real time since the last frame, so a timer due
        // in 50 ms fires in about 50 ms of wall time, as in a browser.
        let elapsed = self.last_frame_at.elapsed().as_secs_f64() * 1000.0;
        self.last_frame_at = std::time::Instant::now();
        self.ctx
            .state
            .timers
            .borrow_mut()
            .advance_by(elapsed.min(250.0));
        if self.ctx.state.timers.borrow().has_raf() {
            let callbacks = self.ctx.state.timers.borrow_mut().take_raf();
            for cb in callbacks {
                if let Err(e) = self
                    .interp
                    .invoke(swiftforge_js::Value::Undefined, cb, Vec::new())
                {
                    self.ctx
                        .state
                        .console
                        .borrow_mut()
                        .push(format!("requestAnimationFrame: {e}"));
                }
            }
            let _ = self.interp.drain_microtasks();
        }
        // Timers, including those the frame's own document queued. Bounded by a
        // real-time slice: a page whose timer re-arms itself at 0 ms is due
        // again immediately, and a frame must still end.
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(50);
        let mut fired = 0u32;
        loop {
            if fired >= 5_000 || std::time::Instant::now() >= deadline {
                break;
            }
            let Some(cb) = self.ctx.pump_due_timer() else {
                break;
            };
            fired += 1;
            if let Err(e) = self
                .interp
                .invoke(swiftforge_js::Value::Undefined, cb, Vec::new())
            {
                self.ctx
                    .state
                    .console
                    .borrow_mut()
                    .push(format!("timer: {e}"));
            }
            let _ = self.interp.drain_microtasks();
        }
        self.interp.pump_host_on_await = previous_pump;
        self.interp.microtask_deadline = previous_deadline;
    }

    fn collect_css(&self) -> String {
        let allowed = self.inline_styles_allowed();
        let d = self.dom.borrow();
        let mut css = String::new();
        for id in d.descendants(d.root()) {
            if !allowed {
                if d.node(id).tag() == Some("style") && !self.inline_style_refusal.get() {
                    self.inline_style_refusal.set(true);
                    let directive = self
                        .style_policy
                        .as_ref()
                        .map(|policy| policy.directive())
                        .unwrap_or("style-src");
                    self.ctx.state.console.borrow_mut().push(format!(
                        "CSP: style element blocked by {directive} (missing 'unsafe-inline')"
                    ));
                }
                continue;
            }
            if d.node(id).tag() == Some("style") {
                css.push_str(&d.text_content(id));
                css.push('\n');
            }
        }
        css
    }

    /// The display list the canvas was rasterized from (screen coordinates,
    /// scroll already applied). Identical lists paint identical pixels, so a
    /// renderer can use a diff of two lists as its damage.
    pub fn display_list(&self) -> Option<&DisplayList> {
        self.display_list.as_ref()
    }

    pub fn canvas(&self) -> Option<&Canvas> {
        self.last_canvas.as_ref()
    }

    /// Set the vertical scroll offset (CSS pixels). Clamped to the content
    /// range on the next `render()`.
    pub fn set_scroll(&mut self, y: f32) {
        self.scroll_y = y.max(0.0);
    }

    /// Current vertical scroll offset in CSS pixels.
    pub fn scroll_y(&self) -> f32 {
        self.scroll_y
    }

    /// Full scrollable content height in CSS pixels (from the last render).
    pub fn content_height(&self) -> f32 {
        self.content_height
    }

    pub fn display_items(&self) -> usize {
        self.display_items
    }

    /// Set the maximum DOM node count (security resource limit).
    pub fn set_max_nodes(&mut self, n: usize) {
        self.max_nodes = n;
    }

    /// Text runs for the host to rasterize with CoreText.
    pub fn text_runs(&self) -> &[TextRun] {
        &self.text_runs
    }

    /// Serialize text runs as JSON for the Swift host.
    pub fn text_runs_json(&self) -> String {
        let mut out = String::from("[");
        for (i, r) in self.text_runs.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let clip = match r.clip {
                Some(c) => format!(
                    "[{},{},{},{},{}]",
                    c.rect.x, c.rect.y, c.rect.width, c.rect.height, c.radius
                ),
                None => "null".to_string(),
            };
            // `transform: rotate()` on the run or an ancestor: the host shapes
            // the text, so it turns the line itself.
            let rot = match r.rotation {
                Some(turn) => format!("[{},{},{}]", turn.angle, turn.cx, turn.cy),
                None => "null".to_string(),
            };
            out.push_str(&format!(
                "{{\"x\":{},\"y\":{},\"size\":{},\"family\":{},\"weight\":{},\"italic\":{},\"r\":{},\"g\":{},\"b\":{},\"ls\":{},\"ws\":{},\"text\":{},\"clip\":{},\"rot\":{}}}",
                r.x, r.baseline_y, r.font_size, json_escape(&r.font.family), r.font.weight,
                r.font.italic, r.color.0, r.color.1, r.color.2,
                r.letter_spacing, r.word_spacing,
                json_escape(&r.text), clip, rot
            ));
        }
        out.push(']');
        out
    }

    /// Fire `DOMContentLoaded` and `load` once, after this document's scripts and
    /// module scripts have run. A page that bootstraps from those events (it adds
    /// its listeners inside a module, as Speedometer does) would otherwise stay
    /// inert. A second call does nothing, so a later render cannot run a
    /// document-ready handler twice.
    pub fn fire_load_events_once(&mut self) -> bool {
        if self.load_events_fired {
            return false;
        }
        self.load_events_fired = true;
        self.fire_load_events();
        true
    }

    /// Fire the page's `DOMContentLoaded` (at the document, bubbling) then the
    /// window's `load` handlers, moving `document.readyState` along with them.
    pub fn fire_load_events(&mut self) {
        let handlers: Vec<(String, swiftforge_js::Value)> =
            self.ctx.state.window_handlers.borrow().clone();
        let doc = self
            .interp
            .global()
            .borrow()
            .get("document")
            .unwrap_or(swiftforge_js::Value::Undefined);
        let window = self.ctx.window_value();
        let errors =
            swiftforge_webapi::fire_document_ready(&mut self.interp, &doc, &handlers, Some(&window));
        for e in errors {
            self.ctx.state.console.borrow_mut().push(e);
        }
        let _ = self.interp.drain_microtasks();
    }

    /// Number of registered modules (diagnostics).
    pub fn module_count(&self) -> usize {
        self.ctx.state.modules.borrow().len()
    }

    /// Captured console output (log/error/warn/info/debug), in order.
    /// Non-invasive error capture: framework code that reports via
    /// `console.error` (e.g. React) lands here without patching the bundle.
    pub fn console_output(&self) -> Vec<String> {
        self.ctx.state.console.borrow().clone()
    }
    /// Set resource root for loading iframe `src` through `Fetcher`.
    /// Register a source map for a module URL (also visible to the JS runtime).
    pub fn set_sourcemap(&mut self, url: String, sm: swiftforge_webapi::sourcemap::SourceMap) {
        self.ctx.set_sourcemap(url.clone(), sm.clone());
        self.sourcemaps.borrow_mut().insert(url, sm);
    }

    /// The original (pre-minification) name at a module's generated position.
    pub fn original_name(&self, module_url: &str, line: usize, col: usize) -> Option<String> {
        self.sourcemaps
            .borrow()
            .get(module_url)
            .and_then(|sm| sm.original_name(line, col).map(|s| s.to_string()))
    }

    /// Set the fetcher for on-demand module loading (dynamic import).
    pub fn set_fetcher(&mut self, f: Rc<dyn swiftforge_net::Fetcher>) {
        self.ctx.set_fetcher(f);
    }

    pub fn set_mirror_root(&mut self, root: &str) {
        self.ctx
            .state
            .mirror_root
            .borrow_mut()
            .clone_from(&root.to_string());
    }
    /// Debug: get a registered module source.
    pub fn module_source(&self, spec: &str) -> Option<String> {
        self.ctx.state.modules.borrow().get(spec).cloned()
    }

    /// JS profiling report (M9 observability).
    pub fn profile_report(&self) -> String {
        self.interp.profile().report()
    }

    pub fn node_count(&self) -> usize {
        self.dom.borrow().node_count()
    }

    /// Evaluate a script and return its string result (test/diagnostics helper).
    pub fn eval_for_test(&mut self, src: &str) -> String {
        match self.run_script(src) {
            Ok(v) => v.to_string(),
            Err(e) => format!("<error: {e}>"),
        }
    }
}
fn json_escape(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Cache key for an inline `<svg>`, derived from its serialized markup so it is
/// stable across renders and identical markup reuses the same decoded pixels.
fn inline_svg_key(xml: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    xml.hash(&mut h);
    format!("__inline_svg_{:016x}", h.finish())
}

/// Point the box for `id` at `key`, so its paint comes from the image cached
/// for this render rather than from a key that another document may reuse.
fn retarget_image_src(b: &mut swiftforge_layout::LayoutBox, id: swiftforge_dom::NodeId, key: &str) {
    if b.node == id {
        b.image_src = key.to_string();
        return;
    }
    for c in &mut b.children {
        retarget_image_src(c, id, key);
    }
}

/// Decode a source a canvas `drawImage` named, without fetching: pixels the
/// engine already decoded, or the bytes a `data:` URL carries.
fn decode_canvas_source(src: &str) -> Option<(u32, u32, Vec<u8>)> {
    if let Ok(cache) = swiftforge_render::image_cache().lock() {
        if let Some((w, h, px)) = cache.get(src) {
            return Some((*w, *h, px.clone()));
        }
    }
    let bytes = crate::navigation::decode_data_url(src)?;
    swiftforge_render::decode_image(&bytes)
}

/// Emit one image op per canvas that has a surface: the element's own backing
/// store, painted inside its box and clipped to it (`overflow: hidden` is the
/// canvas default). `visible-size` scaling happens in the rasteriser, so a
/// canvas whose CSS box is larger than its pixel grid is scaled, not stretched
/// by layout.
fn add_canvas_paints(
    root: &swiftforge_layout::LayoutBox,
    list: &mut swiftforge_display::DisplayList,
    keys: &mut Vec<u64>,
    canvases: &[(swiftforge_dom::NodeId, u32, u32, u64, Vec<u8>)],
) {
    let mut stack = vec![root];
    while let Some(b) = stack.pop() {
        if b.kind == swiftforge_layout::BoxKind::Canvas && !b.hidden {
            if let Some((_, w, h, version, px)) = canvases.iter().find(|c| c.0 == b.node) {
                if *w > 0 && *h > 0 && !px.is_empty() {
                    let rect = swiftforge_display::Rect {
                        x: b.rect.x,
                        y: b.rect.y,
                        width: b.rect.width,
                        height: b.rect.height,
                    };
                    keys.push(image_key(
                        &format!("__canvas_{}:{}", b.node.0, version),
                        *w,
                        *h,
                        px.len(),
                    ));
                    list.items.push(swiftforge_display::DisplayItem {
                        node: b.node.0,
                        clip: Some(swiftforge_display::Clip { rect, radius: 0.0 }),
                        paint: swiftforge_display::Paint::Image {
                            rect,
                            pixels: px.clone(),
                            img_width: *w,
                            img_height: *h,
                        },
                    });
                }
            }
        }
        for c in &b.children {
            stack.push(c);
        }
    }
}

fn add_image_paints(
    root: &swiftforge_layout::LayoutBox,
    list: &mut swiftforge_display::DisplayList,
    keys: &mut Vec<u64>,
) {
    let mut stack = vec![root];
    while let Some(b) = stack.pop() {
        if b.kind == swiftforge_layout::BoxKind::Image && !b.image_src.is_empty() {
            if let Ok(cache) = swiftforge_render::image_cache().lock() {
                if let Some((w, h, px)) = cache.get(&b.image_src) {
                    // Skip fully-black decoded images (e.g. icons whose currentColor
                    // resolved to black): painting them yields ugly black squares.
                    if px.chunks(4).all(|p| p[0] == 0 && p[1] == 0 && p[2] == 0) {
                        continue;
                    }
                    keys.push(image_key(&b.image_src, *w, *h, px.len()));
                    list.items.push(swiftforge_display::DisplayItem {
                        node: b.node.0,
                        clip: None,
                        paint: swiftforge_display::Paint::Image {
                            rect: swiftforge_display::Rect {
                                x: b.rect.x,
                                y: b.rect.y,
                                width: b.rect.width,
                                height: b.rect.height,
                            },
                            pixels: px.clone(),
                            img_width: *w,
                            img_height: *h,
                        },
                    });
                }
            }
        }
        for c in &b.children {
            stack.push(c);
        }
    }
}

/// SVG 1.1's mixed-case attribute names, keyed by the lowercased form the HTML
/// tokenizer produces, sorted by that key (the lookup binary-searches it).
///
/// This table is the single source of truth: the tests iterate it and assert
/// every key is lowercase, sorted and lowercases back to itself, so a typo or
/// an out-of-order entry fails a test instead of silently staying lowercase.
const SVG_ATTRIBUTE_NAMES: &[(&str, &str)] = &[
    ("attributename", "attributeName"),
    ("attributetype", "attributeType"),
    ("basefrequency", "baseFrequency"),
    ("baseprofile", "baseProfile"),
    ("calcmode", "calcMode"),
    ("clippathunits", "clipPathUnits"),
    ("contentscripttype", "contentScriptType"),
    ("contentstyletype", "contentStyleType"),
    ("diffuseconstant", "diffuseConstant"),
    ("edgemode", "edgeMode"),
    ("filterres", "filterRes"),
    ("filterunits", "filterUnits"),
    ("glyphref", "glyphRef"),
    ("gradienttransform", "gradientTransform"),
    ("gradientunits", "gradientUnits"),
    ("kernelmatrix", "kernelMatrix"),
    ("kernelunitlength", "kernelUnitLength"),
    ("keypoints", "keyPoints"),
    ("keysplines", "keySplines"),
    ("keytimes", "keyTimes"),
    ("lengthadjust", "lengthAdjust"),
    ("limitingconeangle", "limitingConeAngle"),
    ("markerheight", "markerHeight"),
    ("markerunits", "markerUnits"),
    ("markerwidth", "markerWidth"),
    ("maskcontentunits", "maskContentUnits"),
    ("maskunits", "maskUnits"),
    ("numoctaves", "numOctaves"),
    ("pathlength", "pathLength"),
    ("patterncontentunits", "patternContentUnits"),
    ("patterntransform", "patternTransform"),
    ("patternunits", "patternUnits"),
    ("pointsatx", "pointsAtX"),
    ("pointsaty", "pointsAtY"),
    ("pointsatz", "pointsAtZ"),
    ("preservealpha", "preserveAlpha"),
    ("preserveaspectratio", "preserveAspectRatio"),
    ("primitiveunits", "primitiveUnits"),
    ("refx", "refX"),
    ("refy", "refY"),
    ("repeatcount", "repeatCount"),
    ("repeatdur", "repeatDur"),
    ("requiredextensions", "requiredExtensions"),
    ("requiredfeatures", "requiredFeatures"),
    ("specularconstant", "specularConstant"),
    ("specularexponent", "specularExponent"),
    ("spreadmethod", "spreadMethod"),
    ("startoffset", "startOffset"),
    ("stddeviation", "stdDeviation"),
    ("stitchtiles", "stitchTiles"),
    ("surfacescale", "surfaceScale"),
    ("systemlanguage", "systemLanguage"),
    ("tablevalues", "tableValues"),
    ("targetx", "targetX"),
    ("targety", "targetY"),
    ("textlength", "textLength"),
    ("viewbox", "viewBox"),
    ("viewtarget", "viewTarget"),
    ("xchannelselector", "xChannelSelector"),
    ("ychannelselector", "yChannelSelector"),
    ("zoomandpan", "zoomAndPan"),
];

/// The HTML tokenizer lowercases attribute names, but SVG's own parser expects
/// camel case for these, so a serialized copy restores it.
fn svg_attr_name(name: &str) -> &str {
    match SVG_ATTRIBUTE_NAMES.binary_search_by(|(lower, _)| (*lower).cmp(name)) {
        Ok(i) => SVG_ATTRIBUTE_NAMES[i].1,
        Err(_) => name,
    }
}

/// SVG 1.1's mixed-case element names, keyed and sorted like
/// [`SVG_ATTRIBUTE_NAMES`].
const SVG_ELEMENT_NAMES: &[(&str, &str)] = &[
    ("altglyph", "altGlyph"),
    ("altglyphdef", "altGlyphDef"),
    ("altglyphitem", "altGlyphItem"),
    ("animatecolor", "animateColor"),
    ("animatemotion", "animateMotion"),
    ("animatetransform", "animateTransform"),
    ("clippath", "clipPath"),
    ("colorprofile", "colorProfile"),
    ("feblend", "feBlend"),
    ("fecolormatrix", "feColorMatrix"),
    ("fecomponenttransfer", "feComponentTransfer"),
    ("fecomposite", "feComposite"),
    ("feconvolvematrix", "feConvolveMatrix"),
    ("fediffuselighting", "feDiffuseLighting"),
    ("fedisplacementmap", "feDisplacementMap"),
    ("fedistantlight", "feDistantLight"),
    ("feflood", "feFlood"),
    ("fefunca", "feFuncA"),
    ("fefuncb", "feFuncB"),
    ("fefuncg", "feFuncG"),
    ("fefuncr", "feFuncR"),
    ("fegaussianblur", "feGaussianBlur"),
    ("feimage", "feImage"),
    ("femerge", "feMerge"),
    ("femergenode", "feMergeNode"),
    ("femorphology", "feMorphology"),
    ("feoffset", "feOffset"),
    ("fepointlight", "fePointLight"),
    ("fespecularlighting", "feSpecularLighting"),
    ("fespotlight", "feSpotLight"),
    ("fetile", "feTile"),
    ("feturbulence", "feTurbulence"),
    ("foreignobject", "foreignObject"),
    ("glyphref", "glyphRef"),
    ("lineargradient", "linearGradient"),
    ("radialgradient", "radialGradient"),
    ("textpath", "textPath"),
];

/// The HTML tokenizer lowercases element names too, and the SVG parser is case
/// sensitive about the mixed-case ones.
fn svg_element_name(name: &str) -> &str {
    match SVG_ELEMENT_NAMES.binary_search_by(|(lower, _)| (*lower).cmp(name)) {
        Ok(i) => SVG_ELEMENT_NAMES[i].1,
        Err(_) => name,
    }
}

/// Whether an attribute can be written back as XML. `xlink:href` is SVG 1.1's
/// spelling of `href` and the serialized root declares that namespace; the `xml`
/// prefix is predefined. Any other prefix (`inkscape:label`, …) has no
/// declaration, and an undeclared prefix makes the whole document ill-formed, so
/// such an attribute is dropped — the SVG parser would ignore it anyway.
fn svg_attr_is_serializable(name: &str) -> bool {
    match name.split_once(':') {
        Some((prefix, _)) => prefix == "xlink" || prefix.eq_ignore_ascii_case("xml"),
        None => true,
    }
}

/// `currentColor` cannot be resolved by the SVG parser, so a serialized copy
/// substitutes the theme's neutral grey; otherwise the shape falls back to
/// black on a dark background.
fn svg_paint_value<'a>(name: &str, value: &'a str) -> std::borrow::Cow<'a, str> {
    if (name == "fill" || name == "stroke") && value.contains("currentColor") {
        std::borrow::Cow::Owned(value.replace("currentColor", "#5f6368"))
    } else {
        std::borrow::Cow::Borrowed(value)
    }
}

/// Escape a decoded attribute value for XML.
///
/// The tokenizer decodes `&amp;`/`&quot;` into a bare `&`/`"`, but the
/// serialized copy is re-parsed as XML, where a raw `&` or a quote inside a
/// double-quoted value makes the whole document ill-formed: the image then
/// fails to decode and nothing paints at all.
fn escape_attr_into(value: &str, out: &mut String) {
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
}

/// Escape decoded text content for XML (a `"` needs no escape outside an
/// attribute value).
fn escape_text_into(text: &str, out: &mut String) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
}

/// Serialize an inline `<svg>` for the SVG parser, supplying the `xmlns` an
/// inline SVG in HTML does not carry.
fn serialize_svg(d: &swiftforge_dom::Document, id: swiftforge_dom::NodeId) -> String {
    serialize_element(d, id, true)
}

fn serialize_node(d: &swiftforge_dom::Document, id: swiftforge_dom::NodeId) -> String {
    let n = d.node(id);
    match n.kind() {
        swiftforge_dom::NodeKind::Text => {
            let mut out = String::new();
            escape_text_into(n.text().unwrap_or(""), &mut out);
            out
        }
        swiftforge_dom::NodeKind::Comment => String::new(),
        _ => serialize_element(d, id, false),
    }
}

fn serialize_element(
    d: &swiftforge_dom::Document,
    id: swiftforge_dom::NodeId,
    root: bool,
) -> String {
    let n = d.node(id);
    let tag = match n.tag() {
        Some(tag) => tag,
        None => return String::new(),
    };
    let name = svg_element_name(tag);
    let mut out = String::new();
    out.push('<');
    out.push_str(name);
    // An inline `<svg>` in HTML carries no declaration of its own; the SVG
    // parser needs the default namespace to read the document at all and the
    // `xlink` one for an `xlink:href` in the source, which is an undeclared
    // prefix in XML and would make the whole document ill-formed.
    if root
        && !n
            .attributes()
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("xmlns"))
    {
        out.push_str(" xmlns=\"http://www.w3.org/2000/svg\"");
    }
    if root
        && !n
            .attributes()
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("xmlns:xlink"))
    {
        out.push_str(" xmlns:xlink=\"http://www.w3.org/1999/xlink\"");
    }
    for (k, v) in n.attributes().iter() {
        if !svg_attr_is_serializable(k) {
            continue;
        }
        out.push(' ');
        out.push_str(svg_attr_name(k));
        out.push_str("=\"");
        escape_attr_into(&svg_paint_value(k, v), &mut out);
        out.push('"');
    }
    out.push('>');
    for &c in n.children() {
        out.push_str(&serialize_node(d, c));
    }
    out.push_str("</");
    out.push_str(name);
    out.push('>');
    out
}

/// Resolve `href` against the document URL, keeping it as written when either
/// side does not parse.
fn resolve_url(base: &str, href: &str) -> String {
    if let Ok(b) = url::Url::parse(base) {
        if let Ok(u) = b.join(href) {
            return u.to_string();
        }
    }
    href.to_string()
}

/// True if a `<script type>` MIME is JavaScript (or empty/omitted). Non-JS
/// types like `application/ld+json` or `text/template` must not be executed.
fn is_js_mime(t: &str) -> bool {
    let t = t.trim().to_ascii_lowercase();
    t.is_empty()
        || t == "module"
        || t == "text/javascript"
        || t == "application/javascript"
        || t == "text/ecmascript"
        || t == "application/ecmascript"
        || t == "text/jscript"
        || t == "text/livescript"
}

/// The layout box for `node`, if it is in this tree.
/// A node followed by its ancestors, innermost first: the chain `:hover`,
/// `:focus` and `:focus-within` match.
fn ancestor_chain(dom: &Document, node: NodeId) -> Option<Vec<NodeId>> {
    let mut chain = vec![node];
    let mut current = dom.node(node).parent();
    while let Some(id) = current {
        chain.push(id);
        current = dom.node(id).parent();
    }
    Some(chain)
}

fn find_box<'a>(
    b: &'a swiftforge_layout::LayoutBox,
    node: NodeId,
) -> Option<&'a swiftforge_layout::LayoutBox> {
    if b.node == node {
        return Some(b);
    }
    for child in &b.children {
        if let Some(found) = find_box(child, node) {
            return Some(found);
        }
    }
    None
}

#[cfg(test)]
mod svg_names {
    use super::{svg_attr_name, svg_element_name, SVG_ATTRIBUTE_NAMES, SVG_ELEMENT_NAMES};

    /// Keys the SVG parser needs restored. These are written lowercased only, so
    /// the test cannot drift from the camel-case spelling in the table: it fails
    /// if a name is dropped, not if a name is misspelled here.
    const REQUIRED_ELEMENTS: &[&str] = &[
        "altglyph",
        "animatetransform",
        "clippath",
        "fecolormatrix",
        "fecomponenttransfer",
        "fediffuselighting",
        "fegaussianblur",
        "femergenode",
        "fespecularlighting",
        "fespotlight",
        "fefunca",
        "foreignobject",
        "lineargradient",
        "radialgradient",
        "textpath",
    ];
    const REQUIRED_ATTRIBUTES: &[&str] = &[
        "basefrequency",
        "gradienttransform",
        "gradientunits",
        "markerwidth",
        "patterntransform",
        "patternunits",
        "preserveaspectratio",
        "refx",
        "spreadmethod",
        "startoffset",
        "stddeviation",
        "textlength",
        "viewbox",
        "zoomandpan",
    ];

    /// Properties of a table rather than its contents, so adding or renaming an
    /// entry needs no test edit and a broken entry cannot pass silently.
    #[test]
    fn the_svg_name_tables_are_sorted_and_round_trip() {
        for (table, lookup) in [
            (SVG_ELEMENT_NAMES, svg_element_name as fn(&str) -> &str),
            (SVG_ATTRIBUTE_NAMES, svg_attr_name as fn(&str) -> &str),
        ] {
            for pair in table.windows(2) {
                assert!(
                    pair[0].0 < pair[1].0,
                    "{:?} is out of order after {:?}: the lookup binary-searches this table",
                    pair[1].0,
                    pair[0].0
                );
            }
            for &(lower, camel) in table {
                assert_eq!(
                    lower,
                    lower.to_ascii_lowercase(),
                    "{lower} is not a lowercased key"
                );
                assert_ne!(camel, lower, "{camel} has nothing to restore");
                assert_eq!(
                    camel.to_ascii_lowercase(),
                    lower,
                    "{camel} lowercases to something other than its key"
                );
                assert_eq!(lookup(lower), camel, "the lookup does not find {camel}");
            }
            let mut names: Vec<&str> = table.iter().map(|&(_, camel)| camel).collect();
            names.sort_unstable();
            names.dedup();
            assert_eq!(names.len(), table.len(), "two keys restore the same name");
        }
    }

    /// A subset check on the tables: dropping one of these entries fails here,
    /// and nothing here duplicates the camel-case spelling.
    #[test]
    fn the_svg_names_the_parser_needs_are_restored() {
        for key in REQUIRED_ELEMENTS {
            assert_ne!(
                svg_element_name(key),
                *key,
                "the element {key} is not restored and decodes as an unknown element"
            );
        }
        for key in REQUIRED_ATTRIBUTES {
            assert_ne!(
                svg_attr_name(key),
                *key,
                "the attribute {key} is not restored and is ignored by the parser"
            );
        }
    }

    #[test]
    fn already_lowercase_svg_names_pass_through() {
        assert_eq!(svg_element_name("rect"), "rect");
        assert_eq!(svg_element_name("defs"), "defs");
        assert_eq!(svg_attr_name("fill"), "fill");
        assert_eq!(svg_attr_name("transform"), "transform");
    }
}
