//! Parallel subresource loading, with priority and cancellation.
//!
//! The renderer has no network (ADR 0010). The browser process owns the
//! fetcher, and this module is where its requests are ordered and run at the
//! same time: style, script and module requests go first, then fonts, then
//! images and everything else, with at most `workers` in flight and at most
//! `per_host` to any one host.
//!
//! A [`LoadGroup`] is one navigation's worth of requests. Cancelling it — a
//! new navigation, a frame destroyed — stops what has not started and reports
//! it as [`LoadOutcome::Cancelled`]. Cancellation is not a failure: the report
//! counts it apart from an error, because nothing went wrong.
//!
//! A request already on the wire is stopped too: the group hands its flag to the
//! transport, which reads it between hops and between body chunks. What was in
//! flight reports cancelled either way, so the outcome is the same whether the
//! transport stopped early or answered after the fact.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use crate::broker::{ResourceKind, ResourceRequest};
use crate::fetcher::FetchError;
use crate::response::Response;

/// The outcome of one scheduled request.
#[derive(Debug, Clone)]
pub enum LoadOutcome {
    Fetched(Response),
    /// The group was cancelled before the answer was used.
    Cancelled,
    Failed(FetchError),
}

impl LoadOutcome {
    pub fn is_failure(&self) -> bool {
        matches!(self, LoadOutcome::Failed(_))
    }

    pub fn response(&self) -> Option<&Response> {
        match self {
            LoadOutcome::Fetched(response) => Some(response),
            _ => None,
        }
    }
}

/// How a load ended, counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LoadReport {
    pub fetched: usize,
    pub cancelled: usize,
    pub failed: usize,
}

impl LoadReport {
    pub fn from_outcomes(outcomes: &[LoadOutcome]) -> Self {
        let mut report = LoadReport::default();
        for outcome in outcomes {
            match outcome {
                LoadOutcome::Fetched(_) => report.fetched += 1,
                LoadOutcome::Cancelled => report.cancelled += 1,
                LoadOutcome::Failed(_) => report.failed += 1,
            }
        }
        report
    }
}

/// The requests one navigation owns, shared by the loading threads.
#[derive(Clone, Default)]
pub struct LoadGroup {
    state: Arc<GroupState>,
}

#[derive(Default)]
struct GroupState {
    /// Shared with the transports, so a stop reaches a request on the wire.
    cancelled: Arc<AtomicBool>,
    in_flight: AtomicUsize,
    peak: AtomicUsize,
    issued: AtomicUsize,
}

impl LoadGroup {
    pub fn new() -> Self {
        LoadGroup::default()
    }

    /// Cancel everything that has not started; what is in flight stops at the
    /// transports' next check and reports cancelled.
    pub fn cancel(&self) {
        self.state.cancelled.store(true, Ordering::SeqCst);
    }

    /// The flag the transports watch while a request is on the wire.
    pub fn token(&self) -> Arc<AtomicBool> {
        self.state.cancelled.clone()
    }

    pub fn is_cancelled(&self) -> bool {
        self.state.cancelled.load(Ordering::SeqCst)
    }

    pub fn in_flight(&self) -> usize {
        self.state.in_flight.load(Ordering::SeqCst)
    }

    /// The most requests this group ever had on the wire at one time.
    pub fn peak_in_flight(&self) -> usize {
        self.state.peak.load(Ordering::SeqCst)
    }

    /// How many requests reached the fetcher.
    pub fn issued(&self) -> usize {
        self.state.issued.load(Ordering::SeqCst)
    }

    fn begin(&self) {
        self.state.issued.fetch_add(1, Ordering::SeqCst);
        let now = self.state.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.state.peak.fetch_max(now, Ordering::SeqCst);
    }

    fn end(&self) {
        self.state.in_flight.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Runs a navigation's requests: `workers` at a time, `per_host` to one host.
#[derive(Debug, Clone, Copy)]
pub struct ResourceScheduler {
    workers: usize,
    per_host: usize,
}

impl Default for ResourceScheduler {
    /// Four requests at once is what the broker can keep busy without queueing
    /// behind one host; six to a host matches a browser's per-host ceiling.
    fn default() -> Self {
        ResourceScheduler {
            workers: 4,
            per_host: 6,
        }
    }
}

impl ResourceScheduler {
    pub fn new(workers: usize, per_host: usize) -> Self {
        ResourceScheduler {
            workers: workers.max(1),
            per_host: per_host.max(1),
        }
    }

    /// Load `requests`, highest priority first, and answer one outcome per
    /// request in the order asked.
    ///
    /// `dispatch` is where identity is attached: in the browser it is
    /// `|req| broker.fetch_resource(req)`, so every request still carries the
    /// document's `Origin`, `Referer` and cookies, and parallel loading never
    /// opens a second path around the broker.
    pub fn load<D>(
        &self,
        dispatch: &D,
        requests: Vec<ResourceRequest>,
        group: &LoadGroup,
    ) -> Vec<LoadOutcome>
    where
        D: Fn(&ResourceRequest) -> Result<Response, FetchError> + Sync,
    {
        if requests.is_empty() {
            return Vec::new();
        }
        let mut order: Vec<usize> = (0..requests.len()).collect();
        order.sort_by_key(|&index| priority(requests[index].kind));

        let queue = Mutex::new(VecDeque::from(order));
        let slots: Mutex<Vec<Option<LoadOutcome>>> = Mutex::new((0..requests.len()).map(|_| None).collect());
        let gate = HostGate::new(self.per_host);
        let workers = self.workers.min(requests.len());

        thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| loop {
                    // The queue lock is released before the fetch: a slow
                    // request must not hold the next worker's turn.
                    let next = queue.lock().unwrap().pop_front();
                    let Some(index) = next else { break };
                    let request = &requests[index];
                    if group.is_cancelled() {
                        slots.lock().unwrap()[index] = Some(LoadOutcome::Cancelled);
                        continue;
                    }
                    let _permit = gate.enter(host_of(&request.url));
                    if group.is_cancelled() {
                        slots.lock().unwrap()[index] = Some(LoadOutcome::Cancelled);
                        continue;
                    }
                    // The transport gets the group's flag, so a stop reaches
                    // the connection instead of waiting for its timeout.
                    let mut request = request.clone();
                    request.cancel = Some(group.token());
                    group.begin();
                    let outcome = match dispatch(&request) {
                        Ok(response) => LoadOutcome::Fetched(response),
                        Err(error) => LoadOutcome::Failed(error),
                    };
                    group.end();
                    let outcome = if group.is_cancelled() {
                        LoadOutcome::Cancelled
                    } else {
                        outcome
                    };
                    slots.lock().unwrap()[index] = Some(outcome);
                });
            }
        });

        slots
            .into_inner()
            .unwrap()
            .into_iter()
            .map(|slot| slot.unwrap_or(LoadOutcome::Cancelled))
            .collect()
    }
}

/// Lower runs first. A document is the reason for the load, not a subresource.
fn priority(kind: ResourceKind) -> u8 {
    match kind {
        ResourceKind::Document | ResourceKind::Style | ResourceKind::Script | ResourceKind::Module => 0,
        ResourceKind::Font => 1,
        ResourceKind::Image => 2,
        ResourceKind::Other => 3,
    }
}

fn host_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|parsed| parsed.host_str().map(|host| host.to_ascii_lowercase()))
        .unwrap_or_default()
}

/// A per-host ceiling: workers wait here instead of piling onto one origin,
/// which is what makes four requests to four hosts faster than four to one.
struct HostGate {
    per_host: usize,
    state: Mutex<HashMap<String, usize>>,
    released: Condvar,
}

impl HostGate {
    fn new(per_host: usize) -> Self {
        HostGate {
            per_host,
            state: Mutex::new(HashMap::new()),
            released: Condvar::new(),
        }
    }

    fn enter(&self, host: String) -> HostPermit<'_> {
        let mut counts = self.state.lock().unwrap();
        while counts.get(&host).copied().unwrap_or(0) >= self.per_host {
            counts = self.released.wait(counts).unwrap();
        }
        *counts.entry(host.clone()).or_insert(0) += 1;
        HostPermit { gate: self, host }
    }
}

struct HostPermit<'a> {
    gate: &'a HostGate,
    host: String,
}

impl Drop for HostPermit<'_> {
    fn drop(&mut self) {
        let mut counts = self.gate.state.lock().unwrap();
        let left = counts.get(&self.host).copied().unwrap_or(1).saturating_sub(1);
        if left == 0 {
            counts.remove(&self.host);
        } else {
            counts.insert(self.host.clone(), left);
        }
        drop(counts);
        self.gate.released.notify_all();
    }
}
