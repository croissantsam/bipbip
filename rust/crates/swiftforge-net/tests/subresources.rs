//! Subresources load in parallel, in priority order, and a navigation cancels
//! what it replaces without counting cancellation as a failure.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use swiftforge_net::{
    FetchError, LoadGroup, LoadReport, RedirectPolicy, ResourceKind, ResourceRequest,
    ResourceScheduler, Response,
};

fn response_for(req: &ResourceRequest) -> Response {
    Response {
        status: 200,
        url: req.url.clone(),
        headers: vec![("content-type".into(), "image/png".into())],
        body: vec![1, 2, 3],
    }
}

fn request(url: &str, kind: ResourceKind) -> ResourceRequest {
    ResourceRequest::get(url, kind).with_policy(RedirectPolicy::default())
}

#[test]
fn four_images_are_in_flight_at_once() {
    let scheduler = ResourceScheduler::default();
    let group = LoadGroup::new();
    let requests: Vec<ResourceRequest> = (0..4)
        .map(|index| request(&format!("https://img.example/{index}.png"), ResourceKind::Image))
        .collect();

    let outcomes = scheduler.load(
        &|req: &ResourceRequest| {
            // Long enough that a sequential loader could not overlap them.
            std::thread::sleep(Duration::from_millis(40));
            Ok(response_for(req))
        },
        requests,
        &group,
    );

    let report = LoadReport::from_outcomes(&outcomes);
    assert_eq!(report.fetched, 4, "all four images arrive: {report:?}");
    assert_eq!(report.failed, 0);
    assert!(
        group.peak_in_flight() >= 2,
        "requests must overlap, peak was {}",
        group.peak_in_flight()
    );
    assert_eq!(group.in_flight(), 0, "nothing is left in flight");
    assert_eq!(outcomes.len(), 4, "one outcome per request, in order");
}

#[test]
fn a_stylesheet_is_dispatched_before_an_image() {
    let scheduler = ResourceScheduler::new(1, 6);
    let group = LoadGroup::new();
    let order = std::sync::Mutex::new(Vec::new());
    let requests = vec![
        request("https://a.example/photo.png", ResourceKind::Image),
        request("https://a.example/site.css", ResourceKind::Style),
    ];

    let outcomes = scheduler.load(
        &|req: &ResourceRequest| {
            order.lock().unwrap().push(req.kind);
            Ok(response_for(req))
        },
        requests,
        &group,
    );

    assert_eq!(LoadReport::from_outcomes(&outcomes).fetched, 2);
    assert_eq!(
        *order.lock().unwrap(),
        vec![ResourceKind::Style, ResourceKind::Image],
        "a blocking stylesheet goes first"
    );
}

#[test]
fn a_navigation_cancels_the_pending_loads() {
    let scheduler = ResourceScheduler::new(1, 6);
    let group = LoadGroup::new();
    let started = AtomicUsize::new(0);
    let requests: Vec<ResourceRequest> = (0..3)
        .map(|index| request(&format!("https://a.example/{index}.css"), ResourceKind::Style))
        .collect();

    let outcomes = scheduler.load(
        &|req: &ResourceRequest| {
            started.fetch_add(1, Ordering::SeqCst);
            // The navigation happens while the first request is on the wire.
            group.cancel();
            Ok(response_for(req))
        },
        requests,
        &group,
    );

    let report = LoadReport::from_outcomes(&outcomes);
    assert_eq!(
        report.cancelled, 3,
        "what was in flight and what never started are cancelled: {report:?}"
    );
    assert_eq!(report.failed, 0, "cancellation is not a failure");
    assert_eq!(report.fetched, 0, "no answer is used after a cancel");
    assert_eq!(started.load(Ordering::SeqCst), 1, "only one reached the wire");
    assert_eq!(group.in_flight(), 0, "the live counter returns to zero");
}

#[test]
fn a_failing_request_is_reported_apart_from_a_cancelled_one() {
    let scheduler = ResourceScheduler::default();
    let group = LoadGroup::new();
    let requests = vec![request("https://a.example/x.png", ResourceKind::Image)];
    let failed = scheduler.load(
        &|_: &ResourceRequest| Err(FetchError::Transport("connection reset".into())),
        requests,
        &group,
    );
    let report = LoadReport::from_outcomes(&failed);
    assert_eq!(report.failed, 1);
    assert_eq!(report.cancelled, 0);
}
