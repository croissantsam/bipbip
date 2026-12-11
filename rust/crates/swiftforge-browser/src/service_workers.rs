//! The browser's service worker registrations, and what a controlled request
//! does (ADR 0058, D5 and D6).
//!
//! The registry belongs to this process: a registration outlives the tab that
//! made it, and only this side may say that a request is answered by a worker.
//! This module also holds the broker's half of D6: a request whose URL is inside
//! an activated registration's scope is offered to the worker that controls it,
//! before the network is asked.
//!
//! What is not here yet: the worker host itself (D2). A browser with no
//! interceptor installed sends every request to the network, which is what a
//! browser does when no worker answers.

use std::rc::Rc;
use std::sync::Arc;

use swiftforge_ipc::{Message, RequestId, WorkerRegistration};
use swiftforge_origin::service_worker::{RegisterError, Registration};
use swiftforge_origin::Origin;

pub use swiftforge_origin::service_worker::ServiceWorkerStore;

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
    /// `respondWith` threw, or the worker missed its deadline: the request
    /// fails, and the page reads its own error.
    Failed(String),
}

/// The worker that answers a controlled request.
///
/// The worker host of ADR 0058 D2 implements this over its pipe. A browser with
/// none installed never intercepts, so a registration that cannot answer
/// changes nothing about the network.
pub trait FetchInterceptor {
    /// Run a `fetch` event for `url` in the worker that controls it.
    fn fetch_event(&self, origin: &Origin, url: &str) -> FetchAnswer;
}

/// The registrations this browser owns, and the worker host that answers for
/// them.
#[derive(Default)]
pub(crate) struct ServiceWorkers {
    store: Option<Arc<ServiceWorkerStore>>,
    interceptor: Option<Rc<dyn FetchInterceptor>>,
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
                let registration = self.store.as_ref().and_then(|s| s.controller_for(&origin, url));
                Some(Message::WorkerRegistered {
                    request_id: *request_id,
                    registration: registration.as_ref().map(wire),
                })
            }
            Message::ActivateWorker { request_id, origin } => {
                let origin = Origin::from_page_url(origin);
                let registration = self.store.as_ref().and_then(|store| {
                    store.advance(&origin, swiftforge_origin::service_worker::WorkerState::Activated);
                    store.registration(&origin)
                });
                Some(Message::WorkerRegistered {
                    request_id: *request_id,
                    registration: registration.as_ref().map(wire),
                })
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

    /// What a controlled request answers.
    ///
    /// `None` means no worker controls the URL (or no host is installed): the
    /// network answers. `Some(Fallback)` means a worker controls it but declined,
    /// which also sends the request to the network.
    pub(crate) fn intercept(&self, origin: &Origin, url: &str) -> Option<FetchAnswer> {
        self.controller(origin, url)?;
        let interceptor = self.interceptor.as_ref()?;
        Some(interceptor.fetch_event(origin, url))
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

#[cfg(test)]
mod tests {
    use super::*;

    struct Answers(FetchAnswer);

    impl FetchInterceptor for Answers {
        fn fetch_event(&self, _origin: &Origin, _url: &str) -> FetchAnswer {
            self.0.clone()
        }
    }

    /// The gate is the registration, not the host: a URL outside every
    /// activated scope is never offered to a worker.
    #[test]
    fn a_url_outside_the_scope_is_not_intercepted() {
        let store = ServiceWorkerStore::new();
        let origin = Origin::from_page_url("https://app.test/app/page.html");
        store
            .register(&origin, "https://app.test/sw.js", Some("https://app.test/app/"))
            .expect("register");
        store.advance(&origin, swiftforge_origin::service_worker::WorkerState::Activated);

        let mut workers = ServiceWorkers::default();
        workers.set_store(store);
        workers.set_interceptor(Rc::new(Answers(FetchAnswer::Fallback)));
        assert!(workers
            .intercept(&origin, "https://app.test/app/data.txt")
            .is_some());
        assert!(workers
            .intercept(&origin, "https://app.test/other/data.txt")
            .is_none());
    }

    /// A registration that is not activated yet controls nothing.
    #[test]
    fn an_installing_worker_controls_nothing() {
        let store = ServiceWorkerStore::new();
        let origin = Origin::from_page_url("https://app.test/app/page.html");
        store
            .register(&origin, "https://app.test/sw.js", Some("https://app.test/app/"))
            .expect("register");

        let mut workers = ServiceWorkers::default();
        workers.set_store(store);
        workers.set_interceptor(Rc::new(Answers(FetchAnswer::Fallback)));
        assert!(workers
            .intercept(&origin, "https://app.test/app/data.txt")
            .is_none());
    }
}
