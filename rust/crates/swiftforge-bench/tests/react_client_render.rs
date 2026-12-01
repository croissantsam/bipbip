//! End-to-end render-pipeline validation on a client-rendered React 18 app
//! (`ReactDOM.createRoot(...).render(...)`), fully offline.
//!
//! Exercises the whole pipeline: script execution → React scheduler
//! (setTimeout) → render → commit → DOM mutation → layout → paint. Asserts
//! that the actual UI text ("Hello SwiftForge", the paragraph, the button)
//! is painted as text runs.
//!
//! Serve React/ReactDOM UMD from /tmp/sfreact (see scripts/fetch-react.sh).

use swiftforge_net::{FetchError, Fetcher, RedirectPolicy, Response};
use swiftforge_page::{navigate, Viewport};

const HTML: &str = r#"<!DOCTYPE html>
<html><head><title>React Test</title></head>
<body>
<div id="root"></div>
<script src="/react.js"></script>
<script src="/react-dom.js"></script>
<script>
  var e = React.createElement;
  ReactDOM.createRoot(document.getElementById('root')).render(
    e('div', {className: 'greeting'},
      e('h1', null, 'Hello SwiftForge'),
      e('p', null, 'This is client-rendered React.'),
      e('button', {onClick: function(){}}, 'Click me')
    )
  );
</script>
</body></html>"#;

#[derive(Clone)]
struct Local;
impl Fetcher for Local {
    fn fetch(&self, url: &str, _p: RedirectPolicy) -> Result<Response, FetchError> {
        let (ct, body): (&str, Vec<u8>) = if url.ends_with("/react.js") {
            ("text/javascript", std::fs::read("/tmp/sfreact/react.js").map_err(|e| FetchError::Transport(e.to_string()))?)
        } else if url.ends_with("/react-dom.js") {
            ("text/javascript", std::fs::read("/tmp/sfreact/react-dom.js").map_err(|e| FetchError::Transport(e.to_string()))?)
        } else {
            ("text/html", HTML.as_bytes().to_vec())
        };
        Ok(Response {
            status: 200,
            url: url.to_string(),
            headers: vec![("content-type".into(), ct.into())],
            body,
        })
    }
}

#[test]
fn client_rendered_react_paints_text() {
    let (mut page, report) = navigate(&Local, "http://local.test/", Viewport { width: 1000.0, height: 700.0 }).expect("nav");
    eprintln!("failed={} scripts={}", report.failed.len(), report.scripts);
    for e in report.failed.iter().take(5) { eprintln!("FAIL: {}", e); }

    // Pump the event loop so React's scheduler (setTimeout) flushes.
    for _ in 0..60 { let _ = page.run_script("0"); }
    let _ = page.render();

    eprintln!("display_items={} text_runs={}", page.display_items(), page.text_runs().len());
    let mut texts: Vec<String> = page.text_runs().iter().map(|r| r.text.clone()).collect();
    texts.sort();
    texts.dedup();
    for t in &texts { eprintln!("  TEXT {:?}", t); }

    assert!(texts.iter().any(|t| t.contains("Hello SwiftForge")), "h1 missing: {texts:?}");
    assert!(texts.iter().any(|t| t.contains("client-rendered")), "p missing: {texts:?}");
    assert!(texts.iter().any(|t| t.contains("Click me")), "button missing: {texts:?}");
}