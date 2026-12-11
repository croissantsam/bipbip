#![cfg(target_os = "macos")]
//! `@font-face` with a `data:` source: the declared family is the face the page
//! is measured and painted with, not a name the cascade drops.
//!
//! The face is a real system TrueType file, served inline. Arial Black is much
//! wider than Helvetica, so a page measured with the wrong face gives a width
//! that is clearly too small — the assertion is a ratio, not a round number.

use std::collections::BTreeMap;
use std::fs;
use std::sync::Arc;
use std::time::Duration;

use swiftforge_net::{FetchError, FetchRequest, Fetcher, RedirectPolicy, Response};
use swiftforge_page::load::{LoadJob, LoadStep};
use swiftforge_page::{InteractivePage, NavigateOptions, Viewport};

/// A TrueType face that ships with macOS and has noticeably wide glyphs.
const FACE: &str = "/System/Library/Fonts/Supplemental/Arial Black.ttf";

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        out.push(TABLE[(b[0] >> 2) as usize] as char);
        out.push(TABLE[(((b[0] & 0x03) << 4) | (b[1] >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(((b[1] & 0x0f) << 2) | (b[2] >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(b[2] & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn page() -> InteractivePage {
    let bytes = fs::read(FACE).expect("a system TrueType face to serve as a web font");
    let html = format!(
        "<html><head><style>\
         @font-face {{ font-family: 'WebTest'; src: url(data:font/ttf;base64,{}); }} \
         .web {{ font-family: 'WebTest'; }} \
         .sys {{ font-family: Helvetica; }}\
         </style></head><body style='margin:0'>\
         <div style='font-size:32px;white-space:nowrap'>\
         <span class='web'>mmmmmmmmmm</span><span>|</span>\
         <span class='sys'>mmmmmmmmmm</span><span>|</span>\
         </div></body></html>",
        base64(&bytes)
    );
    let mut page = InteractivePage::new(
        &html,
        Viewport {
            width: 600.0,
            height: 200.0,
        },
    );
    page.run_inline_scripts();
    page.render();
    page
}

/// The two runs of `m`s and the two bars after them, left to right. A run's
/// `x` is where its glyphs start, so the first bar's `x` is the web face's run
/// width and the second bar's `x` minus the second run's `x` is Helvetica's.
fn run_positions(page: &InteractivePage) -> (f32, f32, f32, f32) {
    let runs = page.text_runs();
    let mut bars = runs.iter().filter(|r| r.text == "|");
    let first_bar = bars.next().expect("the first bar run").x;
    let second_bar = bars.next().expect("the second bar run").x;
    let sys_start = runs
        .iter()
        .filter(|r| r.text.starts_with('m'))
        .nth(1)
        .expect("the second run of m's")
        .x;
    (first_bar, sys_start, second_bar, second_bar - sys_start)
}

#[test]
fn a_face_from_a_data_url_is_used_for_its_family() {
    let page = page();
    let (web_width, _, _, sys_width) = run_positions(&page);
    assert!(web_width > 1.0 && sys_width > 1.0, "both runs must be laid out: {web_width} / {sys_width}");
    assert!(
        web_width > sys_width * 1.05,
        "the declared face is wide, so its run must be wider than Helvetica: {web_width} / {sys_width}"
    );
}

/// A fetcher that answers from a table: the document, and the face it asks for.
#[derive(Clone)]
struct Routes(Arc<BTreeMap<String, Response>>);

impl Fetcher for Routes {
    fn fetch(&self, url: &str, policy: RedirectPolicy) -> Result<Response, FetchError> {
        self.fetch_request(&FetchRequest::get(url).with_policy(policy))
    }

    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        self.0
            .get(&req.url)
            .cloned()
            .ok_or_else(|| FetchError::Transport(format!("no route for {}", req.url)))
    }
}

#[test]
fn a_face_fetched_over_http_is_used_for_its_family() {
    let bytes = fs::read(FACE).expect("a system TrueType face to serve over HTTP");
    let html = "<html><head><style>\
         @font-face { font-family: 'WebNet'; src: url(/face.ttf) format('truetype'); }\
         .web { font-family: 'WebNet'; }\
         .sys { font-family: Helvetica; }\
         </style></head><body style='margin:0'>\
         <div style='font-size:32px;white-space:nowrap'>\
         <span class='web'>mmmmmmmmmm</span><span>|</span>\
         <span class='sys'>mmmmmmmmmm</span><span>|</span>\
         </div></body></html>";
    let mut routes = BTreeMap::new();
    routes.insert(
        "http://site.test/".to_string(),
        Response {
            status: 200,
            url: "http://site.test/".to_string(),
            headers: vec![("content-type".to_string(), "text/html".to_string())],
            body: html.as_bytes().to_vec(),
        },
    );
    routes.insert(
        "http://site.test/face.ttf".to_string(),
        Response {
            status: 200,
            url: "http://site.test/face.ttf".to_string(),
            headers: vec![("content-type".to_string(), "font/ttf".to_string())],
            body: bytes,
        },
    );
    let fetcher = Routes(Arc::new(routes));
    let mut job = LoadJob::new(
        &fetcher,
        "http://site.test/",
        Viewport {
            width: 600.0,
            height: 200.0,
        },
        NavigateOptions::default(),
    );
    let LoadStep::Done(page, report) = job.step(Duration::ZERO) else {
        panic!("the load must finish in one step")
    };
    assert_eq!(report.fonts, 1, "the face file was fetched and bound");
    let (web_width, _, _, sys_width) = run_positions(&page);
    assert!(
        web_width > sys_width * 1.05,
        "the fetched face is the one the page is measured with: {web_width} / {sys_width}"
    );
}

#[test]
fn a_loaded_face_measures_the_same_on_the_next_frame() {
    let mut page = page();
    let first = run_positions(&page).0;
    page.render();
    let second = run_positions(&page).0;
    assert_eq!(
        first, second,
        "the face is registered once; a second frame must not change the width"
    );
}
