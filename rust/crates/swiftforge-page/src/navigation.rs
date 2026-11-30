//! Real navigation: fetch a document over HTTP(S) via a [`Fetcher`], discover
//! and load subresources (stylesheets, scripts, modules, images), and build an
//! interactive page. Relative URLs are resolved against the document URL.

use std::collections::HashSet;

use swiftforge_html::parse;
use swiftforge_net::{Fetcher, RedirectPolicy};

use crate::interactive::InteractivePage;
use crate::pipeline::Viewport;

/// Summary of a navigation's subresource loading.
#[derive(Debug, Default)]
pub struct NavigationReport {
    pub final_url: String,
    pub stylesheets: usize,
    pub scripts: usize,
    pub images: usize,
    pub failed: Vec<String>,
}

/// Navigate to `url`, loading the document and its subresources, and return a
/// ready-to-render interactive page plus a report.
pub fn navigate<F: Fetcher>(
    fetcher: &F,
    url: &str,
    viewport: Viewport,
) -> Result<(InteractivePage, NavigationReport), String> {
    let resp = fetcher
        .fetch(url, RedirectPolicy::default())
        .map_err(|e| e.to_string())?;
    let resource = resp.into_resource();
    if !resource.is_html() {
        return Err(format!(
            "expected HTML at {url}, got content-type {}",
            resource.content_type
        ));
    }
    let final_url = resource.url.clone();
    let html = resource.text();

    let doc = parse(&html);
    let base = final_url.clone();
    let mut report = NavigationReport {
        final_url: base.clone(),
        ..Default::default()
    };
    let mut seen = HashSet::new();

    // Stylesheets: <link rel="stylesheet" href="...">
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
                    if seen.insert(abs.clone()) {
                        match fetcher.fetch(&abs, RedirectPolicy::default()) {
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
    if !css.is_empty() {
        page.add_author_css(&css);
    }

    // External scripts (classic).
    let script_srcs: Vec<String> = doc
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
        .filter_map(|id| doc.node(id).attributes().get("src").map(|s| resolve(&base, s)))
        .collect();
    for src in script_srcs {
        if !seen.insert(src.clone()) {
            continue;
        }
        match fetcher.fetch(&src, RedirectPolicy::default()) {
            Ok(r) => {
                let res = r.into_resource();
                if let Err(e) = page.run_script(&res.text()) {
                    report.failed.push(format!("{src}: script error: {e}"));
                } else {
                    report.scripts += 1;
                }
            }
            Err(e) => report.failed.push(format!("{src}: {e}")),
        }
    }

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
        })
        .count();
    if let Err(e) = page.run_inline_scripts_err() {
        report.failed.push(format!("inline script: {e}"));
    } else {
        report.scripts += inline_count;
    }

    // ES modules.
    load_modules(&mut page, &doc, &base, fetcher, &mut seen, &mut report);

    // Images (fetched, decoded, cached; rendered as Paint::Image).
    let img_srcs: Vec<(String, String)> = doc
        .descendants(doc.root())
        .into_iter()
        .filter(|&id| doc.node(id).tag() == Some("img"))
        .filter_map(|id| {
            doc.node(id).attributes().get("src").map(|s| (s.to_string(), resolve(&base, s)))
        })
        .collect();
    for (raw, abs) in img_srcs {
        if !seen.insert(abs.clone()) {
            continue;
        }
        match fetcher.fetch(&abs, RedirectPolicy::default()) {
            Ok(r) => {
                let res = r.into_resource();
                let _ = swiftforge_render::cache_image(&abs, &res.body);
                let _ = swiftforge_render::cache_image(&raw, &res.body);
                report.images += 1;
            }
            Err(e) => report.failed.push(format!("{abs}: {e}")),
        }
    }

    page.render();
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
pub fn load_module_graph<F: Fetcher>(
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
        let resp = fetcher
            .fetch(&url, RedirectPolicy::default())
            .map_err(|e| format!("{url}: {e}"))?;
        let res = resp.into_resource();
        let source = res.text();
        // Register under absolute URL and root-relative path.
        page.register_module(&url, &source);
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
