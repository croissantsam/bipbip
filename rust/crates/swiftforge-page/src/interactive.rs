//! Interactive page: owns the DOM, JS context, and event loop, and can render
//! after script execution and DOM mutation. This is the M2 replacement for the
//! one-shot `load_html` for pages that run scripts.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_css::parse_stylesheet;
use swiftforge_display::{build_display_list, DisplayList};
use swiftforge_dom::Document;
use swiftforge_html::parse;
use swiftforge_js::{Interpreter, Value};
use swiftforge_dom::NodeId;
use swiftforge_layout::{layout_document, LayoutBox};
use swiftforge_render::{render_without_text, collect_text_runs, Canvas, TextRun};
use swiftforge_webapi::{EventLoop, WebContext};

use crate::pipeline::Viewport;

/// An interactive page with a live DOM and JS runtime.
pub struct InteractivePage {
    dom: Rc<RefCell<Document>>,
    ctx: Rc<WebContext>,
    interp: Interpreter<'static>,
    viewport: Viewport,
    last_canvas: Option<Canvas>,
    display_items: usize,
    /// Security: maximum DOM nodes allowed (resource limit).
    max_nodes: usize,
    /// Text runs for host-side (CoreText) rasterization.
    text_runs: Vec<TextRun>,
    /// Display list from the last full render, with the scroll offset baked in.
    /// Scrolling re-translates and re-rasterizes this instead of re-running
    /// style and layout.
    display_list: Option<DisplayList>,
    /// Scroll offset currently baked into `display_list`.
    list_scroll: f32,
    /// Viewport size `display_list` was laid out for.
    list_viewport: (usize, usize),
    /// Whether any element in the last render had a CSS animation.
    has_animations: bool,
    /// Vertical scroll offset in CSS pixels (applied to the display list).
    scroll_y: f32,
    /// Full scrollable content height in CSS pixels (from the last render).
    content_height: f32,
    /// Page creation time (animation clock origin).
    created: std::time::Instant,
    /// Layout tree from the last full render, in document coordinates; used
    /// for hit testing (clicks, links).
    layout: Option<LayoutBox>,
    /// Parsed stylesheet plus the CSS text it came from. Reparsing a
    /// Tailwind-sized sheet costs ~5 ms per render for an unchanged document.
    sheet_cache: Option<(String, swiftforge_css::Stylesheet)>,
    /// Source maps by module URL (for minified name linking).
    pub sourcemaps: RefCell<std::collections::HashMap<String, crate::sourcemap::SourceMap>>,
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
        let ctx_rc = Rc::new(WebContext::from_state(ctx.state.clone()));
        let mut interp = Interpreter::new(ctx);
        ctx.install_globals(&mut interp);
        InteractivePage {
            dom,
            ctx: ctx_rc,
            interp,
            viewport,
            last_canvas: None,
            display_items: 0,
            max_nodes: 100_000,
            text_runs: Vec::new(),
            display_list: None,
            list_scroll: 0.0,
            list_viewport: (0, 0),
            has_animations: false,
            scroll_y: 0.0,
            content_height: 0.0,
            created: std::time::Instant::now(),
            layout: None,
            sheet_cache: None,
            sourcemaps: RefCell::new(std::collections::HashMap::new()),
        }
    }

    /// Bound synchronous execution for this page (watchdog against infinite
    /// loops in untrusted scripts). A spent budget surfaces as a JS error.
    pub fn set_step_budget(&mut self, budget: u64) {
        self.interp.set_step_budget(budget);
    }

    /// Bound event-loop pumping for this page (timer/rAF watchdog).
    pub fn set_pump_budget(&mut self, budget: u64) {
        self.ctx.state.pump_budget.set(budget);
        self.ctx.state.pump_exhausted.set(false);
    }

    /// Whether the pump budget was exhausted by this page's script.
    pub fn pump_exhausted(&self) -> bool {
        self.ctx.state.pump_exhausted.get()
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
    pub fn dispatch(&mut self, node: u32, event_type: &str) {
        EventLoop::dispatch(
            &mut self.interp,
            &self.ctx,
            swiftforge_dom::NodeId(node),
            event_type,
        );
    }

    pub fn set_viewport(&mut self, viewport: Viewport) {
        self.viewport = viewport;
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

    /// The link at a viewport point (CSS px), if any. Hit-tests the last
    /// layout, dispatches a `click` on the innermost element there (which
    /// bubbles to JS handlers), and returns the resolved URL of the nearest
    /// ancestor `<a href>` — `None` when the click was not on a link.
    pub fn click_at(&mut self, x: f32, y: f32) -> Option<String> {
        let root = self.layout.clone()?;
        // Layout coordinates are document coordinates; the point is in the
        // viewport, so add the scroll offset.
        let mut best: Option<(usize, NodeId)> = None;
        hit_test(&root, x, y + self.scroll_y, 0, &mut best);
        let (_, node) = best?;
        self.dispatch(node.0, "click");
        let (_, href) = self.anchor_for(node)?;
        self.resolve_href(&href)
    }

    /// The nearest `<a href>` ancestor of `node` (or `node` itself).
    fn anchor_for(&self, node: NodeId) -> Option<(NodeId, String)> {
        let d = self.dom.borrow();
        let mut cur = Some(node);
        while let Some(id) = cur {
            let n = d.node(id);
            if n.tag() == Some("a") {
                if let Some(href) = n.attributes().get("href") {
                    if !href.trim().is_empty() {
                        return Some((id, href.to_string()));
                    }
                }
            }
            cur = n.parent();
        }
        None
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

    /// Recompute styles, layout, display list and pixels from the current DOM.
    pub fn render(&mut self) -> &Canvas {
        swiftforge_css::set_anim_time(self.created.elapsed().as_secs_f64() as f32 * 1000.0);
        let css = self.collect_css();
        let sheet = match self.sheet_cache.take() {
            Some((text, sheet)) if text == css => sheet,
            _ => parse_stylesheet(&css),
        };
        let styles = {
            let d = self.dom.borrow();
            swiftforge_css::cascade_with_viewport(&d, &sheet, self.viewport.width)
        };
        // Hosts re-run this (expensive) pipeline on a timer only while
        // something actually animates.
        self.has_animations = styles.values().any(|s| s.get("animation-name").is_some());
        // Cache inline SVG as rendered images.
        {
            let d = self.dom.borrow();
            for id in d.descendants(d.root()) {
                if d.node(id).tag() == Some("svg") {
                    let xml = serialize_svg(&d, id);
                    let key = format!("__inline_svg_{}", id.0);
                    let _ = swiftforge_render::cache_image(&key, xml.as_bytes());
                }
            }
        }
        // Give <img> elements their intrinsic decoded size when the author did
        // not specify width/height, so a small icon is not stretched to the
        // container width (which produced a large black square).
        {
            let cache = swiftforge_render::image_cache();
            let cache = cache.lock().unwrap();
            let mut d = self.dom.borrow_mut();
            let ids: Vec<_> = d.descendants(d.root());
            for id in ids {
                if d.node(id).tag() != Some("img") { continue; }
                let (src, has_w, has_h) = {
                    let n = d.node(id);
                    let a = n.attributes();
                    (a.get("src").map(|s| s.to_string()), a.contains("width"), a.contains("height"))
                };
                let src = match src { Some(s) => s, None => continue };
                if has_w && has_h { continue; }
                if let Some((w, h, _)) = cache.get(&src) {
                    let n = d.node_mut(id);
                    if !has_w { n.attributes_mut().set("width".to_string(), w.to_string()); }
                    if !has_h { n.attributes_mut().set("height".to_string(), h.to_string()); }
                }
            }
        }
        let root = {
            let d = self.dom.borrow();
            layout_document(&d, &styles, self.viewport.width)
        };
        self.layout = Some(root.clone());
        let mut list = build_display_list(&root);
        // Emit images from <img> elements backed by cached decoded RGBA.
        add_image_paints(&root, &mut list);
        self.display_items = list.items.len();
        // Full content height drives the host scroll range; never smaller than
        // the viewport (so there is nothing to scroll when content fits).
        self.content_height = list.content_bottom().max(self.viewport.height);
        // Keep the laid-out list around: scrolling only translates it, so it
        // can be re-rasterized without re-parsing CSS, re-running the cascade
        // or re-laying out (where nearly all of a real page's render time goes).
        self.list_viewport = (self.viewport.width as usize, self.viewport.height as usize);
        self.display_list = Some(list);
        self.list_scroll = 0.0;
        self.sheet_cache = Some((css, sheet));
        self.redraw()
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
        let mut list = match self.display_list.take() {
            Some(list) if self.list_viewport == (vw, vh) => list,
            other => {
                self.display_list = other;
                return self.render();
            }
        };
        // Clamp, then translate by the delta only: re-translating from the
        // origin on every frame would accumulate rounding error, and rebuilding
        // the list would re-copy every image's pixels.
        let max_scroll = (self.content_height - self.viewport.height).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, max_scroll);
        list.translate_y(self.list_scroll - self.scroll_y);
        self.list_scroll = self.scroll_y;
        self.text_runs = collect_text_runs(&list);
        let canvas = render_without_text(&list, vw, vh);
        self.display_list = Some(list);
        self.last_canvas = Some(canvas);
        self.last_canvas.as_ref().unwrap()
    }

    /// Scroll to `y` (CSS pixels) and re-rasterize from the cached layout.
    pub fn scroll_to(&mut self, y: f32) -> &Canvas {
        self.scroll_y = y.max(0.0);
        self.redraw()
    }

    /// The viewport this page is currently laid out for.
    pub fn viewport(&self) -> Viewport {
        self.viewport
    }

    /// Whether the last render found a running CSS animation.
    pub fn has_animations(&self) -> bool {
        self.has_animations
    }

    fn collect_css(&self) -> String {
        let d = self.dom.borrow();
        let mut css = String::new();
        for id in d.descendants(d.root()) {
            if d.node(id).tag() == Some("style") {
                css.push_str(&d.text_content(id));
                css.push('\n');
            }
        }
        css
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
            if i > 0 { out.push(','); }
            out.push_str(&format!(
                "{{\"x\":{},\"y\":{},\"size\":{},\"r\":{},\"g\":{},\"b\":{},\"text\":{}}}",
                r.x, r.baseline_y, r.font_size, r.color.0, r.color.1, r.color.2,
                json_escape(&r.text)
            ));
        }
        out.push(']');
        out
    }

    /// Fire window "DOMContentLoaded" then "load" handlers (after load).
    pub fn fire_load_events(&mut self) {
        // Update document.readyState.
        if let Some(doc) = self.interp.global().borrow().get("document") {
            doc.as_object().borrow_mut().set("readyState", swiftforge_js::Value::string("complete"));
        }
        for ty in ["DOMContentLoaded", "load"] {
            if ty == "DOMContentLoaded" {
                if let Some(doc) = self.interp.global().borrow().get("document") {
                    doc.as_object().borrow_mut().set("readyState", swiftforge_js::Value::string("interactive"));
                }
            }
            let handlers: Vec<swiftforge_js::Value> = self
                .ctx
                .state
                .window_handlers
                .borrow()
                .iter()
                .filter(|(t, _)| t == ty)
                .map(|(_, cb)| cb.clone())
                .collect();
            for h in handlers {
                let _ = self.interp.invoke(swiftforge_js::Value::Undefined, h, Vec::new());
            }
        }
        if let Some(doc) = self.interp.global().borrow().get("document") {
            doc.as_object().borrow_mut().set("readyState", swiftforge_js::Value::string("complete"));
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
        self.sourcemaps.borrow().get(module_url).and_then(|sm| sm.original_name(line, col).map(|s| s.to_string()))
    }

    /// Set the fetcher for on-demand module loading (dynamic import).
    pub fn set_fetcher(&mut self, f: Rc<dyn swiftforge_net::Fetcher>) {
        self.ctx.set_fetcher(f);
    }

    pub fn set_mirror_root(&mut self, root: &str) {
        self.ctx.state.mirror_root.borrow_mut().clone_from(&root.to_string());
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

fn add_image_paints(root: &swiftforge_layout::LayoutBox, list: &mut swiftforge_display::DisplayList) {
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
                    list.items.push(swiftforge_display::DisplayItem {
                        node: b.node.0,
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

fn serialize_svg(d: &swiftforge_dom::Document, id: swiftforge_dom::NodeId) -> String {
    let mut out = String::new();
    let n = d.node(id);
    if let Some(tag) = n.tag() {
        out.push('<');
        out.push_str(tag);
        for (k, v) in n.attributes().iter() {
            out.push(' ');
            out.push_str(k);
            out.push_str("=\"");
            if k == "fill" || k == "stroke" { out.push_str(&v.replace("currentColor", "#5f6368")); } else { out.push_str(v); }
            out.push('"');
        }
        out.push('>');
        for &c in n.children() {
            out.push_str(&serialize_node(d, c));
        }
        out.push_str("</");
        out.push_str(tag);
        out.push('>');
    }
    out
}

fn serialize_node(d: &swiftforge_dom::Document, id: swiftforge_dom::NodeId) -> String {
    let n = d.node(id);
    match n.kind() {
        swiftforge_dom::NodeKind::Text => n.text().unwrap_or("").to_string(),
        swiftforge_dom::NodeKind::Comment => String::new(),
        _ => {
            if let Some(tag) = n.tag() {
                let mut out = format!("<{tag}");
                for (k, v) in n.attributes().iter() {
                    let vv = if k == "fill" || k == "stroke" { v.replace("currentColor", "#5f6368") } else { v.to_string() };
                    out.push_str(&format!(" {k}=\"{vv}\""));
                }
                out.push('>');
                for &c in n.children() {
                    out.push_str(&serialize_node(d, c));
                }
                out.push_str(&format!("</{tag}>"));
                out
            } else { String::new() }
        }
    }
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

/// Deepest layout box containing the point (document coordinates); later
/// boxes win at the same depth, matching DOM paint order.
fn hit_test<'a>(b: &'a LayoutBox, x: f32, y: f32, depth: usize, best: &mut Option<(usize, NodeId)>) {
    if b.hidden {
        return;
    }
    // Boxes for text runs carry node 0 (they own no DOM element), so they are
    // never the hit — the click belongs to the nearest element box around them
    // — but their children (none) would still be visited.
    if b.node.0 != 0 {
        let r = b.border_rect();
        if r.width > 0.0 && r.height > 0.0 && x >= r.x && x <= r.x + r.width && y >= r.y && y <= r.y + r.height {
            match best {
                Some((d, _)) if *d > depth => {}
                _ => *best = Some((depth, b.node)),
            }
        }
    }
    for c in &b.children {
        hit_test(c, x, y, depth + 1, best);
    }
}
