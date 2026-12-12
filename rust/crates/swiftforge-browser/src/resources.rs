//! The browser's resource pool (ADR 0056, D1–D3, D7).
//!
//! A renderer asks the browser for a subresource with `RequestResource`. The
//! browser used to answer that on the session's message loop, so one slow
//! image held every other message of the tab — its frames, its console, its
//! prompts — until the network answered. Here the request goes to a worker and
//! the loop carries on.
//!
//! Four rules make that safe:
//!
//! - **Only the pump writes to the renderer.** A worker calls the handler and
//!   posts the answer on a channel; [`Session::pump_resources`] drains that
//!   channel and sends `ResourceReady` / `ResourceFailed`. A worker never
//!   writes on the pipe, so it cannot block while holding the queue.
//! - **The handler is `Send + Sync`, not behind a mutex.** The pool calls it
//!   from several workers at once; a `Mutex<Box<dyn Fn>>` would make four
//!   workers take turns and buy no parallelism.
//! - **Four per document.** One pool serves one document, so the pool runs four
//!   workers: that is the per-document ceiling `four_images_are_in_flight_at_once`
//!   measures.
//! - **Six per host, whole browser.** The pools of a tab and of its isolated
//!   frames share one [`HostLimiter`], so two documents on one host cannot put
//!   more than six requests on the wire between them (D3). The limiter is per
//!   browser session, which is the widest scope one process can see.
//! - **One generation per document.** A new document, a stop, a crash or a
//!   close bumps the generation: queued work is skipped and an answer already
//!   on its way is dropped, never used (D7).

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use swiftforge_ipc::Message;

use crate::{
    ResourceReply, ResourceRequest, Session, SessionError, SharedResourceHandler, SharedStreamHandler,
    StreamRequest,
};

/// The requests one document may have on the wire at once (ADR 0056, D3).
pub const PER_DOCUMENT: usize = 4;

/// The requests the whole browser may have on one host at once (ADR 0056, D3).
pub const PER_HOST: usize = 6;

/// The ceiling every pool of one browser session shares.
///
/// A pool counts four workers, so the per-host rule cannot bind inside one
/// document: it binds between documents — a tab and its frames, two tabs of
/// one session — which is why the limiter lives beside the handler and not in
/// a pool. A worker waits for its host's slot, so a busy host slows its own
/// requests and nobody else's.
pub(crate) struct HostLimiter {
    slots: Mutex<HashMap<String, usize>>,
    free: Condvar,
}

impl HostLimiter {
    pub(crate) fn new() -> Self {
        HostLimiter {
            slots: Mutex::new(HashMap::new()),
            free: Condvar::new(),
        }
    }

    /// Take a slot for `host`, waiting while it already has six.
    fn acquire(self: &Arc<Self>, host: &str) -> HostSlot {
        let mut slots = self.slots.lock().unwrap();
        loop {
            let live = slots.entry(host.to_string()).or_insert(0);
            if *live < PER_HOST {
                *live += 1;
                break;
            }
            slots = self.free.wait(slots).unwrap();
        }
        drop(slots);
        HostSlot {
            limiter: Arc::clone(self),
            host: host.to_string(),
        }
    }

    fn release(&self, host: &str) {
        let mut slots = self.slots.lock().unwrap();
        if let Some(live) = slots.get_mut(host) {
            *live = live.saturating_sub(1);
            if *live == 0 {
                slots.remove(host);
            }
        }
        drop(slots);
        self.free.notify_all();
    }
}

/// One taken slot, given back when it drops — including while a worker unwinds.
pub(crate) struct HostSlot {
    limiter: Arc<HostLimiter>,
    host: String,
}

impl Drop for HostSlot {
    fn drop(&mut self) {
        self.limiter.release(&self.host);
    }
}

/// The host a request goes to, as the limiter counts it: lowercased, without
/// credentials, with a port only when it is not the scheme's default.
pub(crate) fn host_of(url: &str) -> String {
    let after_scheme = match url.find("://") {
        Some(at) => &url[at + 3..],
        None => url,
    };
    let authority = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    let host_port = match authority.rsplit_once('@') {
        Some((_, host)) => host,
        None => authority,
    };
    let host_port = host_port.to_ascii_lowercase();
    match host_port.rsplit_once(':') {
        Some((host, port)) if !host.is_empty() && port != "80" && port != "443" => {
            format!("{host}:{port}")
        }
        Some((host, _)) if !host.is_empty() => host.to_string(),
        _ => host_port,
    }
}

/// One finished request, as a worker hands it back to the pump.
pub(crate) struct Answer {
    pub request_id: u64,
    /// The document that asked. An answer from another generation is dropped.
    pub generation: u64,
    pub result: Result<ResourceReply, String>,
}

struct Job {
    request_id: u64,
    request: ResourceRequest,
    generation: u64,
}

/// One piece a live body's thread queued: bytes, or the reason it stopped.
pub(crate) enum StreamPart {
    Bytes(Vec<u8>),
    Failed(String),
}

/// One live body this document is reading.
pub(crate) struct StreamJob {
    request_id: u64,
    /// The body's URL, so a second open of the same stream can replace it.
    url: String,
    chunks: Receiver<StreamPart>,
}

impl Session {
    /// Open a live body on a thread of its own and keep its queue.
    ///
    /// Nothing waits here: the handler runs on the new thread and the pump
    /// forwards what it writes, so a body with no end never holds the loop.
    pub(crate) fn open_stream(
        &mut self,
        request_id: u64,
        request: StreamRequest,
    ) -> Result<(), SessionError> {
        // One live body per URL in a document. A document that is loaded twice
        // asks for the same stream twice; the first open keeps it and the second
        // is ended at once, so the page on screen is never left reading a body
        // that a newer document took over.
        let url = request.url.clone();
        if self.streams.iter().any(|job| job.url == url) {
            eprintln!("SF-DEBUG duplicate stream ended url={url}");
            return self.send(Message::StreamEnd {
                request_id,
                reason: Some("this document already has a live body for that URL".to_string()),
            });
        }
        let Some(handler) = self.stream_handler.clone() else {
            return self.send(Message::StreamEnd {
                request_id,
                reason: Some("this browser has no live-body handler".to_string()),
            });
        };
        let (sender, chunks) = channel();
        let spawned = thread::Builder::new()
            .name("swiftforge-stream".to_string())
            .spawn(move || {
                let mut sink = |bytes: &[u8]| {
                    sender.send(StreamPart::Bytes(bytes.to_vec())).is_ok()
                };
                if let Err(reason) = handler(&request, &mut sink) {
                    let _ = sender.send(StreamPart::Failed(reason));
                }
            });
        match spawned {
            Ok(_) => self.streams.push(StreamJob {
                request_id,
                url,
                chunks,
            }),
            Err(error) => self.send(Message::StreamEnd {
                request_id,
                reason: Some(format!("cannot start the stream thread: {error}")),
            })?,
        }
        Ok(())
    }

    /// Send every chunk a live body has queued, then its end when it stopped.
    ///
    /// Called from the pump, like [`Self::pump_resources`]: the handler's
    /// thread never writes on the renderer's pipe.
    pub(crate) fn pump_streams(&mut self) -> Result<(), SessionError> {
        if self.streams.is_empty() {
            return Ok(());
        }
        let jobs = std::mem::take(&mut self.streams);
        let mut alive = Vec::with_capacity(jobs.len());
        for job in jobs {
            let mut pieces: Vec<Vec<u8>> = Vec::new();
            let mut end: Option<Option<String>> = None;
            loop {
                match job.chunks.try_recv() {
                    Ok(StreamPart::Bytes(bytes)) => pieces.push(bytes),
                    Ok(StreamPart::Failed(reason)) => {
                        end = Some(Some(reason));
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        end = Some(None);
                        break;
                    }
                }
            }
            for bytes in pieces {
                self.send(Message::StreamChunk {
                    request_id: job.request_id,
                    bytes,
                })?;
            }
            match end {
                Some(reason) => self.send(Message::StreamEnd {
                    request_id: job.request_id,
                    reason,
                })?,
                None => alive.push(job),
            }
        }
        self.streams = alive;
        Ok(())
    }
}

struct Queue {
    jobs: Mutex<VecDeque<Job>>,
    work: Condvar,
    closed: AtomicBool,
    /// The current document. Bumped by `cancel`; a job of another generation
    /// never reaches the handler.
    generation: AtomicU64,
    handler: SharedResourceHandler,
    /// The browser's per-host ceiling, shared with every other document of the
    /// session. `None` only in a pool built by a test that does not care.
    limiter: Option<Arc<HostLimiter>>,
}

impl Queue {
    /// Take the next job, waiting until there is one or the pool closes.
    fn next(&self) -> Option<Job> {
        let mut jobs = self.jobs.lock().unwrap();
        loop {
            if self.closed.load(Ordering::SeqCst) {
                return None;
            }
            if let Some(job) = jobs.pop_front() {
                return Some(job);
            }
            jobs = self.work.wait(jobs).unwrap();
        }
    }
}

/// The workers of one document, and the answers they have finished.
pub(crate) struct ResourcePool {
    queue: Arc<Queue>,
    answers: Receiver<Answer>,
    sender: Sender<Answer>,
    /// How many workers were started: none until the first request, so a tab
    /// with no subresources costs no threads.
    workers: usize,
}

impl ResourcePool {
    pub(crate) fn new(
        handler: SharedResourceHandler,
        limiter: Option<Arc<HostLimiter>>,
    ) -> Self {
        let (sender, answers) = channel();
        ResourcePool {
            queue: Arc::new(Queue {
                jobs: Mutex::new(VecDeque::new()),
                work: Condvar::new(),
                closed: AtomicBool::new(false),
                generation: AtomicU64::new(0),
                handler,
                limiter,
            }),
            answers,
            sender,
            workers: 0,
        }
    }

    /// Start the workers, once.
    fn start(&mut self) {
        if self.workers > 0 {
            return;
        }
        for index in 0..PER_DOCUMENT {
            let queue = self.queue.clone();
            let answers = self.sender.clone();
            let spawned = thread::Builder::new()
                .name(format!("swiftforge-resource-{index}"))
                .spawn(move || work(queue, answers));
            if spawned.is_err() {
                // A thread that cannot start leaves the pool smaller, never
                // broken: the request waits for a worker that does exist.
                break;
            }
            self.workers += 1;
        }
    }

    /// Ask the workers for one request. Returns at once.
    pub(crate) fn enqueue(&mut self, request_id: u64, request: ResourceRequest) {
        self.start();
        let generation = self.queue.generation.load(Ordering::SeqCst);
        self.queue.jobs.lock().unwrap().push_back(Job {
            request_id,
            request,
            generation,
        });
        self.queue.work.notify_one();
    }

    /// A new document, a stop, a crash or a close: nothing queued or running
    /// may answer for the document this pool now serves.
    pub(crate) fn cancel(&mut self) {
        self.queue.generation.fetch_add(1, Ordering::SeqCst);
        self.queue.jobs.lock().unwrap().clear();
    }

    /// The document this pool serves: an answer from another one is stale.
    pub(crate) fn generation(&self) -> u64 {
        self.queue.generation.load(Ordering::SeqCst)
    }

    /// Every answer that is ready, without waiting.
    pub(crate) fn drain(&mut self) -> Vec<Answer> {
        let mut out = Vec::new();
        loop {
            match self.answers.try_recv() {
                Ok(answer) => out.push(answer),
                Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
            }
        }
        out
    }
}

impl Drop for ResourcePool {
    fn drop(&mut self) {
        self.queue.closed.store(true, Ordering::SeqCst);
        self.queue.work.notify_all();
    }
}

/// One worker's loop: take a job, run the handler, post the answer.
///
/// No lock is held while the handler runs, and nothing here writes on the
/// renderer's pipe: the pump does that.
fn work(queue: Arc<Queue>, answers: Sender<Answer>) {
    while let Some(job) = queue.next() {
        if job.generation != queue.generation.load(Ordering::SeqCst) {
            continue;
        }
        // The slot is held exactly as long as the request: released when the
        // guard drops, after the answer and before the next job, even when the
        // handler panics and the worker unwinds.
        let _slot = queue
            .limiter
            .as_ref()
            .map(|limiter| limiter.acquire(&host_of(&job.request.url)));
        let result = (queue.handler)(&job.request);
        let answer = Answer {
            request_id: job.request_id,
            generation: job.generation,
            result,
        };
        if answers.send(answer).is_err() {
            return;
        }
    }
}

impl Session {
    /// Send every finished request to the renderer.
    ///
    /// Called from every pass of the pump and from every wait loop, so an
    /// answer reaches the renderer within one loop turn of being ready.
    pub(crate) fn pump_resources(&mut self) -> Result<(), SessionError> {
        let answers = match self.resources.as_mut() {
            Some(pool) => {
                let current = pool.generation();
                pool.drain()
                    .into_iter()
                    .filter(|answer| answer.generation == current)
                    .collect::<Vec<_>>()
            }
            None => Vec::new(),
        };
        for answer in answers {
            match answer.result {
                Ok(reply) => self.send(Message::ResourceReady {
                    request_id: answer.request_id,
                    status: 200,
                    content_type: reply.content_type,
                    body: reply.body,
                })?,
                Err(reason) => self.send(Message::ResourceFailed {
                    request_id: answer.request_id,
                    reason,
                })?,
            }
        }
        Ok(())
    }

    /// Answer this document's requests with the handler of the session that
    /// spawned it, and give it a pool of its own: an isolated frame is a
    /// document too, and its four workers are counted per document — while the
    /// six-per-host ceiling stays the parent's, shared by both documents.
    pub(crate) fn adopt_resource_handler(
        &mut self,
        handler: &Option<SharedResourceHandler>,
        limiter: Option<Arc<HostLimiter>>,
    ) {
        self.resource_handler = handler.clone();
        self.resource_limiter = limiter.clone();
        self.resources = handler
            .as_ref()
            .map(|handler| ResourcePool::new(handler.clone(), limiter));
    }

    /// Stop answering for the document this session served: a new document, a
    /// stop, a crash or a close (ADR 0056, D7).
    pub(crate) fn cancel_resources(&mut self) {
        if let Some(pool) = self.resources.as_mut() {
            pool.cancel();
        }
        // A live body belongs to the document that asked for it: dropping its
        // queue makes the handler's sink fail, so it stops reading.
        self.streams.clear();
    }

    /// Answer this document's live bodies with the handler of the session that
    /// spawned it. An isolated frame is a document too.
    pub(crate) fn adopt_stream_handler(&mut self, handler: &Option<SharedStreamHandler>) {
        self.stream_handler = handler.clone();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::time::{Duration, Instant};

    fn request(url: &str) -> ResourceRequest {
        ResourceRequest {
            url: url.to_string(),
            kind: swiftforge_ipc::ResourceKind::Image,
            credentials: swiftforge_ipc::Credentials::Include,
            referrer: None,
            referrer_policy: None,
        }
    }

    fn wait_for_answers(pool: &mut ResourcePool, count: usize) -> Vec<Answer> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut out = Vec::new();
        while out.len() < count {
            out.extend(pool.drain());
            if out.len() >= count {
                break;
            }
            assert!(Instant::now() < deadline, "the pool never answered");
            thread::sleep(Duration::from_millis(2));
        }
        out
    }

    /// The pump is the only thread that may wait on a resource: the handler
    /// runs on a worker (ADR 0056, D2).
    #[test]
    fn the_handler_runs_off_the_calling_thread() {
        let caller = thread::current().id();
        let handler: SharedResourceHandler = Arc::new(move |_request: &ResourceRequest| {
            if thread::current().id() == caller {
                return Err("the handler ran on the caller's thread".to_string());
            }
            Ok(ResourceReply::new("text/plain", b"ok".to_vec()))
        });
        let mut pool = ResourcePool::new(handler, None);
        pool.enqueue(1, request("https://site.test/a.txt"));

        let answers = wait_for_answers(&mut pool, 1);
        assert_eq!(answers[0].request_id, 1);
        assert!(answers[0].result.is_ok(), "{:?}", answers[0].result);
    }

    /// A faster request finishes first and still answers for its own id: the
    /// request id is the identity, never the arrival order (ADR 0056, D2).
    #[test]
    fn answers_arrive_out_of_order_and_still_match_their_requests() {
        let handler: SharedResourceHandler = Arc::new(|request: &ResourceRequest| {
            let body = if request.url.contains("slow") {
                thread::sleep(Duration::from_millis(200));
                b"slow".to_vec()
            } else {
                b"fast".to_vec()
            };
            Ok(ResourceReply::new("text/plain", body))
        });
        let mut pool = ResourcePool::new(handler, None);
        pool.enqueue(1, request("https://site.test/slow.txt"));
        pool.enqueue(2, request("https://site.test/fast.txt"));

        let answers = wait_for_answers(&mut pool, 2);
        assert_eq!(answers[0].request_id, 2, "the fast answer came first");
        assert_eq!(answers[1].request_id, 1);
        let body = |answer: &Answer| match &answer.result {
            Ok(reply) => reply.body.clone(),
            Err(reason) => panic!("failed: {reason}"),
        };
        assert_eq!(body(&answers[0]), b"fast");
        assert_eq!(body(&answers[1]), b"slow");
    }

    /// Four requests per document, which is what the in-process scheduler
    /// proves and what a renderer's tab can expect (ADR 0056, D3).
    #[test]
    fn a_document_never_has_more_than_four_requests_in_flight() {
        let live = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let (seen_live, seen_peak) = (live.clone(), peak.clone());
        let handler: SharedResourceHandler = Arc::new(move |_request: &ResourceRequest| {
            let now = seen_live.fetch_add(1, Ordering::SeqCst) + 1;
            seen_peak.fetch_max(now, Ordering::SeqCst);
            thread::sleep(Duration::from_millis(120));
            seen_live.fetch_sub(1, Ordering::SeqCst);
            Ok(ResourceReply::new("text/plain", b"ok".to_vec()))
        });
        let mut pool = ResourcePool::new(handler, None);
        for id in 0..6 {
            pool.enqueue(id, request(&format!("https://site.test/{id}.txt")));
        }

        let answers = wait_for_answers(&mut pool, 6);
        assert_eq!(answers.len(), 6, "every request is answered");
        assert_eq!(
            peak.load(Ordering::SeqCst),
            PER_DOCUMENT,
            "four requests run at once, never more"
        );
    }

    /// A cancelled document keeps no answer, even for a request that was
    /// already on a worker (ADR 0056, D7).
    #[test]
    fn an_answer_from_a_cancelled_document_is_dropped() {
        let started = Arc::new(AtomicBool::new(false));
        let flag = started.clone();
        let handler: SharedResourceHandler = Arc::new(move |_request: &ResourceRequest| {
            flag.store(true, Ordering::SeqCst);
            thread::sleep(Duration::from_millis(150));
            Ok(ResourceReply::new("text/plain", b"old".to_vec()))
        });
        let mut pool = ResourcePool::new(handler, None);
        pool.enqueue(1, request("https://site.test/old.txt"));
        let deadline = Instant::now() + Duration::from_secs(5);
        while !started.load(Ordering::SeqCst) {
            assert!(Instant::now() < deadline, "the request never reached a worker");
            thread::sleep(Duration::from_millis(2));
        }
        pool.cancel();

        let answers = wait_for_answers(&mut pool, 1);
        assert_eq!(answers[0].request_id, 1);
        assert_ne!(
            answers[0].generation,
            pool.generation(),
            "an answer for the previous document must not be used"
        );
    }

    /// Two documents of one browser: eight requests to one host, but only six
    /// ever leave at once (ADR 0056, D3). Each pool alone would allow four, and
    /// together they would allow eight — the shared limiter is what stops it.
    #[test]
    fn one_host_never_has_more_than_six_requests_from_two_documents() {
        let live = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let (seen_live, seen_peak) = (live.clone(), peak.clone());
        let handler: SharedResourceHandler = Arc::new(move |_request: &ResourceRequest| {
            let now = seen_live.fetch_add(1, Ordering::SeqCst) + 1;
            seen_peak.fetch_max(now, Ordering::SeqCst);
            thread::sleep(Duration::from_millis(150));
            seen_live.fetch_sub(1, Ordering::SeqCst);
            Ok(ResourceReply::new("text/plain", b"ok".to_vec()))
        });
        let limiter = Arc::new(HostLimiter::new());
        let mut first = ResourcePool::new(handler.clone(), Some(limiter.clone()));
        let mut second = ResourcePool::new(handler, Some(limiter));
        for id in 0..4 {
            first.enqueue(id, request(&format!("https://site.test/{id}.txt")));
            second.enqueue(100 + id, request(&format!("https://site.test/{id}.txt")));
        }

        let mut answers = wait_for_answers(&mut first, 4);
        answers.extend(wait_for_answers(&mut second, 4));
        assert_eq!(answers.len(), 8, "every request is answered");
        let peak = peak.load(Ordering::SeqCst);
        assert!(peak <= PER_HOST, "{peak} requests reached one host at once");
        assert!(
            peak > PER_DOCUMENT,
            "the peak was a pool's four ({peak}), so the host ceiling never bound"
        );
    }

    /// The ceiling is per host, not for the browser: a second host keeps its
    /// own six slots, so a slow site cannot hold another site back.
    #[test]
    fn a_busy_host_does_not_hold_another_host_back() {
        let live = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let (seen_live, seen_peak) = (live.clone(), peak.clone());
        let handler: SharedResourceHandler = Arc::new(move |_request: &ResourceRequest| {
            let now = seen_live.fetch_add(1, Ordering::SeqCst) + 1;
            seen_peak.fetch_max(now, Ordering::SeqCst);
            thread::sleep(Duration::from_millis(150));
            seen_live.fetch_sub(1, Ordering::SeqCst);
            Ok(ResourceReply::new("text/plain", b"ok".to_vec()))
        });
        let limiter = Arc::new(HostLimiter::new());
        let mut first = ResourcePool::new(handler.clone(), Some(limiter.clone()));
        let mut second = ResourcePool::new(handler, Some(limiter));
        for id in 0..4 {
            first.enqueue(id, request(&format!("https://busy.test/{id}.txt")));
            second.enqueue(100 + id, request(&format!("https://quiet.test/{id}.txt")));
        }

        let mut answers = wait_for_answers(&mut first, 4);
        answers.extend(wait_for_answers(&mut second, 4));
        assert_eq!(answers.len(), 8, "every request is answered");
        let peak = peak.load(Ordering::SeqCst);
        assert!(
            peak > PER_HOST,
            "both hosts ran at once only up to the single host's {PER_HOST} ({peak})"
        );
    }

    #[test]
    fn the_limiter_counts_a_host_without_credentials_or_a_default_port() {
        assert_eq!(host_of("https://User:Secret@Example.COM:443/a?b#c"), "example.com");
        assert_eq!(host_of("http://example.com/index.html"), "example.com");
        assert_eq!(host_of("http://example.com:8080/x"), "example.com:8080");
        assert_eq!(host_of("https://[::1]:8443/x"), "[::1]:8443");
    }
}
