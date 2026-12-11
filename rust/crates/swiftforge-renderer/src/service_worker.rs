//! The page's service worker registry, answered by the browser process.
//!
//! The renderer owns no registry (ADR 0058, D5). `register()` becomes a message
//! to the browser, and the answer settles the page's call, so a registration
//! outlives this document. A renderer with no link installs nothing, and the
//! page's registration is refused: a copy kept here would die with the tab.

use std::cell::Cell;

use swiftforge_ipc::{FetchOutcome, Message, RequestId, WorkerRegistration};
use swiftforge_origin::service_worker::WorkerState;
use swiftforge_origin::Origin;
use swiftforge_page::service_worker::{ServiceWorkerHost, WorkerRecord};

use crate::link::Link;

/// Tell the page layer that this browser hosts workers itself, so this process
/// must not start a realm (ADR 0058, D2).
pub fn set_hosted(hosted: bool) {
    swiftforge_page::service_worker::set_hosted(hosted);
}

/// The answer to one `ServiceWorkerFetch`, ready to send back to the browser.
///
/// Only a realm already running here can answer: a worker that never started
/// answers `Fallback`, and the browser uses the network. `controlled_fetch`
/// carries the engine's own view of whether a registration covers the URL.
/// Every loop that can see a fetch event builds its answer here (ADR 0058, D6).
pub(crate) fn answer_fetch(id: u64, url: &str, method: &str) -> Message {
    let outcome = match swiftforge_page::service_worker::controlled_fetch(url, method) {
        Some(Ok((status, content_type, body))) => FetchOutcome::Response {
            status,
            content_type,
            body,
        },
        Some(Err(reason)) => FetchOutcome::Failed(reason),
        None => FetchOutcome::Fallback,
    };
    Message::ServiceWorkerFetchAnswer { id, outcome }
}

/// A request this page makes of the browser's registry.
enum Ask {
    Register {
        script_url: String,
        scope: Option<String>,
    },
    Get,
    ControllerFor(String),
    Activate,
    Unregister,
}

/// The host a renderer page gets: every question is a round-trip.
pub(crate) struct LinkServiceWorkers {
    link: Link,
    /// The document this host serves. One process hosts several tabs, so an
    /// unscoped request would reach the browser as the first tab's.
    target: u64,
    /// The document's origin, as the page's own load named it.
    origin: String,
    next_request: Cell<RequestId>,
}

impl LinkServiceWorkers {
    pub(crate) fn new(link: Link, target: u64, origin: String) -> Self {
        LinkServiceWorkers {
            link,
            target,
            origin,
            // The fetch path owns 1_000_000 and up; stay out of its way.
            next_request: Cell::new(2_000_000),
        }
    }

    /// Send one question and read the answer. Messages for another tab, or for
    /// the main loop, are deferred, not dropped: the page is inside this call.
    fn ask(&self, ask: Ask) -> Result<Message, String> {
        let request_id = self.next_request.get();
        self.next_request.set(request_id + 1);
        let origin = self.origin.clone();
        let inner = match ask {
            Ask::Register { script_url, scope } => Message::RegisterWorker {
                request_id,
                origin,
                script_url,
                scope,
            },
            Ask::Get => Message::GetRegistration { request_id, origin },
            Ask::ControllerFor(url) => Message::ControllerFor {
                request_id,
                origin,
                url,
            },
            Ask::Activate => Message::ActivateWorker { request_id, origin },
            Ask::Unregister => Message::UnregisterWorker { request_id, origin },
        };
        let request = if self.target == 0 {
            inner
        } else {
            Message::FromTarget {
                target: self.target,
                inner: Box::new(inner),
            }
        };
        self.link.send(&request).map_err(|e| e.to_string())?;
        loop {
            let Some(mut msg) = self.link.next_raw().map_err(|e| e.to_string())? else {
                return Err("the browser closed the pipe while it answered a worker request".into());
            };
            if let Message::ToTarget { target, inner } = msg {
                if target != self.target {
                    self.link.defer(Message::ToTarget { target, inner });
                    continue;
                }
                msg = *inner;
            }
            let answered = match &msg {
                Message::WorkerRegistered { request_id: id, .. }
                | Message::WorkerRefused { request_id: id, .. }
                | Message::WorkerRemoved { request_id: id, .. } => *id == request_id,
                _ => false,
            };
            if answered {
                return Ok(msg);
            }
            self.link.defer(msg);
        }
    }

    /// The answer as a record, refusing anything else.
    fn answered(&self, answer: Message) -> Result<Option<WorkerRecord>, String> {
        match answer {
            Message::WorkerRegistered { registration, .. } => Ok(registration.map(record)),
            Message::WorkerRefused { kind, message, .. } => Err(format!("{kind}: {message}")),
            other => Err(format!(
                "unexpected answer to a worker request: {}",
                other.name()
            )),
        }
    }
}

/// The wire form of a registration, as a page record.
fn record(registration: WorkerRegistration) -> WorkerRecord {
    WorkerRecord {
        state: WorkerState::from_token(&registration.state).unwrap_or(WorkerState::Redundant),
        script_url: registration.script_url,
        scope: registration.scope,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A writer that refuses every byte, standing in for a browser that is gone.
    struct Broken;

    impl std::io::Write for Broken {
        fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "gone"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// A dead pipe is a host that cannot answer, never an empty registry: the
    /// page must not read "no controller" when the browser never replied.
    #[test]
    fn a_dead_pipe_is_not_an_empty_registry() {
        let host = LinkServiceWorkers::new(
            Link::new(std::io::empty(), Broken),
            0,
            "https://app.test".to_string(),
        );
        let origin = Origin::from_page_url("https://app.test/");
        assert!(
            host.controller_for(&origin, "https://app.test/app/").is_err(),
            "a dead pipe must not read as `no controller`"
        );
        assert!(
            host.registration(&origin).is_err(),
            "a dead pipe must not read as `no registration`"
        );
        assert!(host.activate(&origin).is_err());
        assert!(host.unregister(&origin).is_err());
    }
}

impl ServiceWorkerHost for LinkServiceWorkers {
    fn register(
        &self,
        _origin: &Origin,
        script_url: &str,
        scope: Option<&str>,
    ) -> Result<WorkerRecord, String> {
        let answer = self.ask(Ask::Register {
            script_url: script_url.to_string(),
            scope: scope.map(str::to_string),
        })?;
        match self.answered(answer)? {
            Some(record) => Ok(record),
            None => Err("SecurityError: the browser registered no worker".to_string()),
        }
    }

    fn registration(&self, _origin: &Origin) -> Result<Option<WorkerRecord>, String> {
        self.answered(self.ask(Ask::Get)?)
    }

    fn controller_for(
        &self,
        _origin: &Origin,
        request_url: &str,
    ) -> Result<Option<WorkerRecord>, String> {
        self.answered(self.ask(Ask::ControllerFor(request_url.to_string()))?)
    }

    fn activate(&self, _origin: &Origin) -> Result<bool, String> {
        Ok(self.answered(self.ask(Ask::Activate)?)?.is_some())
    }

    fn unregister(&self, _origin: &Origin) -> Result<bool, String> {
        match self.ask(Ask::Unregister)? {
            Message::WorkerRemoved { removed, .. } => Ok(removed),
            other => Err(format!(
                "unexpected answer to a worker request: {}",
                other.name()
            )),
        }
    }
}
