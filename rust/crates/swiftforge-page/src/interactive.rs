//! Interactive page: owns the DOM, JS context, and event loop, and can render
//! after script execution and DOM mutation. This is the M2 replacement for the
//! one-shot `load_html` for pages that run scripts.
//!
//! The type lives here with its constructor and its small accessors; the rest
//! of its methods sit in one child module per responsibility: `policy`,
//! `scripts`, `events`, `frames`, `paint`, `images` and `svg`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use swiftforge_display::DisplayList;
use swiftforge_display::Rect;
use swiftforge_dom::Document;
use swiftforge_dom::NodeId;
use swiftforge_html::parse;
use swiftforge_js::Interpreter;
use swiftforge_layout::LayoutBox;
use swiftforge_render::Canvas;
use swiftforge_render::TextRun;
use swiftforge_webapi::WebContext;

use crate::pipeline::Viewport;

mod budget;
mod clock;
mod damage;
mod dialog;
mod editing;
mod events;
mod fonts;
mod frames;
mod images;
mod media;
mod media_state;
pub use media_state::PlacedMedia;
mod paint;
mod policy;
mod popover;
mod scripts;
mod svg;

use images::decode_canvas_source;

/// The `url(…)` of an `@font-face` `src`; the load job fetches those files.
pub(crate) use fonts::face_source;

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
/// What one `render` spent in each of its stages, in milliseconds.
///
/// Four clock reads per frame, always on: a page that renders in 0.08 ms pays
/// about 0.1 % for them, which is cheaper than a switch a caller has to set and
/// a parser that has to read a log line back.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FrameStages {
    /// Collecting and parsing the CSS, then the cascade over every node.
    pub cascade: f64,
    /// How much of `cascade` went to selector matching.
    pub cascade_match: f64,
    /// How much of `cascade` went to writing declarations.
    pub cascade_apply: f64,
    /// Candidate rules the cascade visited, and selectors it tested, over the
    /// whole walk. Counts, not milliseconds, and zero unless a caller turned
    /// the split on.
    pub cascade_candidates: u64,
    /// Selector tests the walk ran. A rule is tested through each of its
    /// selectors until one matches.
    pub cascade_selector_tests: u64,
    /// How much of `cascade` went to the user agent's tag defaults.
    pub cascade_tag: f64,
    /// How much of `cascade` went to copying the inherited properties.
    pub cascade_inherit: f64,
    /// How much of `cascade` went to the parent's custom properties and the
    /// `@property` initial values.
    pub cascade_custom: f64,
    /// How much of `cascade` went to collecting the document's `<style>` text
    /// and comparing it to the cached sheet. The other five cascade counters
    /// are zero unless a caller turned the split on; this one is always
    /// measured.
    pub cascade_css: f64,
    /// Layout, the intrinsic `<img>` sizes, inline `<svg>` and the observer
    /// snapshot.
    pub layout: f64,
    /// How much of `layout` went to giving `<img>` boxes their decoded size.
    pub layout_images: f64,
    /// How much of `layout` went to `layout_document_in_viewport` itself.
    pub layout_tree: f64,
    /// How much of `layout` went to serializing inline `<svg>` and caching it.
    pub layout_svg: f64,
    /// How much of `layout` went to copying the tree: the page keeps one, and a
    /// scrolled frame paints another.
    pub layout_copy: f64,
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
    /// Opt-in accounting (ADR 0050 step 0): the frame stages summed over every
    /// render this page has done, and the time spent in its script entries.
    /// Off by default; a normal page adds one `false` check per entry point.
    stage_budget_on: bool,
    script_depth: u32,
    script_ms: f64,
    stage_totals: FrameStages,
    /// Computed styles kept across frames; an unchanged subtree reuses them.
    style_cache: swiftforge_css::StyleCache,
    /// `@font-face` families this page has already tried to register since its
    /// sheet was last parsed, so a large inline font is decoded once.
    loaded_fonts: std::collections::HashSet<String>,
    /// Bumped whenever the stylesheet is re-parsed: part of the cache context.
    sheet_revision: u64,
    /// False when a style can depend on something the fingerprints miss
    /// (`:has()`), in which case the cache keeps nothing.
    styles_reusable: bool,
    /// The device-pixel region the last render repainted, or `None` when it
    /// painted the whole canvas (or nothing at all).
    ///
    /// `None` alone cannot say which: a full repaint and a frame whose pixels
    /// did not move both answer `None`. `frame_full` is what tells them apart,
    /// so a host that patches the previous frame knows when it must not.
    /// Device-pixel regions the last frame repainted: a list, not one union, so
    /// two changes far apart do not repaint the band between them (ADR 0055 D2).
    /// Empty means nothing changed, or the frame took the full path.
    frame_damage: Vec<Rect>,
    /// Whether the last frame was a full repaint (first frame, resize, scroll).
    frame_full: bool,
    /// What the damage verifier found wrong in the last patch, when
    /// `SF_VERIFY_DAMAGE=1` and the debug build asked for it (ADR 0055, D7).
    frame_damage_error: Option<String>,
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
    /// What the last scroll frame repainted: the ops whose bounds overlapped a
    /// repainted region, and those device-pixel regions. `None` when the last
    /// frame was not a scroll frame.
    scroll_paint: Option<(usize, Vec<Rect>)>,
    /// Whether any element in the last render had a CSS animation.
    has_animations: bool,
    /// When the last frame was drawn: the timer clock advances by the real time
    /// between frames, so `setTimeout` deadlines match wall time.
    last_frame_at: std::time::Instant,
    /// The host clock reading of the last `frame_due` call, in milliseconds: the
    /// gap between two ticks is what moves the timer clock towards its next
    /// deadline (ADR 0055 D1).
    last_tick_ms: Option<f64>,
    /// Whether the host says the window is off screen. A hidden page is not
    /// drawn, but its timers still fire.
    hidden: bool,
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
    /// Whether a frame decodes and paints the `<video>` pictures itself. A
    /// renderer turns it off: the shell's platform player paints them (ADR 0066).
    video_paint: bool,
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
    /// The element a click last focused. Keys go here: a form control or an
    /// editable host takes focus, anything else clears it.
    focus: Option<NodeId>,
    /// Whether the last focus move came from Tab. Only then does the engine
    /// paint its focus ring, so a click does not add one a page never asks for.
    focus_from_keyboard: bool,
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
    /// The URLs this page's session visited, so `:visited` rules match the
    /// links that point at them. The embedder owns the history; the page only
    /// hands it to the cascade.
    session_history: std::rc::Rc<Vec<String>>,
}
/// A link under a viewport point: what a hover preview or a middle click needs,
/// without dispatching anything into the document.
pub struct LinkHit {
    pub url: String,
    pub no_referrer: bool,
    pub target: Option<String>,
}
impl InteractivePage {
    /// Create a page from HTML, binding Web APIs. Scripts are not run yet.
    ///
    /// A top-level load is the end of the document that was on this thread
    /// before it, so the MutationObservers it registered are dropped here: a
    /// new document reuses the same node ids, and an observer from the old one
    /// would match them. A nested `<iframe>` document shares the thread with
    /// its parent, so it is built with [`Self::new_frame`] and clears nothing.
    pub fn new(html: &str, viewport: Viewport) -> Self {
        swiftforge_js::clear_mutation_observers();
        // The page that was on this thread is gone, and the new document reuses
        // its node ids: an animation from the old one would paint one wrong
        // frame on the new (ADR 0081). Its sampled values go with it.
        swiftforge_web_animations::clear();
        swiftforge_css::set_animation_overrides(Default::default());
        Self::build(html, viewport)
    }

    /// Create a nested `<iframe>` document over its parent's thread.
    ///
    /// It must not clear the thread's MutationObservers: the parent's are still
    /// live, and its own are stamped with their own page id, so the two never
    /// match each other's nodes.
    pub fn new_frame(html: &str, viewport: Viewport) -> Self {
        Self::build(html, viewport)
    }

    fn build(html: &str, viewport: Viewport) -> Self {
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
            stage_budget_on: false,
            script_depth: 0,
            script_ms: 0.0,
            stage_totals: FrameStages::default(),
            style_cache: swiftforge_css::StyleCache::default(),
            loaded_fonts: std::collections::HashSet::new(),
            sheet_revision: 0,
            styles_reusable: true,
            frame_damage: Vec::new(),
            frame_full: false,
            frame_damage_error: None,
            display_items: 0,
            max_nodes: 100_000,
            text_runs: Vec::new(),
            display_list: None,
            display_keys: Vec::new(),
            list_scroll: 0.0,
            list_viewport: (0, 0),
            scroll_pending: 0.0,
            scroll_paint: None,
            has_animations: false,
            last_frame_at: std::time::Instant::now(),
            last_tick_ms: None,
            hidden: false,
            scroll_y: 0.0,
            content_height: 0.0,
            created: std::time::Instant::now(),
            layout: None,
            painted_layout: None,
            video_paint: true,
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
            focus_from_keyboard: false,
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
            session_history: std::rc::Rc::new(Vec::new()),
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
    /// Install the audio output device the page's Web Audio contexts play
    /// through, or remove it (ADR 0078). The frame pump renders the graph; the
    /// sink plays it.
    pub fn set_audio_output(&self, output: Option<Rc<dyn swiftforge_webaudio::Sink>>) {
        self.ctx.set_audio_output(output);
    }

    /// Push a line onto the document's console. Used when a check happens
    /// before the page exists (a stylesheet fetched during navigation).
    pub fn log(&mut self, line: String) {
        self.ctx.state.console.borrow_mut().push(line);
    }
    pub fn set_viewport(&mut self, viewport: Viewport) {
        self.viewport = viewport;
        self.ctx.set_viewport(viewport.width, viewport.height);
    }
    pub fn dom(&self) -> Rc<RefCell<Document>> {
        self.dom.clone()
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
    /// Tell this document what its session visited, so `:visited` rules match
    /// the links that point at those URLs. The next `render` applies it.
    pub fn set_session_history(&mut self, urls: Vec<String>) {
        self.session_history = std::rc::Rc::new(urls);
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
    /// Set the maximum DOM node count (security resource limit).
    pub fn set_max_nodes(&mut self, n: usize) {
        self.max_nodes = n;
    }
    /// Captured console output (log/error/warn/info/debug), in order.
    /// Non-invasive error capture: framework code that reports via
    /// `console.error` (e.g. React) lands here without patching the bundle.
    pub fn console_output(&self) -> Vec<String> {
        self.ctx.state.console.borrow().clone()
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
