//! Real navigation: fetch a document over HTTP(S) via a [`Fetcher`], discover
//! and load subresources (stylesheets, scripts, modules, images), and build an
//! interactive page. Relative URLs are resolved against the document URL.

use std::collections::HashSet;
use std::time::Duration;

use swiftforge_net::{
    FetchError, Fetcher, LoadGroup, LoadOutcome, RedirectPolicy, ResourceKind, ResourceRequest,
    ResourceScheduler, Response,
};

use crate::interactive::InteractivePage;
use crate::load::{LoadStep, StopFlag};
use crate::pipeline::Viewport;

/// The error a navigation answers when its stop flag was set. A cancellation is
/// not a failure: nothing went wrong, the navigation stopped wanting the page
/// (ADR 0054).
pub const CANCELLED: &str = "load cancelled";

/// True when an error string is [`CANCELLED`].
pub fn is_cancelled(message: &str) -> bool {
    message == CANCELLED
}

/// Summary of a navigation's subresource loading.
#[derive(Debug, Default)]
pub struct NavigationReport {
    pub final_url: String,
    pub stylesheets: usize,
    pub scripts: usize,
    pub images: usize,
    /// `@font-face` files fetched over `http(s)` and bound to their family.
    pub fonts: usize,
    /// Requests the navigation's group cancelled. A cancellation is not a
    /// failure: nothing went wrong, the navigation stopped wanting them.
    pub cancelled: usize,
    pub failed: Vec<String>,
}

/// What one navigation loads, and the group that can stop it.
#[derive(Default)]
pub struct NavigateOptions {
    /// The HTTP cache under the broker. `None` (the default) loads from the
    /// network only, so a test never writes to the user's disk.
    pub cache: Option<swiftforge_net::DiskCache>,
    /// The loads this navigation owns. A caller that holds a clone can cancel
    /// them — a new navigation replacing this one does exactly that — and the
    /// scheduler then issues no further request for them.
    pub group: LoadGroup,
    /// The load's stop flag. A caller that keeps a clone can set it from
    /// another thread and the load stops at its next stage. `None` (the
    /// default) makes one flag nobody else holds, so nothing can stop it.
    pub stop: Option<StopFlag>,
}

/// Navigate to `url`, loading the document and its subresources, and return a
/// ready-to-render interactive page plus a report.
///
/// The loads go through the disk cache only when `SF_CACHE_DIR` names a
/// directory; see [`crate::loaders`]. Images are dispatched through the
/// resource scheduler; scripts and stylesheets keep document order.
pub fn navigate<F>(fetcher: &F, url: &str, viewport: Viewport) -> Result<(InteractivePage, NavigationReport), String>
where
    F: Fetcher + Clone + Sync + Send + 'static,
{
    let options = NavigateOptions {
        cache: crate::loaders::cache_from_env(),
        ..Default::default()
    };
    navigate_with_options(fetcher, url, viewport, options)
}

/// Navigate with an explicit HTTP cache: what `navigate` does when
/// `SF_CACHE_DIR` is set, for a host or a test that owns the directory.
pub fn navigate_with_cache<F>(
    fetcher: &F,
    url: &str,
    viewport: Viewport,
    cache: swiftforge_net::DiskCache,
) -> Result<(InteractivePage, NavigationReport), String>
where
    F: Fetcher + Clone + Sync + Send + 'static,
{
    let options = NavigateOptions {
        cache: Some(cache),
        ..Default::default()
    };
    navigate_with_options(fetcher, url, viewport, options)
}

/// Navigate with the cache and the load group a caller chose.
pub fn navigate_with_options<F>(
    fetcher: &F,
    url: &str,
    viewport: Viewport,
    options: NavigateOptions,
) -> Result<(InteractivePage, NavigationReport), String>
where
    F: Fetcher + Clone + Sync + Send + 'static,
{
    // One load path: the blocking call is the stepper with no budget, so every
    // caller and every test runs the stage machine the shell runs (ADR 0054).
    let mut job = crate::load::LoadJob::new(fetcher, url, viewport, options);
    loop {
        match job.step(Duration::ZERO) {
            LoadStep::Running => continue,
            LoadStep::Done(page, report) => return Ok((*page, report)),
            LoadStep::Cancelled => return Err(CANCELLED.to_string()),
            LoadStep::Failed(message) => return Err(message),
        }
    }
}

/// The document's `<script type="module">` sources, fetched as one batch and
/// then registered and run in document order.
///
/// A module script is a subresource like a stylesheet: the scheduler fetches
/// them together, so script *N* does not wait for *N+1* to leave. Evaluation
/// keeps the document's order, not the answers' (ADR 0056 D4).
pub(crate) fn load_modules<D>(
    page: &mut InteractivePage,
    doc: &swiftforge_dom::Document,
    base: &str,
    dispatch: &D,
    group: &LoadGroup,
    seen: &mut HashSet<String>,
    report: &mut NavigationReport,
) where
    D: Fn(&ResourceRequest) -> Result<Response, FetchError> + Sync,
{
    let specs: Vec<Option<String>> = doc
        .descendants(doc.root())
        .into_iter()
        .filter(|&id| {
            doc.node(id).tag() == Some("script")
                && doc.node(id)
                    .attributes()
                    .get("type")
                    .map(|t| t.eq_ignore_ascii_case("module"))
                    .unwrap_or(false)
        })
        .map(|id| doc.node(id).attributes().get("src").map(|s| resolve(base, s)))
        .collect();
    let mut urls: Vec<String> = Vec::new();
    for src in specs {
        let Some(url) = src else { continue };
        // CSP applies to module scripts too.
        if !page.allow_external_script(&url) {
            continue;
        }
        if !seen.insert(url.clone()) {
            continue;
        }
        urls.push(url);
    }
    if urls.is_empty() {
        return;
    }
    let requests: Vec<ResourceRequest> = urls
        .iter()
        .map(|url| ResourceRequest::get(url.clone(), ResourceKind::Module))
        .collect();
    let outcomes = ResourceScheduler::default().load(dispatch, requests, group);
    let mut registered: HashSet<String> = HashSet::new();
    for (url, outcome) in urls.into_iter().zip(outcomes) {
        match outcome {
            LoadOutcome::Fetched(r) => {
                let source = r.into_resource().text();
                // Register under the absolute URL and its path so relative
                // and absolute specifiers resolve.
                page.register_module(&url, &source);
                // The imports are known now, so they go out as their own
                // batches before the module runs: the interpreter never waits
                // for an import it could have asked for early (ADR 0056 D4).
                if let Err(e) = register_module_graph(page, dispatch, group, &url, &mut registered)
                {
                    report.failed.push(e);
                    continue;
                }
                if let Err(e) = page.run_module(&url) {
                    report.failed.push(format!("{url}: module error: {e}"));
                } else {
                    report.scripts += 1;
                }
            }
            LoadOutcome::Cancelled => report.cancelled += 1,
            LoadOutcome::Failed(e) => report.failed.push(format!("{url}: {e}")),
        }
    }
}

/// Register a module's import graph, one level at a time.
///
/// A specifier is known only once its parent's source has arrived, so the graph
/// is walked breadth first: every import of a level is fetched in the same
/// scheduler batch, then registered, then its own imports are collected for the
/// next level. Evaluation order is the module system's, from the entry, so
/// registration order changes nothing observable (ADR 0056 D4).
fn register_module_graph<D>(
    page: &mut InteractivePage,
    dispatch: &D,
    group: &LoadGroup,
    entry: &str,
    seen: &mut HashSet<String>,
) -> Result<(), String>
where
    D: Fn(&ResourceRequest) -> Result<Response, FetchError> + Sync,
{
    let mut wave: Vec<String> = match page.module_source(entry) {
        Some(source) => extract_imports(&source)
            .into_iter()
            .filter(|spec| !spec.starts_with("http"))
            .map(|spec| resolve(entry, &spec))
            .collect(),
        None => Vec::new(),
    };
    while !wave.is_empty() {
        let mut wanted: Vec<(usize, String)> = Vec::new();
        for (index, url) in wave.iter().enumerate() {
            if !seen.insert(url.clone()) || page.has_module(url) {
                continue;
            }
            wanted.push((index, url.clone()));
        }
        let requests: Vec<ResourceRequest> = wanted
            .iter()
            .map(|(_, url)| ResourceRequest::get(url.clone(), ResourceKind::Module))
            .collect();
        let outcomes = ResourceScheduler::default().load(dispatch, requests, group);
        let mut sources: Vec<Option<String>> = (0..wave.len()).map(|_| None).collect();
        for ((index, url), outcome) in wanted.into_iter().zip(outcomes) {
            match outcome {
                LoadOutcome::Fetched(response) => {
                    sources[index] = Some(response.into_resource().text())
                }
                LoadOutcome::Cancelled => return Err(CANCELLED.to_string()),
                LoadOutcome::Failed(error) => return Err(format!("{url}: {error}")),
            }
        }
        for (index, url) in wave.iter().enumerate() {
            if let Some(source) = sources[index].take() {
                page.register_module(url, &source);
            }
        }
        let mut next = Vec::new();
        for url in wave.drain(..) {
            let Some(source) = page.module_source(&url) else {
                continue;
            };
            for spec in extract_imports(&source) {
                if spec.starts_with("http") {
                    continue;
                }
                let absolute = resolve(&url, &spec);
                if !seen.contains(&absolute) {
                    next.push(absolute);
                }
            }
        }
        wave = next;
    }
    Ok(())
}

/// Resolve a possibly-relative URL against a base.
pub(crate) fn resolve(base: &str, href: &str) -> String {
    if let Ok(b) = url::Url::parse(base) {
        if let Ok(u) = b.join(href) {
            return u.to_string();
        }
    }
    // Path-like base (no scheme): join and normalize.
    if href.starts_with('/') {
        return href.to_string();
    }
    let dir = match base.rfind('/') {
        Some(i) => &base[..=i],
        None => "",
    };
    let joined = format!("{dir}{href}");
    let mut parts: Vec<&str> = Vec::new();
    for seg in joined.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}
/// Recursively fetch a module's import graph and register each module source
/// under its absolute URL and its root-relative path, so relative and absolute
/// import specifiers resolve. `root` is the suite root URL prefix to strip.
pub fn load_module_graph<F: Fetcher + ?Sized>(
    page: &mut InteractivePage,
    fetcher: &F,
    entry_url: &str,
    root_prefix: &str,
) -> Result<(), String> {
    let mut seen = HashSet::new();
    let mut stack = vec![entry_url.to_string()];
    while let Some(url) = stack.pop() {
        if !seen.insert(url.clone()) {
            continue;
        }
        // An entry may already be registered (an inline module, whose source
        // never came from the network): never fetch that synthetic URL.
        let source = match page.module_source(&url) {
            Some(src) => src,
            None => {
                let resp = fetcher
                    .fetch(&url, RedirectPolicy::default())
                    .map_err(|e| format!("{url}: {e}"))?;
                resp.into_resource().text()
            }
        };
        // Register under absolute URL and root-relative path.
        page.register_module(&url, &source);
        // Load the source map (for minified name linking).
        if let Some(map_url) = extract_sourcemap_url(&source) {
            let abs = resolve(&url, &map_url);
            if let Ok(r) = fetcher.fetch(&abs, RedirectPolicy::default()) {
                let map_json = r.into_resource().text();
                if let Some(sm) = crate::sourcemap::SourceMap::parse(&map_json) {
                    page.set_sourcemap(url.clone(), sm);
                }
            }
        }
        if let Some(rel) = url.strip_prefix(root_prefix) {
            page.register_module(rel, &source);
        }
        // Parse import specifiers and enqueue resolved absolute URLs.
        for spec in extract_imports(&source) {
            if spec.starts_with("http") {
                continue;
            }
            let abs = resolve(&url, &spec);
            stack.push(abs);
        }
    }
    Ok(())
}

/// Fetch a module's import graph, asking `batch` for one level at a time.
///
/// `batch` receives the URLs of one level and answers them in that order. A
/// renderer uses this because its message loop is the pipe's only reader: it
/// must send the whole level before it reads any answer, so the batching can
/// only happen on the caller's side (ADR 0056, D4).
pub fn load_module_graph_batched<B>(
    page: &mut InteractivePage,
    entry_url: &str,
    root_prefix: &str,
    batch: &B,
) -> Result<(), String>
where
    B: Fn(&[String]) -> Vec<Result<Response, FetchError>>,
{
    let mut seen = HashSet::new();
    let mut wave = vec![entry_url.to_string()];
    while !wave.is_empty() {
        // A level is fetched as one batch; a module already registered (an
        // inline entry) never goes to the network.
        let mut wanted: Vec<(usize, String)> = Vec::new();
        for (index, url) in wave.iter().enumerate() {
            if !seen.insert(url.clone()) {
                continue;
            }
            if page.module_source(url).is_none() {
                wanted.push((index, url.clone()));
            }
        }
        let urls: Vec<String> = wanted.iter().map(|(_, url)| url.clone()).collect();
        let mut answers = batch(&urls).into_iter();
        let mut sources: Vec<Option<String>> = (0..wave.len()).map(|_| None).collect();
        for (index, url) in wanted {
            match answers.next() {
                Some(Ok(response)) => sources[index] = Some(response.into_resource().text()),
                Some(Err(error)) => return Err(format!("{url}: {error}")),
                None => return Err(format!("{url}: no answer")),
            }
        }
        for (index, url) in wave.iter().enumerate() {
            if let Some(source) = sources[index].take() {
                page.register_module(url, &source);
            }
        }
        let mut next = Vec::new();
        for url in wave.drain(..) {
            let Some(source) = page.module_source(&url) else {
                continue;
            };
            // The source map gives minified names a line and a source.
            if let Some(map_url) = extract_sourcemap_url(&source) {
                let absolute = resolve(&url, &map_url);
                if let Some(Ok(response)) = batch(&[absolute]).into_iter().next() {
                    let map_json = response.into_resource().text();
                    if let Some(sm) = crate::sourcemap::SourceMap::parse(&map_json) {
                        page.set_sourcemap(url.clone(), sm);
                    }
                }
            }
            if let Some(rel) = url.strip_prefix(root_prefix) {
                page.register_module(rel, &source);
            }
            for spec in extract_imports(&source) {
                if spec.starts_with("http") {
                    continue;
                }
                let absolute = resolve(&url, &spec);
                if !seen.contains(&absolute) {
                    next.push(absolute);
                }
            }
        }
        wave = next;
    }
    Ok(())
}

/// Extract the sourceMappingURL from a //# or /*# comment.
fn extract_sourcemap_url(src: &str) -> Option<String> {
    for pat in ["//# sourceMappingURL=", "/*# sourceMappingURL="] {
        if let Some(i) = src.find(pat) {
            let rest = &src[i + pat.len()..];
            let end = rest.find(['\n', ' ', '*', '\r']).unwrap_or(rest.len());
            let u = rest[..end].trim();
            if !u.is_empty() { return Some(u.to_string()); }
        }
    }
    None
}

/// Extract static import/export-from/dynamic-import specifiers from source.
/// Requires `import`/`from` as whole words to avoid matching identifiers.
fn extract_imports(src: &str) -> Vec<String> {
    let mut out = Vec::new();
    let b = src.as_bytes();
    let mut i = 0;
    let is_word = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'$';
    while i < b.len() {
        if !src.is_char_boundary(i) { i += 1; continue; }
        let kw = if src[i..].starts_with("import") {
            Some(6)
        } else if src[i..].starts_with("from") {
            Some(4)
        } else {
            None
        };
        if let Some(len) = kw {
            let prev_dot = i > 0 && b[i - 1] == b'.';
            let before_ok = (i == 0 || !is_word(b[i - 1])) && !prev_dot;
            let after_ok = i + len >= b.len() || !is_word(b[i + len]);
            if before_ok && after_ok {
                let start = i + len;
                if start <= src.len() && src.is_char_boundary(start) {
                    let rest = &src[start..];
                    if let Some(q) = rest.find(['"', '\'']) {
                        let after = &rest[q + 1..];
                        if let Some(end) = after.find(['"', '\'']) {
                            let spec = &after[..end];
                            if !spec.is_empty() && !spec.contains(' ') {
                                out.push(spec.to_string());
                            }
                        }
                    }
                }
            }
        }
        i += 1;
    }
    out
}

/// Bytes of a `data:` URL, base64 or percent-encoded. `None` for any other URL,
/// so a caller can tell "not inline" from "inline and empty".
///
/// `drawImage` needs it synchronously: a canvas draw cannot wait for a fetch, and
/// a `data:` image carries its own bytes.
pub(crate) fn decode_data_url(url: &str) -> Option<Vec<u8>> {
    let rest = url.strip_prefix("data:")?;
    let comma = rest.find(',')?;
    let meta = &rest[..comma];
    let payload = &rest[comma + 1..];
    let bytes = if meta.contains(";base64") {
        base64_decode(payload)
    } else {
        percent_decode_bytes(payload)
    };
    if bytes.is_empty() {
        None
    } else {
        Some(bytes)
    }
}

/// Decode standard base64 (with optional padding) into bytes.
pub(crate) fn base64_decode(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let mut buf = 0u32;
    let mut bits = 0u32;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => continue,
        } as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    out
}

/// Decode a percent-encoded `data:` payload (non-base64) into bytes.
pub(crate) fn percent_decode_bytes(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                let hex = std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(v) => { out.push(v); i += 3; }
                    Err(_) => { out.push(b[i]); i += 1; }
                }
            }
            c => { out.push(c); i += 1; }
        }
    }
    out
}

/// The document's `Referrer-Policy`, if its response named one. Several
/// headers form one list, the last token the engine understands winning.
pub fn referrer_policy_header(
    headers: &[(String, String)],
) -> Option<swiftforge_origin::ReferrerPolicy> {
    swiftforge_origin::referrer_policy_from_headers(headers)
}

/// The `Content-Security-Policy` a response carried, joined when there are
/// several headers: the parser walks the list in order.
pub fn csp_header(headers: &[(String, String)]) -> Option<String> {
    let values: Vec<String> = headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("content-security-policy"))
        .map(|(_, value)| value.clone())
        .collect();
    if values.is_empty() {
        None
    } else {
        Some(values.join(", "))
    }
}

/// The document's own `<meta name="referrer">` policy, if any. A response
/// header always wins, so this is only consulted without one; the `content` is
/// parsed like a header value (a list, last understood token winning) and the
/// last such `<meta>` in tree order wins, as in the HTML processing model.
pub(crate) fn meta_referrer(
    doc: &swiftforge_dom::Document,
) -> Option<swiftforge_origin::ReferrerPolicy> {
    doc.descendants(doc.root())
        .into_iter()
        .filter_map(|id| {
            let node = doc.node(id);
            if node.tag() != Some("meta") {
                return None;
            }
            let name = node.attributes().get("name")?;
            if !name.eq_ignore_ascii_case("referrer") {
                return None;
            }
            let content = node.attributes().get("content")?;
            swiftforge_origin::ReferrerPolicy::from_header(content)
        })
        .last()
}

/// The document's own `<meta http-equiv="content-security-policy">` policy, if
/// any. A response header always wins, so this is only consulted without one.
pub(crate) fn meta_csp(doc: &swiftforge_dom::Document) -> Option<String> {
    doc.descendants(doc.root()).into_iter().find_map(|id| {
        let node = doc.node(id);
        if node.tag() != Some("meta") {
            return None;
        }
        let equiv = node.attributes().get("http-equiv")?;
        if !equiv.eq_ignore_ascii_case("content-security-policy") {
            return None;
        }
        node.attributes().get("content").map(|c| c.to_string())
    })
}
