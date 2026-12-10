//! Real navigation: fetch a document over HTTP(S) via a [`Fetcher`], discover
//! and load subresources (stylesheets, scripts, modules, images), and build an
//! interactive page. Relative URLs are resolved against the document URL.

use std::collections::HashSet;
use std::rc::Rc;

use swiftforge_html::parse;
use swiftforge_net::{
    Fetcher, LoadGroup, LoadOutcome, RedirectPolicy, ResourceKind, ResourceRequest,
    ResourceScheduler,
};

use crate::interactive::InteractivePage;
use crate::pipeline::Viewport;

/// Summary of a navigation's subresource loading.
#[derive(Debug, Default)]
pub struct NavigationReport {
    pub final_url: String,
    pub stylesheets: usize,
    pub scripts: usize,
    pub images: usize,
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
}

/// Navigate to `url`, loading the document and its subresources, and return a
/// ready-to-render interactive page plus a report.
///
/// The loads go through the disk cache only when `SF_CACHE_DIR` names a
/// directory; see [`crate::loaders`]. Images are dispatched through the
/// resource scheduler; scripts and stylesheets keep document order.
pub fn navigate<F>(fetcher: &F, url: &str, viewport: Viewport) -> Result<(InteractivePage, NavigationReport), String>
where
    F: Fetcher + Clone + Sync + 'static,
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
    F: Fetcher + Clone + Sync + 'static,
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
    F: Fetcher + Clone + Sync + 'static,
{
    let cache = options.cache.clone();
    let t0 = std::time::Instant::now();
    // The document itself is a cached load too: a fresh copy of a page answers
    // a second navigation without a request.
    let doc_loads = crate::loaders::Loads::new(fetcher.clone(), cache.clone());
    let resp = doc_loads
        .fetch(url, RedirectPolicy::default())
        .map_err(|e| e.to_string())?;
    let response_headers = resp.headers.clone();
    let resource = resp.into_resource();
    let dbg = std::env::var("SF_DEBUG_TIME").is_ok();
    if dbg { eprintln!("[time] doc fetch {:?}", t0.elapsed()); }
    if !resource.is_html() {
        return Err(format!(
            "expected HTML at {url}, got content-type {}",
            resource.content_type
        ));
    }
    let final_url = resource.url.clone();
    let html = resource.text();

    // Everything after the document goes through the broker (ADR 0010,
    // phase 2): it owns the cookie jar for this navigation and attaches the
    // Origin/Referer that belong to this document. Page script cannot.
    let doc = parse(&html);

    // The cache sits *under* the broker, not over it: the broker rebuilds each
    // request to attach its identity, so a cache above it would hand over the
    // revalidation headers the broker then drops, and no `304` would ever come
    // back.
    let broker = swiftforge_net::FetcherBroker::new(crate::loaders::Loads::new(
        fetcher.clone(),
        cache.clone(),
    ));
    broker.set_document(&final_url);
    // The document's own `Referrer-Policy` decides how much of its URL each
    // request carries (ADR 0010). A response header wins; only without one does
    // the document's `<meta name="referrer">` apply. Without either, the engine
    // default applies.
    let referrer_policy =
        referrer_policy_header(&response_headers).or_else(|| meta_referrer(&doc));
    if let Some(policy) = referrer_policy {
        broker.set_referrer_policy(policy);
    }

    let base = final_url.clone();
    let mut report = NavigationReport {
        final_url: base.clone(),
        ..Default::default()
    };
    let mut seen = HashSet::new();

    // Stylesheets: <link rel="stylesheet" href="...">
    //
    // CSP: stylesheets are fetched before the page exists, so the document's
    // policy is read here (header first, `<meta>` only when the header carried
    // none) and a refusal is reported once the page — and its console — does.
    let style_policy = csp_header(&response_headers)
        .or_else(|| meta_csp(&doc))
        .and_then(|policy| crate::csp::SubresourcePolicy::styles(&policy));
    let mut blocked_styles: Vec<(String, &'static str)> = Vec::new();
    let mut mixed_styles: Vec<String> = Vec::new();
    let mut css = String::new();
    for id in doc.descendants(doc.root()) {
        let node = doc.node(id);
        if node.tag() == Some("link") {
            let is_sheet = node
                .attributes()
                .get("rel")
                .map(|r| r.eq_ignore_ascii_case("stylesheet"))
                .unwrap_or(false);
            if is_sheet {
                if let Some(href) = node.attributes().get("href") {
                    let abs = resolve(&base, href);
                    // Mixed content first: no policy can re-enable it.
                    if swiftforge_origin::is_mixed_content(&final_url, &abs) {
                        mixed_styles.push(abs);
                        continue;
                    }
                    if let Some(policy) = &style_policy {
                        if !policy.allows_url(&abs, &final_url) {
                            blocked_styles.push((abs.clone(), policy.directive()));
                            continue;
                        }
                    }
                    if seen.insert(abs.clone()) {
                        match broker.fetch(&abs, RedirectPolicy::default()) {
                            Ok(r) => {
                                let res = r.into_resource();
                                if res.is_css() {
                                    css.push_str(&res.text());
                                    css.push('\n');
                                    report.stylesheets += 1;
                                }
                            }
                            Err(e) => report.failed.push(format!("{abs}: {e}")),
                        }
                    }
                }
            }
        }
    }

    let mut page = InteractivePage::new(&html, viewport);
    if dbg { eprintln!("[time] parse+css {:?}", t0.elapsed()); }
    // Page script's own `fetch` and iframe loads share the cache: same broker,
    // same rules, so a cached answer is never reachable by a path that skipped
    // the identity checks.
    page.set_fetcher(Rc::new(broker.clone()));
    page.set_page_url(final_url.clone());
    // `Cross-Origin-Opener-Policy` and `Cross-Origin-Embedder-Policy` together
    // make the document cross-origin isolated. That is what lets its scripts
    // build a `SharedArrayBuffer`, and it is read here, before any script runs.
    if swiftforge_origin::isolation::cross_origin_isolated(&response_headers) {
        page.set_cross_origin_isolated(true);
    }
    // CSP: the response header is the document's policy, and a `<meta>` can add
    // one only when the response carried none (ADR 0010, phase 5).
    if let Some(policy) = csp_header(&response_headers) {
        page.set_csp(&policy);
    }
    if let Some(policy) = referrer_policy {
        page.set_referrer_policy(policy);
    }
    page.apply_meta_csp();
    for (url, directive) in blocked_styles {
        page.log(format!(
            "CSP: stylesheet blocked by {directive} ({url})"
        ));
    }
    for url in mixed_styles {
        page.log(format!(
            "Mixed content: blocked {url} (loaded by an https document)"
        ));
    }
    if !css.is_empty() {
        page.add_author_css(&css);
    }

    // External scripts (classic). Keep the node id so `document.currentScript`
    // resolves during execution (webpack/Next.js read `currentScript.src`).
    let script_srcs: Vec<(swiftforge_dom::NodeId, String)> = doc
        .descendants(doc.root())
        .into_iter()
        .filter(|&id| {
            doc.node(id).tag() == Some("script")
                && doc.node(id)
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
    for (sid, src) in script_srcs {
        if !seen.insert(src.clone()) {
            continue;
        }
        let ts = std::time::Instant::now();
        match broker.fetch(&src, RedirectPolicy::default()) {
            Ok(r) => {
                let res = r.into_resource();
                if dbg { eprintln!("[time]   fetched {} {:?}", src.rsplit('/').next().unwrap_or(&src), ts.elapsed()); }
                let te = std::time::Instant::now();
                if let Err(e) = page.run_script_as(&res.text(), sid) {
                    report.failed.push(format!("{src}: script error: {e}"));
                } else {
                    report.scripts += 1;
                }
                if dbg { eprintln!("[time]   ran {} {:?}", src.rsplit('/').next().unwrap_or(&src), te.elapsed()); }
            }
            Err(e) => report.failed.push(format!("{src}: {e}")),
        }
    }
    if dbg { eprintln!("[time] external scripts done {:?}", t0.elapsed()); }

    // Inline classic scripts.
    let inline_count = doc
        .descendants(doc.root())
        .into_iter()
        .filter(|&id| {
            doc.node(id).tag() == Some("script")
                && doc.node(id).attributes().get("src").is_none()
                && doc.node(id)
                    .attributes()
                    .get("type")
                    .map(|t| !t.eq_ignore_ascii_case("module"))
                    .unwrap_or(true)
                // A blocked script does not count as run (and is reported once,
                // when the executor skips it).
                && page.policy_allows_inline()
        })
        .count();
    if let Err(e) = page.run_inline_scripts_err() {
        report.failed.push(format!("inline script: {e}"));
    } else {
        report.scripts += inline_count;
    }

    // ES modules.
    load_modules(&mut page, &doc, &base, &broker, &mut seen, &mut report);
    if dbg { eprintln!("[time] modules done {:?}", t0.elapsed()); }

    // Modulepreload links: register their sources so dynamic import() resolves.
    let preload_srcs: Vec<String> = doc
        .descendants(doc.root())
        .into_iter()
        .filter(|&id| {
            doc.node(id).tag() == Some("link")
                && doc.node(id).attributes().get("rel")
                    .map(|r| r.eq_ignore_ascii_case("modulepreload")).unwrap_or(false)
        })
        .filter_map(|id| doc.node(id).attributes().get("href").map(|s| resolve(&base, s)))
        .collect();
    let mut already = 0usize;
    let mut fetched = 0usize;
    for src in preload_srcs {
        if !seen.insert(src.clone()) { continue; }
        // The entry module's own imports are already registered; re-fetching
        // the same multi-megabyte chunks cost seconds per navigation.
        if page.has_module(&src) || page.has_module(src.trim_start_matches(&base)) {
            already += 1;
            continue;
        }
        fetched += 1;
        let _ = load_module_graph(&mut page, &broker, &src, &base);
    }
    if dbg { eprintln!("[time] preloads: already={already} fetched={fetched}"); }
    if dbg { eprintln!("[time] preload fetches counted={}", seen.len()); }

    if dbg { eprintln!("[time] preloads done {:?}", t0.elapsed()); }
    // Images (fetched, decoded, cached; rendered as Paint::Image).
    let img_srcs: Vec<(String, String)> = doc
        .descendants(doc.root())
        .into_iter()
        .filter(|&id| doc.node(id).tag() == Some("img"))
        .filter_map(|id| {
            doc.node(id).attributes().get("src").map(|s| (s.to_string(), resolve(&base, s)))
        })
        .collect();
    let mut image_requests: Vec<ResourceRequest> = Vec::new();
    let mut image_keys: Vec<(String, String)> = Vec::new();
    for (raw, abs) in img_srcs {
        if !seen.insert(abs.clone()) {
            continue;
        }
        // `img-src` applies before the bytes are fetched — and to `data:` too.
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
                    report.images += 1;
                }
            }
            continue;
        }
        image_requests.push(ResourceRequest::get(abs.clone(), ResourceKind::Image));
        image_keys.push((raw, abs));
    }

    // Images go through the resource scheduler, not one after another: four at
    // once (at most six to one host), which is the difference between four
    // images and four times the slowest image. The dispatch is the broker, so
    // every request still carries this document's identity — the scheduler is an
    // ordering layer, never a second way to the network.
    let dispatch = |req: &ResourceRequest| broker.fetch_resource(req);
    let outcomes = ResourceScheduler::default().load(&dispatch, image_requests, &options.group);
    for ((raw, abs), outcome) in image_keys.iter().zip(outcomes) {
        match outcome {
            LoadOutcome::Fetched(r) => {
                let res = r.into_resource();
                let _ = swiftforge_render::cache_image(abs, &res.body);
                let _ = swiftforge_render::cache_image(raw, &res.body);
                report.images += 1;
            }
            LoadOutcome::Cancelled => report.cancelled += 1,
            LoadOutcome::Failed(e) => report.failed.push(format!("{abs}: {e}")),
        }
    }

    if dbg { eprintln!("[time] images done {:?} ({} images)", t0.elapsed(), report.images); }
    // The document's scripts are done, so its deferred work can start. A module
    // that adds a `DOMContentLoaded` listener (Speedometer's start button) is
    // only wired by this event.
    page.fire_load_events_once();
    page.render();
    if dbg { eprintln!("[time] render done {:?}", t0.elapsed()); }
    Ok((page, report))
}

fn load_modules<F: Fetcher>(
    page: &mut InteractivePage,
    doc: &swiftforge_dom::Document,
    base: &str,
    fetcher: &F,
    seen: &mut HashSet<String>,
    report: &mut NavigationReport,
) {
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
    for src in specs {
        if let Some(url) = src {
            // CSP applies to module scripts too.
            if !page.allow_external_script(&url) {
                continue;
            }
            if !seen.insert(url.clone()) {
                continue;
            }
            match fetcher.fetch(&url, RedirectPolicy::default()) {
                Ok(r) => {
                    let res = r.into_resource();
                    let source = res.text();
                    // Register under the absolute URL and its path so relative
                    // and absolute specifiers resolve.
                    page.register_module(&url, &source);
                    if let Err(e) = page.run_module(&url) {
                        report.failed.push(format!("{url}: module error: {e}"));
                    } else {
                        report.scripts += 1;
                    }
                }
                Err(e) => report.failed.push(format!("{url}: {e}")),
            }
        }
    }
}

/// Resolve a possibly-relative URL against a base.
fn resolve(base: &str, href: &str) -> String {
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
fn base64_decode(s: &str) -> Vec<u8> {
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
fn percent_decode_bytes(s: &str) -> Vec<u8> {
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
fn meta_referrer(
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
fn meta_csp(doc: &swiftforge_dom::Document) -> Option<String> {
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
