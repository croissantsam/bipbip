//! The worker's realm when it runs in a host process of its own (ADR 0058, D2).
//!
//! The host process owns the realm; the browser owns the host. The script comes
//! from the browser, which already fetched it, so the host needs no network to
//! start, and the realm is still sandboxed: nothing here reads a page.
//!
//! One host answers one origin's worker. It stays up after every tab that used
//! it is gone, which is the point of putting it in a process of its own.

use std::sync::{Arc, Mutex};

use crate::service_worker::runtime::{Answer, Runtime};
use crate::worker::Plain;

/// What a worker answered a fetch event with, as the host protocol carries it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// `respondWith` answered: this status, content type and body.
    Response {
        status: u16,
        content_type: String,
        body: Vec<u8>,
    },
    /// The worker did not answer: the browser uses the network.
    Fallback,
    /// `respondWith` threw: the request fails.
    Failed(String),
}

/// One worker's realm, on this thread, for a host process.
pub struct WorkerHost {
    runtime: Arc<Mutex<Option<std::rc::Rc<Runtime>>>>,
    inbox: Arc<Mutex<Vec<Plain>>>,
}

impl WorkerHost {
    /// Start the realm for `script_url` in `scope`, running `source` on its own
    /// thread. The host passes the bytes the browser fetched.
    pub fn start(
        script_url: &str,
        source: String,
        scope: &str,
        origin: &str,
        page_url: &str,
    ) -> WorkerHost {
        let inbox = Arc::new(Mutex::new(Vec::new()));
        let runtime = crate::service_worker::runtime::hosted(
            script_url, source, scope, origin, page_url, inbox.clone(),
        );
        WorkerHost {
            runtime: Arc::new(Mutex::new(Some(runtime))),
            inbox,
        }
    }

    /// Ask the worker for `url`, and wait at most the worker's deadline.
    ///
    /// `serve` runs while the answer is on its way: the realm may ask for a
    /// Cache Storage call, and the store is the browser's, so the host forwards
    /// it here and never blocks the realm on its own.
    pub fn fetch(&self, url: &str, method: &str, mut serve: impl FnMut()) -> Outcome {
        let runtime = self
            .runtime
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let Some(runtime) = runtime else {
            return Outcome::Fallback;
        };
        let Some(answers) = runtime.start_fetch(url, method) else {
            return Outcome::Fallback;
        };
        loop {
            serve();
            match answers.recv_timeout(std::time::Duration::from_millis(2)) {
                Ok(Answer::Responded(caught)) => {
                    return Outcome::Response {
                        status: caught.status,
                        content_type: caught.content_type,
                        body: caught.body,
                    }
                }
                Ok(Answer::Fallback | Answer::Timeout) => return Outcome::Fallback,
                Ok(Answer::Failed(why)) => return Outcome::Failed(why),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return Outcome::Fallback,
            }
        }
    }

    /// The console lines the worker wrote since the last read.
    pub fn take_logs(&self) -> Vec<String> {
        let runtime = self
            .runtime
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        runtime.map(|runtime| runtime.take_logs()).unwrap_or_default()
    }

    /// Whether the realm's thread is still running.
    pub fn alive(&self) -> bool {
        self.runtime
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|runtime| runtime.alive())
    }

    /// The queue a `postMessage` from the worker lands in. The host protocol
    /// drains it; the page side is `Inbox`, not this.
    pub(crate) fn inbox(&self) -> Arc<Mutex<Vec<Plain>>> {
        self.inbox.clone()
    }
}
