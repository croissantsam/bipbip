//! A load is a job the shell steps, and a stop lands between its stages
//! (ADR 0054).
//!
//! The transport here counts requests, so the assertions read what left the
//! engine, not what the page believes it did.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use swiftforge_net::{FetchError, FetchRequest, Fetcher, RedirectPolicy, Response};
use swiftforge_page::load::{stop_flag, LoadJob, LoadStep, StopFlag};
use swiftforge_page::{NavigateOptions, Viewport};

fn viewport() -> Viewport {
    Viewport {
        width: 200.0,
        height: 120.0,
    }
}

/// A fetcher that answers from a table and counts every request it receives.
#[derive(Clone)]
struct Counting {
    routes: Arc<BTreeMap<String, Response>>,
    started: Arc<AtomicUsize>,
    /// Set the load's flag when the `n`-th request starts, which is what the
    /// shell's stop button does from the main thread.
    stop_on_request: Option<(usize, StopFlag)>,
}

impl Counting {
    fn new() -> Self {
        Self {
            routes: Arc::new(BTreeMap::new()),
            started: Arc::new(AtomicUsize::new(0)),
            stop_on_request: None,
        }
    }

    fn route(mut self, url: &str, content_type: &str, body: &str) -> Self {
        let mut routes = (*self.routes).clone();
        routes.insert(
            url.to_string(),
            Response {
                status: 200,
                url: url.to_string(),
                headers: vec![("content-type".to_string(), content_type.to_string())],
                body: body.as_bytes().to_vec(),
            },
        );
        self.routes = Arc::new(routes);
        self
    }

    fn stop_on_request(mut self, nth: usize, flag: StopFlag) -> Self {
        self.stop_on_request = Some((nth, flag));
        self
    }

    fn started(&self) -> usize {
        self.started.load(Ordering::SeqCst)
    }
}

impl Fetcher for Counting {
    fn fetch(&self, url: &str, policy: RedirectPolicy) -> Result<Response, FetchError> {
        self.fetch_request(&FetchRequest::get(url).with_policy(policy))
    }

    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        let n = self.started.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some((nth, flag)) = &self.stop_on_request {
            if n >= *nth {
                flag.store(true, Ordering::SeqCst);
            }
        }
        match self.routes.get(&req.url).cloned() {
            Some(response) => Ok(response),
            None => Err(FetchError::Transport(format!("no route for {}", req.url))),
        }
    }
}

/// A document with three stylesheets in document order.
fn three_sheets(stop: Option<StopFlag>, stop_on: Option<usize>) -> Counting {
    let html = "<html><head>\
        <link rel='stylesheet' href='/a.css'>\
        <link rel='stylesheet' href='/b.css'>\
        <link rel='stylesheet' href='/c.css'>\
        </head><body><p>hello</p></body></html>";
    let mut fetcher = Counting::new().route("http://site.test/", "text/html", html);
    for name in ["a", "b", "c"] {
        fetcher = fetcher.route(
            &format!("http://site.test/{name}.css"),
            "text/css",
            &format!("p {{ color: #{name}000; }}"),
        );
    }
    match (stop, stop_on) {
        (Some(flag), Some(nth)) => fetcher.stop_on_request(nth, flag),
        _ => fetcher,
    }
}

#[test]
fn a_load_whose_flag_is_already_set_fetches_nothing() {
    let flag = stop_flag();
    flag.store(true, Ordering::SeqCst);
    let fetcher = three_sheets(Some(flag.clone()), None);
    let options = NavigateOptions {
        stop: Some(flag),
        ..Default::default()
    };

    let mut job = LoadJob::new(&fetcher, "http://site.test/", viewport(), options);
    let step = job.step(Duration::ZERO);

    assert!(
        matches!(step, LoadStep::Cancelled),
        "a stopped load answers Cancelled, not a page"
    );
    assert_eq!(
        fetcher.started(),
        0,
        "a load stopped before its first step sent no request at all"
    );
}

#[test]
fn a_stop_lands_between_the_document_and_its_stylesheets() {
    let flag = stop_flag();
    // The document request sets the flag, as a click on stop would while the
    // document is on the wire.
    let fetcher = three_sheets(Some(flag.clone()), Some(1));
    let options = NavigateOptions {
        stop: Some(flag),
        ..Default::default()
    };

    let mut job = LoadJob::new(&fetcher, "http://site.test/", viewport(), options);
    // A one-nanosecond budget cannot cover a stage, so the first call does the
    // document and returns; the flag is checked before the next stage.
    assert!(
        matches!(job.step(Duration::from_nanos(1)), LoadStep::Running),
        "the document alone does not finish the load"
    );
    assert_eq!(fetcher.started(), 1, "only the document was asked for");

    assert!(
        matches!(job.step(Duration::from_nanos(1)), LoadStep::Cancelled),
        "the next step sees the flag and stops"
    );
    assert_eq!(
        fetcher.started(),
        1,
        "a stopped load issues no stylesheet request"
    );
}

#[test]
fn the_stages_of_a_whole_load_each_take_one_step() {
    let flag = stop_flag();
    let fetcher = three_sheets(Some(flag.clone()), None);
    let options = NavigateOptions {
        stop: Some(flag),
        ..Default::default()
    };

    let mut job = LoadJob::new(&fetcher, "http://site.test/", viewport(), options);
    let mut steps = 0;
    let page = loop {
        steps += 1;
        assert!(steps < 64, "the machine must finish");
        match job.step(Duration::from_nanos(1)) {
            LoadStep::Running => continue,
            LoadStep::Done(page, report) => {
                assert_eq!(report.stylesheets, 3, "every sheet was loaded");
                break page;
            }
            LoadStep::Cancelled => panic!("nothing stopped this load"),
            LoadStep::Failed(e) => panic!("load failed: {e}"),
        }
    };
    assert!(
        steps >= 4,
        "the document, the sheets and the render are separate steps, saw {steps}"
    );
    assert_eq!(
        fetcher.started(),
        4,
        "one document and three stylesheets left the engine"
    );
    assert!(page.canvas().is_some(), "the page painted its first frame");
}

#[test]
fn a_flag_nobody_set_lets_the_load_end_in_one_call() {
    let fetcher = three_sheets(None, None);
    let mut job = LoadJob::new(&fetcher, "http://site.test/", viewport(), NavigateOptions::default());

    match job.step(Duration::ZERO) {
        LoadStep::Done(_, report) => {
            assert_eq!(report.final_url, "http://site.test/");
            assert_eq!(report.stylesheets, 3);
        }
        _ => panic!("a zero budget runs the whole load"),
    }
}

#[test]
fn a_failure_carries_the_message_the_blocking_call_returned() {
    let fetcher = Counting::new();
    let mut job = LoadJob::new(
        &fetcher,
        "http://site.test/missing",
        viewport(),
        NavigateOptions::default(),
    );

    match job.step(Duration::ZERO) {
        LoadStep::Failed(message) => {
            assert!(
                message.contains("no route for http://site.test/missing"),
                "the transport's message reaches the caller: {message}"
            );
        }
        _ => panic!("a missing document is a failure"),
    }
}

/// The flag is read, not the group: a caller that cancels the group and not the
/// load still lands its document, which is the behaviour ADR 0054 keeps.
#[test]
fn cancelling_the_group_is_not_cancelling_the_load() {
    let flag: StopFlag = Arc::new(AtomicBool::new(false));
    let fetcher = three_sheets(Some(flag.clone()), None);
    let options = NavigateOptions {
        stop: Some(flag.clone()),
        ..Default::default()
    };
    options.group.cancel();

    let mut job = LoadJob::new(&fetcher, "http://site.test/", viewport(), options);
    match job.step(Duration::ZERO) {
        LoadStep::Done(_, report) => {
            assert_eq!(report.final_url, "http://site.test/");
            assert!(!flag.load(Ordering::SeqCst));
        }
        _ => panic!("a cancelled group does not stop the document"),
    }
}
