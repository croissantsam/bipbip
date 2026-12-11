//! Script `fetch` off the interpreter (ADR 0056, step 2).
//!
//! `fetch` used to run the whole request inside the native call: the
//! interpreter stood still until the network answered, so a page that fetched
//! on load froze its own script, its timers and its rendering. Here the call
//! builds the request, hands it to a transport the host installed as
//! `Send + Sync`, and returns a pending promise at once. The worker pushes its
//! answer into a queue the page's thread drains at a task boundary —
//! [`poll`], called from the event loop's pump — which is the only place a
//! promise is settled.
//!
//! A host that installs no dispatch keeps the old blocking call: a transport
//! that cannot leave the thread (a test's `Rc` mock, the renderer's pipe
//! reader) is not made to look parallel.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use swiftforge_js::{Interpreter, Value};

use crate::context::WebState;

/// A request a worker can run: the host's transport, shared by the page's
/// threads. It is `Sync` because several fetches may be in flight at once.
pub type Dispatch = std::sync::Arc<
    dyn Fn(
            &swiftforge_net::FetchRequest,
        ) -> Result<swiftforge_net::Response, swiftforge_net::FetchError>
        + Send
        + Sync,
>;

/// What a worker answered, in plain data: nothing here holds a JS value.
pub(crate) struct Answer {
    pub status: u16,
    pub text: String,
    pub ok: bool,
    pub blocked: bool,
    /// A console line the answer produced (a CORS refusal), pushed on the
    /// page's thread.
    pub console: Option<String>,
}

/// A fetch the page is waiting for: its promise, and the URL the page asked
/// for, which the response object reports.
pub(crate) struct Pending {
    pub promise: Value,
    pub url: String,
}

/// The response object a settled `fetch` resolves with.
///
/// `text()` and `json()` are thenable because the body is already here: the
/// fetch is resolved only once its bytes are in, so neither can be pending.
pub(crate) fn response_object(url: &str, status: u16, ok: bool, text: &str) -> Value {
    let response = Value::object();
    {
        let mut object = response.as_object().borrow_mut();
        object.set("ok", Value::Bool(ok));
        object.set("status", Value::Number(status as f64));
        object.set("url", Value::string(url.to_string()));
        for method in ["text", "json"] {
            let body = text.to_string();
            object.set(
                method,
                Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                    move |interp, _t, _a| {
                        let promise = interp.new_promise();
                        interp.resolve_promise(promise.clone(), Value::string(body.clone()))?;
                        Ok(Value::Promise(promise))
                    },
                )))),
            );
        }
    }
    response
}

/// Settle every fetch whose answer has arrived, then run the callbacks they
/// resume.
///
/// Called from the event loop's pump, on the page's thread: a promise is never
/// settled from a worker, so a page sees answers in task order, exactly like
/// a timer.
pub(crate) fn poll(interp: &mut Interpreter, state: &Rc<WebState>) -> swiftforge_js::Result<()> {
    // Whatever the flag said is now stale: the answers below are the ones this
    // poll sees, and the next wait must block again if nothing is left.
    state.fetch_signal.clear();
    let answers: Vec<(u64, Answer)> = match state.fetch_done.lock() {
        Ok(mut queue) => std::mem::take(&mut *queue),
        // A worker that panicked must not take the page down with it: the
        // answers already queued are still delivered.
        Err(poisoned) => std::mem::take(&mut *poisoned.into_inner()),
    };
    if answers.is_empty() {
        return Ok(());
    }
    for (id, answer) in answers {
        let Some(pending) = state.pending_fetches.borrow_mut().remove(&id) else {
            continue;
        };
        if let Some(line) = answer.console {
            state.console.borrow_mut().push(line);
        }
        let Value::Promise(promise) = pending.promise else {
            continue;
        };
        if answer.blocked {
            let reason = Value::string("TypeError: Failed to fetch");
            interp.reject_promise(promise, reason)?;
        } else {
            let response = response_object(&pending.url, answer.status, answer.ok, &answer.text);
            interp.resolve_promise(promise, response)?;
        }
    }
    interp.drain_microtasks()
}

/// Wakes the page's thread when a fetch worker has an answer.
///
/// The blocking `await` loop used to poll every millisecond. It now sleeps on
/// this condition variable: a worker signals after it pushes, so the loop
/// wakes when there is something to settle, not on a timer.
#[derive(Default)]
pub(crate) struct FetchSignal {
    ready: Mutex<bool>,
    condvar: Condvar,
}

impl FetchSignal {
    /// A worker queued an answer.
    pub(crate) fn notify(&self) {
        *self.ready.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = true;
        self.condvar.notify_all();
    }

    /// The answers were taken: the next wait blocks.
    pub(crate) fn clear(&self) {
        *self.ready.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = false;
    }

    /// Block until a worker has an answer, or `timeout` passes.
    ///
    /// The timeout is a safety net only: it covers a worker that dies without
    /// signalling, and it is what lets the caller re-check its own deadline.
    pub(crate) fn wait(&self, timeout: Duration) {
        let mut ready = self.ready.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if !*ready {
            let (guard, _) = self
                .condvar
                .wait_timeout(ready, timeout)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            ready = guard;
        }
        *ready = false;
    }
}

/// The queue a worker pushes into, shared with the page.
pub(crate) type DoneQueue = std::sync::Arc<std::sync::Mutex<Vec<(u64, Answer)>>>;

/// A queue with nothing in it.
pub(crate) fn done_queue() -> DoneQueue {
    std::sync::Arc::new(std::sync::Mutex::new(Vec::new()))
}

/// The map of promises a page is waiting on.
pub(crate) type PendingMap = RefCell<std::collections::HashMap<u64, Pending>>;
