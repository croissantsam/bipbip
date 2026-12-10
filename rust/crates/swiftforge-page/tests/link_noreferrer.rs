//! `rel="noreferrer"`: a link followed inside a frame asks for no referrer, and
//! the broker honours that for the one navigation while keeping every other
//! identity header its own.

use std::rc::Rc;
use std::sync::{Arc, Mutex};

use swiftforge_net::{FetchError, FetchRequest, Fetcher, FetcherBroker, RedirectPolicy, Response};
use swiftforge_page::{InteractivePage, Viewport};

#[derive(Clone, Default)]
struct RecordingFetcher {
    seen: Arc<Mutex<Vec<FetchRequest>>>,
}

impl RecordingFetcher {
    fn referer_for(&self, url: &str) -> Option<String> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .find(|req| req.url == url)
            .and_then(|req| {
                req.headers()
                    .into_iter()
                    .find(|(name, _)| name == "referer")
                    .map(|(_, value)| value)
            })
    }
}

impl Fetcher for RecordingFetcher {
    fn fetch(&self, url: &str, _policy: RedirectPolicy) -> Result<Response, FetchError> {
        self.fetch_request(&FetchRequest::get(url))
    }

    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        self.seen.lock().unwrap().push(req.clone());
        let body = match req.url.as_str() {
            "https://site.test/frame.html" => {
                "<html><body style='margin:0'>\
                 <a href='/next.html' style='display:block;width:120px;height:40px'>go</a>\
                 </body></html>"
                    .to_string()
            }
            "https://site.test/frame-noreferrer.html" => {
                "<html><body style='margin:0'>\
                 <a rel='noreferrer' href='/next.html' \
                 style='display:block;width:120px;height:40px'>go</a>\
                 </body></html>"
                    .to_string()
            }
            "https://site.test/next.html" => "<html><body>next</body></html>".to_string(),
            other => return Err(FetchError::Transport(format!("no route for {other}"))),
        };
        Ok(Response {
            status: 200,
            url: req.url.clone(),
            headers: vec![("content-type".to_string(), "text/html".to_string())],
            body: body.into_bytes(),
        })
    }
}

/// A page whose single frame loads `frame`, with the broker as its fetcher (as
/// `navigate` wires it), so the frame's requests carry the document's identity.
fn page_with_frame(frame: &str) -> (InteractivePage, RecordingFetcher) {
    let fetcher = RecordingFetcher::default();
    let broker = FetcherBroker::new(fetcher.clone());
    broker.set_document("https://site.test/page.html");

    let mut page = InteractivePage::new(
        &format!(
            "<html><body style='margin:0'>\
             <iframe src='/{frame}' width='200' height='100'></iframe></body></html>"
        ),
        Viewport {
            width: 400.0,
            height: 300.0,
        },
    );
    page.set_page_url("https://site.test/page.html".to_string());
    page.set_fetcher(Rc::new(broker));
    page.render();
    (page, fetcher)
}

#[test]
fn a_frame_link_with_noreferrer_asks_for_no_referrer() {
    let (mut page, fetcher) = page_with_frame("frame-noreferrer.html");
    // A click inside the frame follows the link in the frame, never in the top
    // document.
    assert_eq!(page.click_at(10.0, 10.0), None);
    assert_eq!(
        fetcher.referer_for("https://site.test/next.html"),
        None,
        "the link's rel=\"noreferrer\" was ignored"
    );
}

#[test]
fn a_frame_link_without_noreferrer_sends_the_documents_referrer() {
    let (mut page, fetcher) = page_with_frame("frame.html");
    assert_eq!(page.click_at(10.0, 10.0), None);
    assert_eq!(
        fetcher.referer_for("https://site.test/next.html").as_deref(),
        Some("https://site.test/page.html"),
        "the default policy must still send the document URL"
    );
}
