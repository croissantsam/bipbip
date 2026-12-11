//! A load the shell steps, and can stop (ADR 0054).
//!
//! The pipeline used to be one straight function: the caller was inside it from
//! the first byte to the last, and nothing could interrupt it. Here the same
//! work is a state machine. Each step does one unit — fetch the document, the
//! stylesheet batch, the script batch, one preload, the image batch, the
//! render — and returns to its caller, which can spend its budget elsewhere or
//! stop the load. The order, the policies and the observable result are the
//! ones the straight function produced: this file is that function, cut at its
//! stage boundaries.

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use swiftforge_dom::{Document, NodeId};
use swiftforge_html::parse;
use swiftforge_net::{
    Fetcher, FetcherBroker, LoadOutcome, RedirectPolicy, ReferrerPolicy, ResourceKind,
    ResourceRequest, ResourceScheduler,
};

use crate::interactive::InteractivePage;
use crate::loaders::Loads;
use crate::navigation::{
    base64_decode, csp_header, load_module_graph, load_modules, meta_csp, meta_referrer,
    percent_decode_bytes, referrer_policy_header, resolve, NavigationReport, NavigateOptions,
};
use crate::pipeline::Viewport;

/// The stop flag of a load. The shell sets it from any thread; every step reads
/// it before it does work, so a stop lands at the next stage boundary.
pub type StopFlag = Arc<AtomicBool>;

/// A stop flag that nobody has set.
pub fn stop_flag() -> StopFlag {
    Arc::new(AtomicBool::new(false))
}

/// What one step did.
pub enum LoadStep {
    /// Work remains. Call `step` again.
    Running,
    /// The document is ready: the page and its report.
    Done(Box<InteractivePage>, NavigationReport),
    /// The flag was set. Nothing was committed and the previous page is intact.
    Cancelled,
    /// The load cannot finish. The message is the one the straight function
    /// returned.
    Failed(String),
}

/// One stage of the load. A stage either finishes in one step or carries an
/// index into the list it walks.
enum Stage {
    Fetch,
    Stylesheets,
    Fonts,
    Build,
    Scripts,
    Inline,
    Modules,
    Preloads(usize),
    Images,
    Finish,
    End,
}

/// The load's accumulated state between steps.
pub struct LoadJob<F: Fetcher + Clone + Sync + Send + 'static> {
    fetcher: F,
    url: String,
    viewport: Viewport,
    options: NavigateOptions,
    stage: Stage,
    /// The document's text, and its tree once parsed.
    html: String,
    doc: Option<Document>,
    broker: Option<FetcherBroker<Loads<F>>>,
    base: String,
    response_headers: Vec<(String, String)>,
    referrer_policy: Option<ReferrerPolicy>,
    report: NavigationReport,
    seen: HashSet<String>,
    /// `None` until the page is built: stylesheets and the page's own policies
    /// need the document, and the page needs the stylesheets.
    page: Option<InteractivePage>,
    css: String,
    styles: Vec<String>,
    blocked_styles: Vec<(String, &'static str)>,
    mixed_styles: Vec<String>,
    scripts: Vec<(NodeId, String)>,
    preloads: Vec<String>,
    stop: StopFlag,
    debug_time: bool,
}

impl<F: Fetcher + Clone + Sync + Send + 'static> LoadJob<F> {
    /// Build a load. The stop flag comes from `options.stop`, so a caller that
    /// holds a clone can stop it from another thread.
    pub fn new(fetcher: &F, url: &str, viewport: Viewport, options: NavigateOptions) -> Self {
        let stop = options.stop.clone().unwrap_or_else(stop_flag);
        Self {
            fetcher: fetcher.clone(),
            url: url.to_string(),
            viewport,
            options,
            stage: Stage::Fetch,
            html: String::new(),
            doc: None,
            broker: None,
            base: String::new(),
            response_headers: Vec::new(),
            referrer_policy: None,
            report: NavigationReport::default(),
            seen: HashSet::new(),
            page: None,
            css: String::new(),
            styles: Vec::new(),
            blocked_styles: Vec::new(),
            mixed_styles: Vec::new(),
            scripts: Vec::new(),
            preloads: Vec::new(),
            stop,
            debug_time: std::env::var("SF_DEBUG_TIME").is_ok(),
        }
    }

    /// A clone of the flag this load reads. Setting it stops the load at its
    /// next stage.
    pub fn stop_flag(&self) -> StopFlag {
        self.stop.clone()
    }

    /// Advance the load by at most `budget`. A zero budget runs to the end in
    /// one call, which is what a blocking caller wants.
    pub fn step(&mut self, budget: Duration) -> LoadStep {
        let start = Instant::now();
        let unlimited = budget.is_zero();
        loop {
            if self.stopped() {
                // Subresources already in flight stop too: the scheduler reads
                // the same group.
                self.options.group.cancel();
                return LoadStep::Cancelled;
            }
            let t0 = Instant::now();
            match self.stage {
                Stage::Fetch => match self.fetch_document() {
                    Ok(()) => self.stage = Stage::Stylesheets,
                    Err(e) => return LoadStep::Failed(e),
                },
                Stage::Stylesheets => {
                    self.stylesheets();
                    self.stage = Stage::Fonts;
                }
                Stage::Fonts => {
                    self.fonts();
                    self.stage = Stage::Build;
                }
                Stage::Build => match self.build() {
                    Ok(()) => self.stage = Stage::Scripts,
                    Err(e) => return LoadStep::Failed(e),
                },
                Stage::Scripts => {
                    self.scripts();
                    self.stage = Stage::Inline;
                }
                Stage::Inline => {
                    self.inline();
                    self.stage = Stage::Modules;
                }
                Stage::Modules => {
                    self.modules();
                    self.stage = Stage::Preloads(0);
                }
                Stage::Preloads(i) => {
                    if i < self.preloads.len() {
                        let src = self.preloads[i].clone();
                        self.preload(&src);
                        self.stage = Stage::Preloads(i + 1);
                    } else {
                        self.stage = Stage::Images;
                    }
                }
                Stage::Images => {
                    self.images();
                    self.stage = Stage::Finish;
                }
                Stage::Finish => {
                    self.finish();
                    self.stage = Stage::End;
                }
                Stage::End => {
                    let page = self.page.take().expect("the page exists when the load ends");
                    return LoadStep::Done(Box::new(page), std::mem::take(&mut self.report));
                }
            }
            if self.debug_time {
                eprintln!("[time] {:?} {:?}", self.stage_name(), t0.elapsed());
            }
            if !unlimited && start.elapsed() >= budget {
                return LoadStep::Running;
            }
        }
    }

    fn stage_name(&self) -> &'static str {
        match self.stage {
            Stage::Fetch => "fetch",
            Stage::Stylesheets => "stylesheets",
            Stage::Fonts => "fonts",
            Stage::Build => "build",
            Stage::Scripts => "scripts",
            Stage::Inline => "inline",
            Stage::Modules => "modules",
            Stage::Preloads(_) => "preload",
            Stage::Images => "images",
            Stage::Finish => "finish",
            Stage::End => "end",
        }
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// The document, and the plan that follows it.
    fn fetch_document(&mut self) -> Result<(), String> {
        let cache = self.options.cache.clone();
        // The document itself is a cached load too: a fresh copy of a page
        // answers a second navigation without a request.
        let doc_loads = Loads::new(self.fetcher.clone(), cache.clone());
        let resp = doc_loads
            .fetch(&self.url, RedirectPolicy::default())
            .map_err(|e| e.to_string())?;
        self.response_headers = resp.headers.clone();
        let resource = resp.into_resource();
        if !resource.is_html() {
            return Err(format!(
                "expected HTML at {}, got content-type {}",
                self.url, resource.content_type
            ));
        }
        let final_url = resource.url.clone();
        self.html = resource.text();

        // Everything after the document goes through the broker (ADR 0010,
        // phase 2): it owns the cookie jar for this navigation and attaches the
        // Origin/Referer that belong to this document. Page script cannot.
        let doc = parse(&self.html);

        // The cache sits *under* the broker, not over it: the broker rebuilds
        // each request to attach its identity, so a cache above it would hand
        // over the revalidation headers the broker then drops, and no `304`
        // would ever come back.
        let mut broker = FetcherBroker::new(Loads::new(self.fetcher.clone(), cache));
        broker.set_document(&final_url);
        // The document's own `Referrer-Policy` decides how much of its URL each
        // request carries (ADR 0010). A response header wins; only without one
        // does the document's `<meta name="referrer">` apply.
        self.referrer_policy =
            referrer_policy_header(&self.response_headers).or_else(|| meta_referrer(&doc));
        if let Some(policy) = self.referrer_policy {
            broker.set_referrer_policy(policy);
        }

        self.base = final_url.clone();
        self.report = NavigationReport {
            final_url,
            ..Default::default()
        };
        self.plan_styles(&doc);
        self.doc = Some(doc);
        self.broker = Some(broker);
        Ok(())
    }

    /// Read the document's stylesheet links: what to fetch, and what the policy
    /// refuses before any fetch happens.
    fn plan_styles(&mut self, doc: &Document) {
        let final_url = self.base.clone();
        // CSP: stylesheets are fetched before the page exists, so the
        // document's policy is read here (header first, `<meta>` only when the
        // header carried none) and a refusal is reported once the page — and its
        // console — does.
        let style_policy = csp_header(&self.response_headers)
            .or_else(|| meta_csp(doc))
            .and_then(|policy| crate::csp::SubresourcePolicy::styles(&policy));
        for id in doc.descendants(doc.root()) {
            let node = doc.node(id);
            if node.tag() != Some("link") {
                continue;
            }
            let is_sheet = node
                .attributes()
                .get("rel")
                .map(|r| r.eq_ignore_ascii_case("stylesheet"))
                .unwrap_or(false);
            let href = match node.attributes().get("href") {
                Some(href) if is_sheet => href,
                _ => continue,
            };
            let abs = resolve(&final_url, href);
            // Mixed content first: no policy can re-enable it.
            if swiftforge_origin::is_mixed_content(&final_url, &abs) {
                self.mixed_styles.push(abs);
                continue;
            }
            if let Some(policy) = &style_policy {
                if !policy.allows_url(&abs, &final_url) {
                    self.blocked_styles.push((abs, policy.directive()));
                    continue;
                }
            }
            self.styles.push(abs);
        }
    }

    /// Every stylesheet, fetched together and appended in document order.
    ///
    /// The scheduler answers one outcome per request in the order asked, so
    /// the cascade still sees `link` 1 before `link` 2 however the answers
    /// arrive (ADR 0056, D4). The broker is the dispatch, so each request keeps
    /// the document's identity and the cache under it.
    fn stylesheets(&mut self) {
        let mut sources: Vec<String> = Vec::new();
        for src in self.styles.iter() {
            if self.seen.insert(src.clone()) {
                sources.push(src.clone());
            }
        }
        let requests: Vec<ResourceRequest> = sources
            .iter()
            .map(|src| ResourceRequest::get(src.clone(), ResourceKind::Style))
            .collect();
        let outcomes = {
            let broker = self.broker.as_ref().expect("the broker exists with the document");
            let dispatch = |req: &ResourceRequest| broker.fetch_resource(req);
            ResourceScheduler::default().load(&dispatch, requests, &self.options.group)
        };
        for (src, outcome) in sources.into_iter().zip(outcomes) {
            match outcome {
                LoadOutcome::Fetched(r) => {
                    let res = r.into_resource();
                    if res.is_css() {
                        self.css.push_str(&res.text());
                        self.css.push('\n');
                        self.report.stylesheets += 1;
                    }
                }
                LoadOutcome::Cancelled => self.report.cancelled += 1,
                LoadOutcome::Failed(e) => self.report.failed.push(format!("{src}: {e}")),
            }
        }
    }

    /// The `@font-face` files the fetched stylesheets name, fetched and bound to
    /// their families before the page exists.
    ///
    /// The cascade decides whether a declared family is real, so the face has to
    /// be registered before the first cascade (`swiftforge-css/src/fonts.rs`).
    /// A `data:` source is not fetched here: the page decodes it itself when it
    /// paints, and a face this stage cannot register stays unloaded, so the next
    /// family takes over as before.
    fn fonts(&mut self) {
        // External sheets and the document's own `<style>` elements: a page can
        // declare a face in either.
        let mut css = self.css.clone();
        if let Some(doc) = self.doc.as_ref() {
            for id in doc.descendants(doc.root()) {
                if doc.node(id).tag() == Some("style") {
                    css.push_str(&doc.text_content(id));
                    css.push('\n');
                }
            }
        }
        if css.trim().is_empty() {
            return;
        }
        let sheet = swiftforge_css::parse_stylesheet(&css);
        if sheet.fonts.is_empty() {
            return;
        }
        let base = self.base.clone();
        let mut sources: Vec<(String, String)> = Vec::new();
        for face in sheet.fonts.values() {
            let Some(src) = crate::interactive::face_source(&face.src) else {
                continue;
            };
            if src.starts_with("data:") {
                continue; // the page binds these as it paints
            }
            let abs = resolve(&base, &src);
            // Mixed content first: no policy can re-enable it.
            if swiftforge_origin::is_mixed_content(&base, &abs) {
                continue;
            }
            if !self.seen.insert(abs.clone()) {
                continue;
            }
            sources.push((face.family.clone(), abs));
        }
        if sources.is_empty() {
            return;
        }
        let requests: Vec<ResourceRequest> = sources
            .iter()
            .map(|(_, url)| ResourceRequest::get(url.clone(), ResourceKind::Font))
            .collect();
        let outcomes = {
            let broker = self.broker.as_ref().expect("the broker exists with the document");
            let dispatch = |req: &ResourceRequest| broker.fetch_resource(req);
            ResourceScheduler::default().load(&dispatch, requests, &self.options.group)
        };
        for ((family, url), outcome) in sources.iter().zip(outcomes) {
            match outcome {
                LoadOutcome::Fetched(r) => {
                    let res = r.into_resource();
                    if swiftforge_text::bind_face(family, &res.body) {
                        self.report.fonts += 1;
                    }
                }
                LoadOutcome::Cancelled => self.report.cancelled += 1,
                LoadOutcome::Failed(e) => self.report.failed.push(format!("{url}: {e}")),
            }
        }
    }

    /// Create the page with the stylesheets applied, and read the script srcs.
    fn build(&mut self) -> Result<(), String> {
        let doc = self.doc.as_ref().expect("the document is in before the page");
        let base = self.base.clone();
        let html = std::mem::take(&mut self.html);
        let mut page = InteractivePage::new(&html, self.viewport);
        // Page script's own `fetch` and iframe loads share the cache: same
        // broker, same rules, so a cached answer is never reachable by a path
        // that skipped the identity checks.
        if let Some(broker) = self.broker.as_ref() {
            page.set_fetcher(Rc::new(broker.clone()));
            // The same broker, shared with the fetch workers: a page script's
            // `fetch` runs off the interpreter and keeps the document's
            // identity and cookies (ADR 0056, step 2).
            let fetch_broker = broker.clone();
            page.set_fetch_dispatch(std::sync::Arc::new(
                move |req: &swiftforge_net::FetchRequest| {
                    swiftforge_net::Fetcher::fetch_request(&fetch_broker, req)
                },
            ));
        }
        page.set_page_url(self.base.clone());
        // `Cross-Origin-Opener-Policy` and `Cross-Origin-Embedder-Policy`
        // together make the document cross-origin isolated. That is what lets
        // its scripts build a `SharedArrayBuffer`, and it is read here, before
        // any script runs.
        if swiftforge_origin::isolation::cross_origin_isolated(&self.response_headers) {
            page.set_cross_origin_isolated(true);
        }
        // CSP: the response header is the document's policy, and a `<meta>` can
        // add one only when the response carried none (ADR 0010, phase 5).
        if let Some(policy) = csp_header(&self.response_headers) {
            page.set_csp(&policy);
        }
        if let Some(policy) = self.referrer_policy {
            page.set_referrer_policy(policy);
        }
        page.apply_meta_csp();
        for (url, directive) in std::mem::take(&mut self.blocked_styles) {
            page.log(format!("CSP: stylesheet blocked by {directive} ({url})"));
        }
        for url in std::mem::take(&mut self.mixed_styles) {
            page.log(format!(
                "Mixed content: blocked {url} (loaded by an https document)"
            ));
        }
        let css = std::mem::take(&mut self.css);
        if !css.is_empty() {
            page.add_author_css(&css);
        }

        // External scripts (classic). Keep the node id so
        // `document.currentScript` resolves during execution (webpack/Next.js
        // read `currentScript.src`).
        self.scripts = doc
            .descendants(doc.root())
            .into_iter()
            .filter(|&id| {
                doc.node(id).tag() == Some("script")
                    && doc
                        .node(id)
                        .attributes()
                        .get("type")
                        .map(|t| !t.eq_ignore_ascii_case("module"))
                        .unwrap_or(true)
            })
            .filter_map(|id| {
                let src = doc.node(id).attributes().get("src")?;
                let url = resolve(&base, src);
                // CSP: a blocked script is never fetched.
                if !page.allow_external_script(&url) {
                    return None;
                }
                Some((id, url))
            })
            .collect();
        self.page = Some(page);
        Ok(())
    }

    /// Every classic script, fetched together and run in document order.
    ///
    /// A script's source may arrive before an earlier one's, but it runs only
    /// after it, so a page's own order is what it reads from the DOM (ADR 0056,
    /// D4). A failed fetch is reported and the next script still runs (D8).
    fn scripts(&mut self) {
        let mut pending: Vec<(NodeId, String)> = Vec::new();
        for (sid, src) in self.scripts.iter() {
            if self.seen.insert(src.clone()) {
                pending.push((*sid, src.clone()));
            }
        }
        let requests: Vec<ResourceRequest> = pending
            .iter()
            .map(|(_, src)| ResourceRequest::get(src.clone(), ResourceKind::Script))
            .collect();
        let outcomes = {
            let broker = self.broker.as_ref().expect("the broker exists with the document");
            let dispatch = |req: &ResourceRequest| broker.fetch_resource(req);
            ResourceScheduler::default().load(&dispatch, requests, &self.options.group)
        };
        for ((sid, src), outcome) in pending.into_iter().zip(outcomes) {
            match outcome {
                LoadOutcome::Fetched(r) => {
                    let res = r.into_resource();
                    let page = self.page.as_mut().expect("the page exists before a script");
                    if let Err(e) = page.run_script_as(&res.text(), sid) {
                        self.report.failed.push(format!("{src}: script error: {e}"));
                    } else {
                        self.report.scripts += 1;
                    }
                }
                LoadOutcome::Cancelled => self.report.cancelled += 1,
                LoadOutcome::Failed(e) => self.report.failed.push(format!("{src}: {e}")),
            }
        }
    }

    /// Inline classic scripts, in one step: they run from text already in hand.
    fn inline(&mut self) {
        let doc = self.doc.as_ref().expect("the document is in");
        let page = self.page.as_mut().expect("the page exists before a script");
        let inline_count = doc
            .descendants(doc.root())
            .into_iter()
            .filter(|&id| {
                doc.node(id).tag() == Some("script")
                    && doc.node(id).attributes().get("src").is_none()
                    && doc
                        .node(id)
                        .attributes()
                        .get("type")
                        .map(|t| !t.eq_ignore_ascii_case("module"))
                        .unwrap_or(true)
                    // A blocked script does not count as run (and is reported
                    // once, when the executor skips it).
                    && page.policy_allows_inline()
            })
            .count();
        if let Err(e) = page.run_inline_scripts_err() {
            self.report.failed.push(format!("inline script: {e}"));
        } else {
            self.report.scripts += inline_count;
        }
    }

    /// ES modules, and the modulepreload links that follow them.
    fn modules(&mut self) {
        let doc = self.doc.as_ref().expect("the document is in");
        let base = self.base.clone();
        let group = self.options.group.clone();
        {
            let Self { page, broker, seen, report, .. } = self;
            let broker = broker.as_ref().expect("the broker exists");
            // The same dispatch the stylesheet and image batches use, so a
            // module script keeps the document's identity and cookies.
            let dispatch = |req: &swiftforge_net::ResourceRequest| broker.fetch_resource(req);
            load_modules(
                page.as_mut().expect("the page exists before modules"),
                doc,
                &base,
                &dispatch,
                &group,
                seen,
                report,
            );
        }
        // Modulepreload links: register their sources so dynamic import()
        // resolves.
        self.preloads = doc
            .descendants(doc.root())
            .into_iter()
            .filter(|&id| {
                doc.node(id).tag() == Some("link")
                    && doc
                        .node(id)
                        .attributes()
                        .get("rel")
                        .map(|r| r.eq_ignore_ascii_case("modulepreload"))
                        .unwrap_or(false)
            })
            .filter_map(|id| doc.node(id).attributes().get("href").map(|s| resolve(&base, s)))
            .collect();
    }

    /// One modulepreload.
    fn preload(&mut self, src: &str) {
        if !self.seen.insert(src.to_string()) {
            return;
        }
        let base = self.base.clone();
        {
            let page = self.page.as_mut().expect("the page exists before a preload");
            // The entry module's own imports are already registered;
            // re-fetching the same multi-megabyte chunks cost seconds per
            // navigation.
            if page.has_module(src) || page.has_module(src.trim_start_matches(&base)) {
                return;
            }
            let broker = self.broker.as_ref().expect("the broker exists");
            let _ = load_module_graph(page, broker, src, &base);
        }
    }

    /// Images: fetched, decoded, cached, rendered as `Paint::Image`.
    fn images(&mut self) {
        let doc = self.doc.as_ref().expect("the document is in");
        let base = self.base.clone();
        let page = self.page.as_mut().expect("the page exists before images");
        let mut requests: Vec<ResourceRequest> = Vec::new();
        let mut keys: Vec<(String, String)> = Vec::new();
        let mut inline_images = 0usize;
        for id in doc.descendants(doc.root()) {
            if doc.node(id).tag() != Some("img") {
                continue;
            }
            let (raw, abs) = match doc.node(id).attributes().get("src") {
                Some(s) => (s.to_string(), resolve(&base, s)),
                None => continue,
            };
            if !self.seen.insert(abs.clone()) {
                continue;
            }
            // `img-src` applies before the bytes are fetched — and to `data:`
            // too.
            if !page.allow_image(&abs) {
                continue;
            }
            // Inline `data:` images (e.g. base64 PNG) are decoded directly.
            if let Some(rest) = raw.strip_prefix("data:") {
                if let Some(comma) = rest.find(',') {
                    let meta = &rest[..comma];
                    let payload = &rest[comma + 1..];
                    let bytes = if meta.contains(";base64") {
                        base64_decode(payload)
                    } else {
                        percent_decode_bytes(payload)
                    };
                    if !bytes.is_empty() {
                        let _ = swiftforge_render::cache_image(&raw, &bytes);
                        inline_images += 1;
                    }
                }
                continue;
            }
            requests.push(ResourceRequest::get(abs.clone(), ResourceKind::Image));
            keys.push((raw, abs));
        }
        let report = &mut self.report;
        report.images += inline_images;

        // Images go through the resource scheduler, not one after another: four
        // at once (at most six to one host). The dispatch is the broker, so
        // every request still carries this document's identity — the scheduler
        // is an ordering layer, never a second way to the network.
        let broker = self.broker.as_ref().expect("the broker exists");
        let dispatch = |req: &ResourceRequest| broker.fetch_resource(req);
        let outcomes = ResourceScheduler::default().load(&dispatch, requests, &self.options.group);
        for ((raw, abs), outcome) in keys.iter().zip(outcomes) {
            match outcome {
                LoadOutcome::Fetched(r) => {
                    let res = r.into_resource();
                    let _ = swiftforge_render::cache_image(abs, &res.body);
                    let _ = swiftforge_render::cache_image(raw, &res.body);
                    self.report.images += 1;
                }
                LoadOutcome::Cancelled => self.report.cancelled += 1,
                LoadOutcome::Failed(e) => self.report.failed.push(format!("{abs}: {e}")),
            }
        }
    }

    /// The document's scripts are done, so its deferred work can start, and the
    /// page paints its first frame.
    fn finish(&mut self) {
        let page = self.page.as_mut().expect("the page exists before the render");
        page.fire_load_events_once();
        page.render();
    }
}
