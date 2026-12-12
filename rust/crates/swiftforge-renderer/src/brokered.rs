//! Script `fetch` answered by the browser process.
//!
//! The renderer has no network (ADR 0010). When page script calls `fetch`, this
//! [`Fetcher`] turns it into `RequestResource` and waits for the browser's
//! answer, so cookies, identity headers and policy stay on the privileged side.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use swiftforge_ipc::{Credentials, Message, ResourceKind};
use swiftforge_net::{FetchError, FetchRequest, Fetcher, RedirectPolicy, Response};

use crate::link::{Link, LinkWriter};

/// A [`Fetcher`] that asks the browser and blocks for the answer.
pub struct BrokeredFetch {
    link: Link,
    /// The document this fetcher serves. One process hosts several tabs, so a
    /// request has to say whose it is: unscoped, it would reach the browser as
    /// the first tab's and a second tab's render would wait for an answer that
    /// never comes.
    target: u64,
    next_request: Cell<u64>,
    /// The live bodies this document reads: the loop feeds each one from the
    /// browser's `StreamChunk`s.
    streams: Arc<StreamRouter>,
    next_stream: Cell<u64>,
}

impl BrokeredFetch {
    pub fn new(link: Link, target: u64, streams: Arc<StreamRouter>) -> Self {
        BrokeredFetch {
            link,
            target,
            // The main resource path numbers from 1; stay out of it, and out of
            // the async fetch path's 2 000 000.
            next_request: Cell::new(1_000_000),
            streams,
            next_stream: Cell::new(3_000_000),
        }
    }

    /// A live body for `url`: the browser sends the bytes as they arrive, and
    /// the reader blocks for the next chunk instead of waiting for the end of a
    /// body that may never end. `None` means the request could not leave.
    pub fn open_stream(&self, url: &str) -> Option<Box<dyn std::io::Read + Send>> {
        let request_id = self.next_stream.get();
        self.next_stream.set(request_id + 1);
        let reader = self.streams.register(request_id);
        let request = Message::OpenStream {
            request_id,
            url: url.to_string(),
            kind: ResourceKind::Other,
            credentials: Credentials::Include,
            referrer: None,
        };
        let framed = if self.target == 0 {
            request
        } else {
            Message::ToTarget {
                target: self.target,
                inner: Box::new(request),
            }
        };
        if self.link.send(&framed).is_err() {
            self.streams.forget(request_id);
            return None;
        }
        Some(Box::new(StreamReader::new(reader)))
    }
}

/// The live bodies one document reads.
///
/// A reader thread of the page waits on its channel; the message loop hands
/// it what the browser sent, so no page code ever reads the pipe.
#[derive(Default)]
pub struct StreamRouter {
    readers: Mutex<HashMap<u64, std::sync::mpsc::Sender<Option<Vec<u8>>>>>,
}

impl StreamRouter {
    pub fn new() -> Self {
        StreamRouter::default()
    }

    /// Take the reader half for `request_id`.
    fn register(&self, request_id: u64) -> std::sync::mpsc::Receiver<Option<Vec<u8>>> {
        let (sender, receiver) = std::sync::mpsc::channel();
        self.readers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(request_id, sender);
        receiver
    }

    fn forget(&self, request_id: u64) {
        self.readers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&request_id);
    }

    /// Hand a stream message to its reader. `false` means no reader waits for
    /// that id, so the message is not this router's.
    pub fn route(&self, message: &Message) -> bool {
        match message {
            Message::StreamChunk { request_id, bytes } => {
                let readers = self
                    .readers
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                match readers.get(request_id) {
                    Some(sender) => sender.send(Some(bytes.clone())).is_ok(),
                    None => false,
                }
            }
            Message::StreamEnd { request_id, .. } => {
                let sender = self
                    .readers
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .remove(request_id);
                match sender {
                    Some(sender) => {
                        let _ = sender.send(None);
                        true
                    }
                    None => false,
                }
            }
            _ => false,
        }
    }

    /// The document is gone: every reader ends instead of waiting for chunks
    /// that will not come.
    pub fn close(&self) {
        self.readers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }

    /// How many live bodies wait right now (diagnostics and tests).
    pub fn waiting(&self) -> usize {
        self.readers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }
}

/// The reading half of one live body: the chunks the loop routed, in order.
pub struct StreamReader {
    chunks: std::sync::mpsc::Receiver<Option<Vec<u8>>>,
    pending: Vec<u8>,
    offset: usize,
}

impl StreamReader {
    fn new(chunks: std::sync::mpsc::Receiver<Option<Vec<u8>>>) -> Self {
        StreamReader {
            chunks,
            pending: Vec::new(),
            offset: 0,
        }
    }
}

impl std::io::Read for StreamReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        while self.offset >= self.pending.len() {
            match self.chunks.recv() {
                Ok(Some(bytes)) => {
                    self.pending = bytes;
                    self.offset = 0;
                }
                // The end of the body, or a document that went away.
                Ok(None) | Err(_) => return Ok(0),
            }
        }
        let take = buf.len().min(self.pending.len() - self.offset);
        buf[..take].copy_from_slice(&self.pending[self.offset..self.offset + take]);
        self.offset += take;
        Ok(take)
    }
}

/// What a routed answer carries: the status, the content type and the bytes.
/// A failure is the browser's reason.
pub type RoutedAnswer = Result<(u16, String, Vec<u8>), String>;

/// The answers the message loop hands to fetch workers.
///
/// A worker never reads the pipe (the loop owns the reader): it registers an
/// id, sends its request, and waits. The loop reads `ResourceReady` /
/// `ResourceFailed`, asks [`deliver`](FetchRouter::deliver) whether a worker
/// waits for that id, and the worker wakes.
#[derive(Default)]
pub struct FetchRouter {
    waiters: Mutex<HashMap<u64, SyncSender<RoutedAnswer>>>,
    /// The document is gone: no new request may wait for it.
    closed: std::sync::atomic::AtomicBool,
}

impl FetchRouter {
    pub fn new() -> Self {
        FetchRouter::default()
    }

    /// Hand `outcome` to the worker waiting for `request_id`.
    ///
    /// `false` means no fetch is waiting: the message belongs to the document's
    /// own subresource loads and the caller handles it as before.
    pub fn deliver(&self, request_id: u64, outcome: RoutedAnswer) -> bool {
        let waiter = self
            .waiters
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&request_id);
        match waiter {
            Some(sender) => sender.send(outcome).is_ok(),
            None => false,
        }
    }

    fn forget(&self, request_id: u64) {
        self.waiters
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&request_id);
    }

    /// How many workers wait right now (diagnostics and tests).
    pub fn waiting(&self) -> usize {
        self.waiters
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }

    /// Hand an answer to the worker waiting for it, if one is.
    ///
    /// `false` means no fetch asked for this request id, so the message belongs
    /// to the document's own subresource loads.
    pub fn route(&self, message: &crate::Message) -> bool {
        match message {
            crate::Message::ResourceReady {
                request_id,
                status,
                content_type,
                body,
            } => self.deliver(*request_id, Ok((*status, content_type.clone(), body.clone()))),
            crate::Message::ResourceFailed { request_id, reason } => {
                self.deliver(*request_id, Err(reason.clone()))
            }
            _ => false,
        }
    }

    /// The document is gone: no worker waits any more.
    ///
    /// Dropping the senders makes every blocked worker return at once instead
    /// of holding its thread for the 60 s a lost answer would cost, and a
    /// request that arrives afterwards fails fast rather than waiting for a
    /// document no one serves.
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.waiters
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }
}

/// A [`Fetcher`] the page can call from a worker: the request goes out on the
/// shared writer, the answer comes back through the [`FetchRouter`].
///
/// This is what `WebContext::set_fetch_dispatch` takes in a renderer process:
/// the interpreter keeps running while the browser answers (ADR 0056, step 2).
#[derive(Clone)]
pub struct AsyncBrokeredFetch {
    writer: LinkWriter,
    target: u64,
    router: Arc<FetchRouter>,
    next_request: Arc<AtomicU64>,
}

impl AsyncBrokeredFetch {
    pub fn new(writer: LinkWriter, target: u64, router: Arc<FetchRouter>) -> Self {
        AsyncBrokeredFetch {
            writer,
            target,
            router,
            next_request: Arc::new(AtomicU64::new(2_000_000)),
        }
    }

    /// Send `req` and wait for its answer, off the loop's thread.
    pub fn request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        if self.router.closed.load(Ordering::SeqCst) {
            return Err(FetchError::Transport("the document is closed".into()));
        }
        let request_id = self.next_request.fetch_add(1, Ordering::SeqCst);
        let (sender, receiver) = sync_channel(1);
        self.router
            .waiters
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(request_id, sender);
        let request = Message::RequestResource {
            request_id,
            url: req.url.clone(),
            kind: ResourceKind::Other,
            credentials: Credentials::Include,
            referrer: req.referer.clone(),
        };
        let framed = if self.target == 0 {
            request
        } else {
            Message::FromTarget {
                target: self.target,
                inner: Box::new(request),
            }
        };
        if let Err(error) = self.writer.send(&framed) {
            self.router.forget(request_id);
            return Err(FetchError::Transport(error.to_string()));
        }
        match receiver.recv_timeout(Duration::from_secs(60)) {
            Ok(Ok((status, content_type, body))) => {
                let mut headers = Vec::new();
                if !content_type.is_empty() {
                    headers.push(("content-type".to_string(), content_type));
                }
                Ok(Response {
                    status,
                    url: req.url.clone(),
                    headers,
                    body,
                })
            }
            Ok(Err(reason)) => Err(FetchError::Transport(reason)),
            // The answer never came: drop the slot so a late one is ignored
            // rather than sent into a dead channel.
            Err(_) => {
                self.router.forget(request_id);
                Err(FetchError::Timeout)
            }
        }
    }
}

impl Fetcher for BrokeredFetch {
    fn fetch(&self, url: &str, policy: RedirectPolicy) -> Result<Response, FetchError> {
        self.fetch_request(&FetchRequest::get(url).with_policy(policy))
    }

    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        let request_id = self.next_request.get();
        self.next_request.set(request_id + 1);
        // Only the referrer travels: the browser's broker derives `Origin`,
        // attaches cookies and applies redirect policy.
        let request = Message::RequestResource {
            request_id,
            url: req.url.clone(),
            kind: ResourceKind::Other,
            credentials: Credentials::Include,
            referrer: req.referer.clone(),
        };
        self.link
            .send(&if self.target == 0 {
                request
            } else {
                // Renderer-to-browser scoping is `FromTarget`; an unscoped
                // request would be answered for the first tab of the process.
                Message::FromTarget {
                    target: self.target,
                    inner: Box::new(request),
                }
            })
            .map_err(|e| FetchError::Transport(e.to_string()))?;
        loop {
            let Some(mut msg) = self
                .link
                .next_raw()
                .map_err(|e| FetchError::Transport(e.to_string()))?
            else {
                return Err(FetchError::Transport(
                    "browser closed the pipe during fetch".into(),
                ));
            };
            // This document's answer is enveloped (`ToTarget`): anything
            // scoped to another tab of the process goes back for the main loop.
            if let Message::ToTarget { target, inner } = msg {
                if target != self.target {
                    self.link.defer(Message::ToTarget { target, inner });
                    continue;
                }
                msg = *inner;
            }
            // The browser offered this process's worker a request it controls.
            // Answering here, inside the wait, is what keeps the two from
            // waiting on each other: this call is already reading the pipe
            // (ADR 0058, D6).
            if let Message::ServiceWorkerFetch { id, url, method } = &msg {
                let answer = crate::service_worker::answer_fetch(*id, url, method);
                let scoped = if self.target == 0 {
                    answer
                } else {
                    Message::ToTarget {
                        target: self.target,
                        inner: Box::new(answer),
                    }
                };
                self.link
                    .send(&scoped)
                    .map_err(|e| FetchError::Transport(e.to_string()))?;
                continue;
            }
            match msg {
                Message::ResourceReady {
                    request_id: id,
                    status,
                    content_type,
                    body,
                } if id == request_id => {
                    let mut headers = Vec::new();
                    if !content_type.is_empty() {
                        headers.push(("content-type".to_string(), content_type));
                    }
                    return Ok(Response {
                        status,
                        url: req.url.clone(),
                        headers,
                        body,
                    });
                }
                Message::ResourceFailed { request_id: id, reason } if id == request_id => {
                    return Err(FetchError::Transport(reason));
                }
                other => self.link.defer(other),
            }
        }
    }
}

#[cfg(all(test, unix))]
mod routing_tests {
    use super::*;
    use std::io::Read;
    use std::os::unix::net::UnixStream;
    use swiftforge_ipc::FrameReader;

    /// The loop owns the reader. A worker sends its request out, and the answer
    /// it receives is the one the loop routed to its id (ADR 0056, step 2).
    #[test]
    fn a_fetch_worker_waits_and_the_loop_routes_its_answer() {
        let (renderer_end, loop_end) = UnixStream::pair().expect("a socket pair");
        let link = Link::new(std::io::empty(), renderer_end);
        let router = Arc::new(FetchRouter::new());
        let fetch = AsyncBrokeredFetch::new(link.writer(), 0, router.clone());

        let loop_router = router.clone();
        let loop_thread = std::thread::spawn(move || {
            let reader: Box<dyn Read> = Box::new(loop_end);
            let mut reader = FrameReader::new(reader);
            let message = reader.read_frame().expect("a frame").expect("the request");
            match message {
                Message::RequestResource { request_id, url, .. } => {
                    assert_eq!(url, "https://a.example/data");
                    assert!(loop_router.deliver(
                        request_id,
                        Ok((200, "text/plain".to_string(), b"body".to_vec()))
                    ));
                }
                _ => panic!("the worker sent something other than RequestResource"),
            }
        });

        let response = fetch
            .request(&FetchRequest::get("https://a.example/data"))
            .expect("the routed answer");
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"body");
        loop_thread.join().expect("the loop thread ends");
    }

    /// An answer no fetch waits for is left to the loop: a document's own
    /// subresource loads still receive theirs.
    #[test]
    fn an_answer_with_no_waiter_is_left_to_the_loop() {
        let router = FetchRouter::new();
        assert!(!router.deliver(7, Ok((200, String::new(), Vec::new()))));
    }

    /// A closed document wakes its waiters at once, and a later request fails
    /// instead of waiting for an answer no loop will route.
    #[test]
    fn closing_a_document_wakes_every_waiter() {
        let (renderer_end, _loop_end) = UnixStream::pair().expect("a socket pair");
        let link = Link::new(std::io::empty(), renderer_end);
        let router = Arc::new(FetchRouter::new());
        let fetch = Arc::new(AsyncBrokeredFetch::new(link.writer(), 0, router.clone()));

        let worker = {
            let fetch = fetch.clone();
            std::thread::spawn(move || fetch.request(&FetchRequest::get("https://a.example/x")))
        };
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while router.waiting() == 0 {
            assert!(std::time::Instant::now() < deadline, "the worker never waited");
            std::thread::sleep(Duration::from_millis(2));
        }
        router.close();

        let outcome = worker.join().expect("the worker finishes");
        assert!(outcome.is_err(), "a closed document answers its waiter with a failure");
        assert!(
            fetch
                .request(&FetchRequest::get("https://a.example/y"))
                .is_err(),
            "a request made after the close does not wait"
        );
    }
}
