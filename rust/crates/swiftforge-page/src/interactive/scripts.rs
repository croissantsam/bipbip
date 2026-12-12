//! Running the page's scripts and modules, and the events that follow a load.

use std::rc::Rc;
use swiftforge_js::Value;
use swiftforge_webapi::EventLoop;
use super::*;

impl InteractivePage {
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
        let started = self.script_begin();
        let result = swiftforge_js::parse(src)
            .map_err(|e| e.to_string())
            .and_then(|program| {
                EventLoop::run(&mut self.interp, &self.ctx, &program).map_err(|e| e.to_string())
            });
        self.script_end(started);
        result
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
        let specs = self.module_specs(base);
        if specs.is_empty() {
            return Vec::new();
        }
        let fetcher = self.ctx.state.fetcher.borrow().clone();
        let Some(fetcher) = fetcher else {
            return vec!["module scripts need a fetcher".to_string()];
        };
        self.run_module_specs(base, specs, move |page, entry| {
            crate::navigation::load_module_graph(page, &*fetcher, entry, "")
        })
    }

    /// Like [`Self::run_module_scripts`], but each import level is asked for as
    /// one batch. A renderer uses this: its message loop owns the pipe, so it
    /// sends a whole level before it reads any answer (ADR 0056, D4).
    pub fn run_module_scripts_batched<B>(&mut self, base: &str, batch: &B) -> Vec<String>
    where
        B: Fn(&[String]) -> Vec<Result<swiftforge_net::Response, swiftforge_net::FetchError>>,
    {
        let specs = self.module_specs(base);
        if specs.is_empty() {
            return Vec::new();
        }
        self.run_module_specs(base, specs, |page, entry| {
            crate::navigation::load_module_graph_batched(page, entry, "", batch)
        })
    }

    /// The document's module scripts, in order: `(url, None)` for an external
    /// one, `("", Some(source))` for an inline one.
    fn module_specs(&self, base: &str) -> Vec<(String, Option<String>)> {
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
        specs
    }

    /// Run module specs in document order, loading each graph with `load`.
    fn run_module_specs<L>(
        &mut self,
        base: &str,
        specs: Vec<(String, Option<String>)>,
        load: L,
    ) -> Vec<String>
    where
        L: Fn(&mut InteractivePage, &str) -> Result<(), String>,
    {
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
            if let Err(e) = load(&mut *self, &entry) {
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
        let started = self.script_begin();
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
        self.script_end(started);
    }
    /// Dispatch an event carrying string fields, so a handler sees
    /// `event.key` on a key event.
    pub(super) fn dispatch_with(&mut self, node: u32, event_type: &str, fields: &[(&str, &str)]) {
        EventLoop::dispatch_with(
            &mut self.interp,
            &self.ctx,
            swiftforge_dom::NodeId(node),
            event_type,
            fields,
        );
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
        let started = self.script_begin();
        let r = EventLoop::run_module_source(&mut self.interp, &self.ctx, &source, spec);
        self.script_end(started);
        self.ctx.state.current_script.set(None);
        r.map_err(|e| e.to_string())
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
        // Resource selection first: a `<video>` with a `src` starts loading the
        // way the document does, before `load` reaches a handler that reads
        // `readyState`. Without this the element loads only when something
        // reads a property, and a page that never does never hears
        // `loadedmetadata` and never shows a picture.
        self.ctx.start_media_loads();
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

    /// Lend page `EventSource` its live bodies. A renderer host lends a reader
    /// fed by the browser, because a renderer has no network (ADR 0010); a host
    /// that lends none lets the page read the transport itself.
    pub fn set_stream_opener(
        &mut self,
        opener: Rc<dyn Fn(&str) -> Option<Box<dyn std::io::Read + Send>>>,
    ) {
        self.ctx.set_stream_opener(opener);
    }
    /// Let page script's `fetch` run on a worker instead of holding the
    /// interpreter (ADR 0056, step 2). The transport must be `Send + Sync`;
    /// a page given none keeps the blocking call.
    pub fn set_fetch_dispatch(&mut self, dispatch: swiftforge_webapi::Dispatch) {
        self.ctx.set_fetch_dispatch(dispatch);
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
}

/// Resolve `href` against the document URL, keeping it as written when either
/// side does not parse.
pub(super) fn resolve_url(base: &str, href: &str) -> String {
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
