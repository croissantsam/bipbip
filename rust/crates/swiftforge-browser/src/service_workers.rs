//! The browser's service worker registrations, and what a controlled request
//! does (ADR 0058, D5 and D6).
//!
//! The registry belongs to this process: a registration outlives the tab that
//! made it, and only this side may say that a request is answered by a worker.
//! This module also holds the broker's half of D6: a request whose URL is inside
//! an activated registration's scope is offered to the worker that controls it,
//! before the network is asked.
//!
//! **A slow worker never holds the browser.** The event starts, the request is
//! parked, and the browser carries on; a later pass of the loop asks again with
//! `try_recv`, which never waits. At the deadline the request goes to the
//! network, and a console line says which request and why. The wait is the
//! worker's, never the loop's.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use swiftforge_ipc::{Message, RequestId, WorkerRegistration};
use swiftforge_origin::service_worker::{RegisterError, Registration, WorkerState};
use swiftforge_origin::Origin;

use crate::ResourceRequest;

pub use swiftforge_origin::service_worker::ServiceWorkerStore;

/// How long a worker has to answer a `fetch` event before the network takes the
/// request (ADR 0058, D6).
pub const FETCH_DEADLINE: Duration = Duration::from_secs(5);

/// What a worker answers a controlled request with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchAnswer {
    /// `respondWith` answered: these bytes, this status and this content type.
    Response {
        status: u16,
        content_type: String,
        body: Vec<u8>,
    },
    /// The worker did not call `respondWith`: the network answers, as the spec
    /// says and as the difference between "no worker" and "a worker that
    /// declined" requires.
    Fallback,
    /// `respondWith` threw: the request fails, and the page reads its own error.
    Failed(String),
}

/// The worker that answers a controlled request.
///
/// The worker host of ADR 0058 D2 implements this over its pipe. A browser with
/// none installed never intercepts, so a registration that cannot answer
/// changes nothing about the network.
pub trait FetchInterceptor {
    /// Start a `fetch` event named `id` for `url` in the worker that controls
    /// it.
    ///
    /// This must return at once: the answer travels on the channel, possibly
    /// from another thread. A host that blocks here would defeat the deadline,
    /// because the browser cannot interrupt a call it is inside.
    fn start_fetch_event(&self, id: u64, origin: &Origin, url: &str) -> Receiver<FetchAnswer>;

    /// Take an answer the browser received for `id`. A host that answers on its
    /// own channel needs nothing here; one whose worker lives in a renderer
    /// process finds its waiting sender with this.
    fn deliver(&self, _id: u64, _answer: FetchAnswer) {}
}

/// The worker host when the worker runs in the renderer process (the shell's
/// shape before the worker gets a process of its own, ADR 0058, D2): the
/// browser sends one `ServiceWorkerFetch` and the renderer answers from the
/// realm already running there.
pub(crate) struct RendererWorkerHost {
    send: Rc<dyn Fn(Message) -> Result<(), crate::SessionError>>,
    /// Events the renderer has yet to answer, by id.
    pending: RefCell<HashMap<u64, std::sync::mpsc::Sender<FetchAnswer>>>,
}

impl RendererWorkerHost {
    pub(crate) fn new(
        send: Rc<dyn Fn(Message) -> Result<(), crate::SessionError>>,
    ) -> RendererWorkerHost {
        RendererWorkerHost {
            send,
            pending: RefCell::new(HashMap::new()),
        }
    }
}

impl FetchInterceptor for RendererWorkerHost {
    fn start_fetch_event(&self, id: u64, _origin: &Origin, url: &str) -> Receiver<FetchAnswer> {
        let (sender, answers) = std::sync::mpsc::channel();
        self.pending.borrow_mut().insert(id, sender);
        let event = Message::ServiceWorkerFetch {
            id,
            url: url.to_string(),
            method: "GET".to_string(),
        };
        if (self.send)(event).is_err() {
            // The renderer is gone: a dropped sender reads as a dead worker,
            // so the network answers at once instead of at the deadline.
            self.pending.borrow_mut().remove(&id);
        }
        answers
    }

    fn deliver(&self, id: u64, answer: FetchAnswer) {
        if let Some(sender) = self.pending.borrow_mut().remove(&id) {
            let _ = sender.send(answer);
        }
    }
}

/// A controlled request that is waiting for its worker.
struct PendingFetch {
    request_id: RequestId,
    /// The request as it arrived, so the network can still answer it.
    request: ResourceRequest,
    /// When the worker runs out of time and the network takes over.
    deadline: Instant,
    answers: Receiver<FetchAnswer>,
}

/// The registrations this browser owns, and the worker host that answers for
/// them.
pub(crate) struct ServiceWorkers {
    store: Option<Arc<ServiceWorkerStore>>,
    interceptor: Option<Rc<dyn FetchInterceptor>>,
    /// How long a worker has to answer; `FETCH_DEADLINE` unless a host or a test
    /// says otherwise.
    deadline: Duration,
    /// Requests a worker is answering, or ignoring, right now.
    pending: RefCell<Vec<PendingFetch>>,
    /// The next `fetch` event's id: one per event, so the answer that comes
    /// back names the request it settles and no other.
    next_event: Cell<u64>,
}

impl Default for ServiceWorkers {
    fn default() -> Self {
        ServiceWorkers {
            store: None,
            interceptor: None,
            deadline: FETCH_DEADLINE,
            pending: RefCell::new(Vec::new()),
            next_event: Cell::new(1),
        }
    }
}

impl ServiceWorkers {
    /// Give the browser its registry. Every tab is given this store, so a
    /// registration made in one tab controls a document another tab loads.
    pub(crate) fn set_store(&mut self, store: Arc<ServiceWorkerStore>) {
        self.store = Some(store);
    }

    /// The registry this browser owns, when one was installed.
    pub(crate) fn store(&self) -> Option<Arc<ServiceWorkerStore>> {
        self.store.clone()
    }

    /// Install the worker host that answers a controlled request.
    pub fn set_interceptor(&mut self, interceptor: Rc<dyn FetchInterceptor>) {
        self.interceptor = Some(interceptor);
    }

    /// Answer a controlled request from the worker the renderer process runs:
    /// `send` puts one message on that process's pipe.
    pub(crate) fn set_renderer_host(
        &mut self,
        send: Rc<dyn Fn(Message) -> Result<(), crate::SessionError>>,
    ) {
        self.interceptor = Some(Rc::new(RendererWorkerHost::new(send)));
    }

    /// Set how long a worker has to answer a `fetch` event.
    pub fn set_deadline(&mut self, deadline: Duration) {
        self.deadline = deadline;
    }

    /// How long a worker has to answer, as the console line names it.
    pub(crate) fn deadline(&self) -> Duration {
        self.deadline
    }

    /// Answer one registry verb. `None` means the message is not one.
    pub(crate) fn handle(&self, msg: &Message) -> Option<Message> {
        match msg {
            Message::RegisterWorker {
                request_id,
                origin,
                script_url,
                scope,
            } => Some(self.register(*request_id, origin, script_url, scope.as_deref())),
            Message::GetRegistration { request_id, origin } => {
                let origin = Origin::from_page_url(origin);
                let registration = self.store.as_ref().and_then(|s| s.registration(&origin));
                Some(Message::WorkerRegistered {
                    request_id: *request_id,
                    registration: registration.as_ref().map(wire),
                })
            }
            Message::ControllerFor {
                request_id,
                origin,
                url,
            } => {
                let origin = Origin::from_page_url(origin);
                let registration = self
                    .store
                    .as_ref()
                    .and_then(|s| s.controller_for(&origin, url));
                Some(Message::WorkerRegistered {
                    request_id: *request_id,
                    registration: registration.as_ref().map(wire),
                })
            }
            Message::ActivateWorker { request_id, origin } => {
                let origin = Origin::from_page_url(origin);
                let registration = self.store.as_ref().and_then(|store| {
                    store.advance(&origin, WorkerState::Activated);
                    store.registration(&origin)
                });
                Some(Message::WorkerRegistered {
                    request_id: *request_id,
                    registration: registration.as_ref().map(wire),
                })
            }
            Message::ServiceWorkerFetchAnswer { id, outcome } => {
                if let Some(interceptor) = self.interceptor.as_ref() {
                    interceptor.deliver(*id, into_answer(outcome.clone()));
                }
                None
            }
            Message::UnregisterWorker { request_id, origin } => {
                let origin = Origin::from_page_url(origin);
                let removed = self
                    .store
                    .as_ref()
                    .is_some_and(|store| store.unregister(&origin));
                Some(Message::WorkerRemoved {
                    request_id: *request_id,
                    removed,
                })
            }
            _ => None,
        }
    }

    fn register(
        &self,
        request_id: RequestId,
        origin: &str,
        script_url: &str,
        scope: Option<&str>,
    ) -> Message {
        let origin = Origin::from_page_url(origin);
        match self.store.as_ref() {
            Some(store) => match store.register(&origin, script_url, scope) {
                Ok(registration) => Message::WorkerRegistered {
                    request_id,
                    registration: Some(wire(&registration)),
                },
                Err(error) => Message::WorkerRefused {
                    request_id,
                    kind: refusal_kind(&error).to_string(),
                    message: error.to_string(),
                },
            },
            None => Message::WorkerRefused {
                request_id,
                kind: "SecurityError".to_string(),
                message: "this browser has no service worker registry".to_string(),
            },
        }
    }

    /// The worker that controls `url` for `origin`, when one is activated.
    pub(crate) fn controller(&self, origin: &Origin, url: &str) -> Option<Registration> {
        self.store.as_ref()?.controller_for(origin, url)
    }

    /// Offer a request to the worker that controls it.
    ///
    /// `true` means a worker was asked and the network must wait for
    /// [`Self::ready`]. `false` means no worker controls the URL, or no host is
    /// installed: the network answers now. This call never waits for a worker.
    pub(crate) fn begin_fetch(
        &self,
        origin: &Origin,
        url: &str,
        request_id: RequestId,
        request: ResourceRequest,
    ) -> bool {
        let Some(registration) = self.controller(origin, url) else {
            return false;
        };
        // A worker's own script is fetched by the browser and never offered to
        // the worker (the update has `service-workers mode: none`); offering it
        // would loop the script load through the worker that is loading.
        if registration.script_url == url {
            return false;
        }
        let Some(interceptor) = self.interceptor.as_ref() else {
            return false;
        };
        let id = self.next_event.get();
        self.next_event.set(id + 1);
        let answers = interceptor.start_fetch_event(id, origin, url);
        self.pending.borrow_mut().push(PendingFetch {
            request_id,
            request,
            deadline: Instant::now() + self.deadline,
            answers,
        });
        true
    }

    /// Every controlled request that has an outcome now: the worker's answer,
    /// or `None` when the worker missed its deadline or went away.
    ///
    /// One `try_recv` per pending request: this never waits.
    pub(crate) fn ready(&self) -> Vec<(RequestId, ResourceRequest, Option<FetchAnswer>)> {
        let mut pending = self.pending.borrow_mut();
        let mut ready = Vec::new();
        let mut waiting = Vec::with_capacity(pending.len());
        let now = Instant::now();
        for mut fetch in pending.drain(..) {
            match fetch.answers.try_recv() {
                Ok(answer) => ready.push((fetch.request_id, fetch.request, Some(answer))),
                // The host dropped its sender without answering: the worker is
                // gone, so the network answers at once instead of at the
                // deadline.
                Err(TryRecvError::Disconnected) => {
                    ready.push((fetch.request_id, fetch.request, None))
                }
                Err(TryRecvError::Empty) => {
                    if now >= fetch.deadline {
                        ready.push((fetch.request_id, fetch.request, None));
                    } else {
                        waiting.push(fetch);
                    }
                }
            }
        }
        *pending = waiting;
        ready
    }

    /// How many requests are still waiting for a worker (diagnostics and tests).
    pub(crate) fn waiting(&self) -> usize {
        self.pending.borrow().len()
    }
}

/// A worker's answer as the browser holds it, from the wire form the renderer
/// sent.
fn into_answer(outcome: swiftforge_ipc::FetchOutcome) -> FetchAnswer {
    match outcome {
        swiftforge_ipc::FetchOutcome::Response {
            status,
            content_type,
            body,
        } => FetchAnswer::Response {
            status,
            content_type,
            body,
        },
        swiftforge_ipc::FetchOutcome::Fallback => FetchAnswer::Fallback,
        swiftforge_ipc::FetchOutcome::Failed(reason) => FetchAnswer::Failed(reason),
    }
}

/// The wire form of one registration, as the browser hands it to a renderer.
fn wire(registration: &Registration) -> WorkerRegistration {
    WorkerRegistration {
        script_url: registration.script_url.clone(),
        scope: registration.scope.clone(),
        state: registration.state().token().to_string(),
    }
}

/// The error name a refused registration reads as in script.
fn refusal_kind(error: &RegisterError) -> &'static str {
    match error {
        RegisterError::ScopeOutsideScriptDirectory { .. } => "TypeError",
        _ => "SecurityError",
    }
}

impl crate::Session {
    /// Answer every controlled request that has an outcome: the worker's
    /// answer, or the network after the worker declined or missed its deadline.
    ///
    /// This is called from every wait loop of the browser. It makes one
    /// `try_recv` per pending request and returns: a slow worker costs the loop
    /// a compare, never a wait (ADR 0058, D6).
    pub(crate) fn pump_service_worker_fetches(&mut self) -> Result<(), crate::SessionError> {
        for (request_id, request, answer) in self.service_workers.ready() {
            match answer {
                Some(FetchAnswer::Response {
                    status,
                    content_type,
                    body,
                }) => {
                    self.send(Message::ResourceReady {
                        request_id,
                        status,
                        content_type,
                        body,
                    })?;
                }
                Some(FetchAnswer::Failed(reason)) => {
                    self.send(Message::ResourceFailed { request_id, reason })?;
                }
                Some(FetchAnswer::Fallback) => {
                    // The worker was asked and declined: the network answers,
                    // and that is normal behaviour, not a fault.
                    self.answer_from_network(request_id, &request)?;
                }
                None => {
                    // A stalled worker must not become a stalled tab: the
                    // request goes to the network, and the console names it.
                    let seconds = self.service_workers.deadline().as_secs_f32();
                    self.console.push((
                        "warn".into(),
                        format!(
                            "ServiceWorker: no answer for {} within {seconds:.1} s; the request went to the network",
                            request.url
                        ),
                    ));
                    self.answer_from_network(request_id, &request)?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use swiftforge_ipc::{Credentials, ResourceKind};

    /// A worker host that never answers, holding its sender open, as a worker
    /// that is stuck would.
    struct Silent(RefCell<Option<std::sync::mpsc::Sender<FetchAnswer>>>);

    impl FetchInterceptor for Silent {
        fn start_fetch_event(&self, _id: u64, _origin: &Origin, _url: &str) -> Receiver<FetchAnswer> {
            let (tx, rx) = channel();
            // Keep the sender: a dropped one would read as a dead worker, not
            // as a slow one.
            *self.0.borrow_mut() = Some(tx);
            rx
        }
    }

    fn controlled() -> (Arc<ServiceWorkerStore>, Origin) {
        let store = ServiceWorkerStore::new();
        let origin = Origin::from_page_url("https://app.test/app/page.html");
        store
            .register(
                &origin,
                "https://app.test/sw.js",
                Some("https://app.test/app/"),
            )
            .expect("register");
        store.advance(&origin, WorkerState::Activated);
        (store, origin)
    }

    fn request(url: &str) -> ResourceRequest {
        ResourceRequest {
            url: url.to_string(),
            kind: ResourceKind::Other,
            credentials: Credentials::SameOrigin,
            referrer: None,
            referrer_policy: None,
        }
    }

    /// The gate is the registration, not the host: a URL outside every
    /// activated scope is never offered to a worker.
    #[test]
    fn a_url_outside_the_scope_is_not_intercepted() {
        let (store, origin) = controlled();
        let mut workers = ServiceWorkers::default();
        workers.set_store(store);
        workers.set_interceptor(Rc::new(Silent(RefCell::new(None))));
        assert!(workers.begin_fetch(
            &origin,
            "https://app.test/app/data.txt",
            1,
            request("https://app.test/app/data.txt")
        ));
        assert!(!workers.begin_fetch(
            &origin,
            "https://app.test/other/data.txt",
            2,
            request("https://app.test/other/data.txt")
        ));
        assert_eq!(workers.waiting(), 1);
    }

    /// A registration that is not activated yet controls nothing.
    #[test]
    fn an_installing_worker_controls_nothing() {
        let store = ServiceWorkerStore::new();
        let origin = Origin::from_page_url("https://app.test/app/page.html");
        store
            .register(
                &origin,
                "https://app.test/sw.js",
                Some("https://app.test/app/"),
            )
            .expect("register");
        let mut workers = ServiceWorkers::default();
        workers.set_store(store);
        workers.set_interceptor(Rc::new(Silent(RefCell::new(None))));
        assert!(!workers.begin_fetch(
            &origin,
            "https://app.test/app/data.txt",
            1,
            request("https://app.test/app/data.txt")
        ));
    }

    /// A worker that misses its deadline is a fallback, and the browser learns
    /// it without waiting: `ready` returns at once, however long the worker
    /// has been silent.
    #[test]
    fn a_worker_that_misses_its_deadline_is_a_fallback() {
        let (store, origin) = controlled();
        let mut workers = ServiceWorkers::default();
        workers.set_store(store);
        workers.set_deadline(Duration::from_millis(10));
        workers.set_interceptor(Rc::new(Silent(RefCell::new(None))));
        assert!(workers.begin_fetch(
            &origin,
            "https://app.test/app/data.txt",
            7,
            request("https://app.test/app/data.txt")
        ));

        // Before the deadline: nothing to report. `ready` only reads a flag
        // and tries a channel, so it returns without waiting for the worker.
        assert!(workers.ready().is_empty());

        std::thread::sleep(Duration::from_millis(20));
        let ready = workers.ready();
        assert_eq!(ready.len(), 1);
        assert_eq!(ready[0].0, 7);
        assert!(
            ready[0].2.is_none(),
            "a missed deadline is not an answer: the network must take the request"
        );
        assert_eq!(workers.waiting(), 0);
    }

    /// A host that drops its sender is a dead worker, and the request goes to
    /// the network at once instead of at the deadline.
    #[test]
    fn a_dead_worker_gives_the_request_back_at_once() {
        struct Dead;
        impl FetchInterceptor for Dead {
            fn start_fetch_event(&self, _id: u64, _origin: &Origin, _url: &str) -> Receiver<FetchAnswer> {
                let (_tx, rx) = channel();
                rx
            }
        }

        let (store, origin) = controlled();
        let mut workers = ServiceWorkers::default();
        workers.set_store(store);
        workers.set_interceptor(Rc::new(Dead));
        assert!(workers.begin_fetch(
            &origin,
            "https://app.test/app/data.txt",
            9,
            request("https://app.test/app/data.txt")
        ));
        let ready = workers.ready();
        assert_eq!(ready.len(), 1);
        assert_eq!(ready[0].0, 9);
        assert!(ready[0].2.is_none());
    }
}
