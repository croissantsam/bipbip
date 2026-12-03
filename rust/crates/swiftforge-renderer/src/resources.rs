//! Which external resources a document needs, derived from its markup.
//!
//! The renderer cannot fetch anything itself (ADR 0010): it lists what the
//! document references and the browser answers with bytes. Stylesheets, images
//! and classic scripts are collected here. Module scripts are not: their whole
//! import graph is loaded through the page's fetcher, which is the browser, so
//! collecting the entry as well would fetch it twice.

use swiftforge_ipc::ResourceKind;

/// A resource the document references, before it is requested.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalResource {
    /// Absolute URL to request.
    pub url: String,
    /// The URL as written in the document, used as the image cache key.
    pub raw: String,
    pub kind: ResourceKind,
}

fn resolve(base: &str, href: &str) -> String {
    if let Ok(b) = url::Url::parse(base) {
        if let Ok(u) = b.join(href) {
            return u.to_string();
        }
    }
    if href.starts_with('/') || href.contains("://") {
        return href.to_string();
    }
    match base.rfind('/') {
        Some(i) => format!("{}{href}", &base[..=i]),
        None => href.to_string(),
    }
}

/// Subresources of `html`, in load order: stylesheets, then images, then
/// classic scripts. Inline and `data:` content is skipped, and duplicates are
/// requested once.
pub fn collect(base: &str, html: &str) -> Vec<ExternalResource> {
    let doc = swiftforge_html::parse(html);
    let nodes = doc.descendants(doc.root());
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for want in ["link", "img", "script"] {
        for &id in &nodes {
            let node = doc.node(id);
            if node.tag() != Some(want) {
                continue;
            }
            let attrs = node.attributes();
            match want {
                "link" => {
                    let is_sheet = attrs
                        .get("rel")
                        .map(|r| r.eq_ignore_ascii_case("stylesheet"))
                        .unwrap_or(false);
                    if !is_sheet {
                        continue;
                    }
                    if let Some(href) = attrs.get("href") {
                        if href.starts_with("data:") {
                            continue;
                        }
                        let url = resolve(base, href);
                        if seen.insert(url.clone()) {
                            out.push(ExternalResource {
                                url,
                                raw: href.to_string(),
                                kind: ResourceKind::Style,
                            });
                        }
                    }
                }
                "script" => {
                    // Modules need the module graph; non-JS types never run.
                    let ty = attrs.get("type");
                    if ty.map(|t| t.eq_ignore_ascii_case("module")).unwrap_or(false) {
                        continue;
                    }
                    match attrs.get("src") {
                        Some(src) if !src.is_empty() && !src.starts_with("data:") => {
                            let url = resolve(base, src);
                            if seen.insert(url.clone()) {
                                out.push(ExternalResource {
                                    url,
                                    raw: src.to_string(),
                                    kind: ResourceKind::Script,
                                });
                            }
                        }
                        _ => {}
                    }
                }
                _ => {
                    if let Some(src) = attrs.get("src") {
                        if src.starts_with("data:") {
                            continue;
                        }
                        let url = resolve(base, src);
                        if seen.insert(url.clone()) {
                            out.push(ExternalResource {
                                url,
                                raw: src.to_string(),
                                kind: ResourceKind::Image,
                            });
                        }
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects_stylesheets_then_images() {
        let html = "<html><head>\
            <link rel='stylesheet' href='/a.css'>\
            <link rel='icon' href='/ignored.ico'>\
            </head><body>\
            <img src='/p.png'>\
            <img src='data:image/png;base64,AAAA'>\
            </body></html>";
        let got = collect("https://site.test/dir/page.html", html);
        let urls: Vec<&str> = got.iter().map(|r| r.url.as_str()).collect();
        assert_eq!(urls, vec!["https://site.test/a.css", "https://site.test/p.png"]);
        assert_eq!(got[0].kind, ResourceKind::Style);
        assert_eq!(got[1].kind, ResourceKind::Image);
        assert_eq!(got[0].raw, "/a.css");
    }

    #[test]
    fn relative_urls_resolve_against_the_document() {
        let html = "<link rel=stylesheet href='css/site.css'><img src='img/logo.png'>";
        let got = collect("https://a.example/deep/page", html);
        assert_eq!(got[0].url, "https://a.example/deep/css/site.css");
        assert_eq!(got[1].url, "https://a.example/deep/img/logo.png");
    }

    #[test]
    fn collects_classic_scripts_and_skips_modules() {
        let html = "<script src='/a.js'></script>\
            <script type='module' src='/m.js'></script>\
            <script>inline()</script>\
            <script src='/a.js'></script>";
        let got = collect("https://a.example/", html);
        let urls: Vec<&str> = got.iter().map(|r| r.url.as_str()).collect();
        assert_eq!(urls, vec!["https://a.example/a.js"]);
        assert_eq!(got[0].kind, ResourceKind::Script);
    }

    #[test]
    fn duplicates_are_requested_once() {
        let html = "<link rel=stylesheet href='/a.css'><link rel=stylesheet href='/a.css'>";
        let got = collect("https://a.example/", html);
        assert_eq!(got.len(), 1);
    }
}
