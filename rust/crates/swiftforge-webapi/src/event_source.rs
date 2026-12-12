//! `EventSource`: a page reads a `text/event-stream` body as the server writes
//! it.
//!
//! The SSE framing lives in [`swiftforge_net::EventStream`]. This module is the
//! binding: `new EventSource(url)` asks the host for a live body, a thread of
//! its own reads the events, and [`poll`] delivers them as `message` events on
//! the page's thread at its next task — the same shape as `WebSocket`
//! (`crate::websocket`), and for the same reason (ADR 0010): nothing from the
//! reader thread touches the DOM or the interpreter.
//!
//! The body comes from the host, never from this crate: `WebContext::
//! set_stream_opener` lends a closure that returns a reader. In-process that is
//! the transport's own [`swiftforge_net::UreqFetcher::open`]; in a renderer it
//! is a reader fed by the browser's `StreamChunk`s, so the renderer still has
//! no network of its own.
//!
//! Limits, named rather than implied: no automatic reconnection (a stream that
//! ends dispatches `error` and stays closed), the `retry` field is read and
//! ignored, and `withCredentials` has no effect because the request is the
//! host's to make.

use std::collections::VecDeque;
use std::io::{BufReader, Read};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use swiftforge_js::{Error, Function, Interpreter, Value};
use swiftforge_net::EventStream;

use crate::context::{resolve_against, WebContext, WebState};
use crate::messaging;

/// The three readiness values `EventSource.readyState` reports.
const CONNECTING: f64 = 0.0;
const OPEN: f64 = 1.0;
const CLOSED: f64 = 2.0;

/// What the reader thread reports to the page.
enum Incoming {
    /// The body answered: the page gets `open`.
    Open,
    /// One dispatched event of the stream.
    Event {
        data: String,
        event: String,
        id: String,
    },
    /// The host could not open the body, or the read failed.
    Failed(String),
    /// The server ended the stream.
    Ended,
}

/// One live event source: its queue and the object the page holds.
pub(crate) struct Binding {
    /// The URL this source reads (diagnostics: one live body per URL).
    url: String,
    inbox: Arc<Mutex<VecDeque<Incoming>>>,
    target: Value,
    /// Set once the source is closed, so the next poll drops the binding.
    done: bool,
}

impl Binding {
    /// Take everything the reader has queued.
    fn drain(&self) -> Vec<Incoming> {
        let mut queue = self.inbox.lock().expect("the event queue is not poisoned");
        std::mem::take(&mut *queue).into_iter().collect()
    }
}

impl WebContext {
    /// Install `EventSource` as a global and as a `window` property.
    pub(crate) fn install_event_source(
        &self,
        interp: &mut Interpreter,
        global: &swiftforge_js::runtime::Env,
        window: &Value,
    ) {
        let state = self.state.clone();
        let constructor = Value::Function(Rc::new(Function::Native(Box::new(
            move |_it, _this, args| {
                let raw = args.first().map(|v| v.to_string()).unwrap_or_default();
                build(&state, &raw)
            },
        ))));
        // `EventSource.CONNECTING` and its two neighbours.
        for (name, value) in [
            ("CONNECTING", CONNECTING),
            ("OPEN", OPEN),
            ("CLOSED", CLOSED),
        ] {
            let _ = interp.set_function_property(&constructor, name, Value::Number(value));
        }
        global
            .borrow_mut()
            .define("EventSource".to_string(), constructor.clone());
        if let Value::Object(o) = window {
            o.borrow_mut().set("EventSource", constructor);
        }
    }
}

/// Build one event source. The URL is checked before anything is opened; a
/// body that cannot open is not an exception but a closed source with an
/// `error` queued, as a browser reports it.
fn build(state: &Rc<WebState>, raw: &str) -> swiftforge_js::Result<Value> {
    let page = state.page_url.borrow().clone();
    // The scheme is checked on the URL as written, before it is resolved: a
    // `ws:` URL joined against an https page would read back as https.
    let scheme = raw
        .split_once(':')
        .map(|(scheme, _)| scheme.to_ascii_lowercase())
        .unwrap_or_default();
    if !scheme.is_empty() && scheme != "http" && scheme != "https" {
        return Err(Error::new(format!(
            "SyntaxError: '{raw}' is not an http: or https: URL"
        )));
    }
    let url = resolve_against(&page, raw);
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(Error::new(format!(
            "SyntaxError: '{raw}' is not an http: or https: URL"
        )));
    }
    if swiftforge_origin::is_mixed_content(&page, &url) {
        state.console.borrow_mut().push(format!(
            "Mixed content: blocked EventSource to {url} (opened by an https document)"
        ));
        return Err(Error::new(
            "SecurityError: an https document cannot open a plain http: event stream",
        ));
    }
    if let Some(policy) = state.connect_policy.borrow().clone() {
        if !policy.allows_url(&url, &page) {
            state
                .console
                .borrow_mut()
                .push(format!("CSP: EventSource blocked by connect-src ({url})"));
            return Err(Error::new(format!(
                "SecurityError: connect-src does not allow {url}"
            )));
        }
    }

    // One live source per URL in a page. A page loaded or run twice asks for
    // the same stream again; it gets the source it already has instead of a
    // second connection that would deliver every event twice.
    {
        let sources = state.event_sources.borrow();
        if let Some(live) = sources
            .iter()
            .find(|binding| binding.url == url && !binding.done && read_state(&binding.target) != CLOSED)
        {
            return Ok(live.target.clone());
        }
    }

    let target = Value::object();
    {
        let mut source = target.as_object().borrow_mut();
        source.set("url", Value::string(url.clone()));
        source.set("readyState", Value::Number(CONNECTING));
        source.set("withCredentials", Value::Bool(false));
        for handler in ["onopen", "onmessage", "onerror"] {
            source.set(handler, Value::Null);
        }
    }
    messaging::install_event_target(&target);

    let inbox = Arc::new(Mutex::new(VecDeque::new()));
    // A host that lends an opener decides where the bytes come from (a renderer
    // has no network). Without one the page reads the transport itself, as
    // `fetch` does in process.
    let reader = match state.stream_opener.borrow().clone() {
        Some(opener) => opener(&url),
        None => swiftforge_net::UreqFetcher::new()
            .open(&url)
            .ok()
            .map(|response| response.into_reader()),
    };
    match reader {
        Some(reader) => {
            let thread_inbox = inbox.clone();
            let spawned = std::thread::Builder::new()
                .name("swiftforge-eventsource".to_string())
                .spawn(move || read(reader, thread_inbox));
            if let Err(error) = spawned {
                push(&inbox, Incoming::Failed(format!(
                    "cannot start the event source thread: {error}"
                )));
            }
        }
        None => push(
            &inbox,
            Incoming::Failed(format!("no live body could be opened for {url}")),
        ),
    }

    // close(): the page stops listening. The reader thread ends at its next
    // event or at the end of the body; nothing else is delivered.
    let close_target = target.clone();
    target.as_object().borrow_mut().set(
        "close",
        Value::Function(Rc::new(Function::Native(Box::new(
            move |_it, _this, _args| {
                set_state(&close_target, CLOSED);
                Ok(Value::Undefined)
            },
        )))),
    );

    state.event_sources.borrow_mut().push(Binding {
        url,
        inbox,
        target: target.clone(),
        done: false,
    });
    Ok(target)
}

fn push(inbox: &Arc<Mutex<VecDeque<Incoming>>>, event: Incoming) {
    inbox
        .lock()
        .expect("the event queue is not poisoned")
        .push_back(event);
}

/// The reader thread: parse the events and queue them. It ends at the end of
/// the body, or on the first read error.
fn read(reader: Box<dyn Read + Send>, inbox: Arc<Mutex<VecDeque<Incoming>>>) {
    push(&inbox, Incoming::Open);
    let mut events = EventStream::new(BufReader::new(reader));
    loop {
        match events.next_event() {
            Ok(Some(event)) => push(
                &inbox,
                Incoming::Event {
                    data: event.data,
                    event: event.event,
                    id: event.id.unwrap_or_default(),
                },
            ),
            Ok(None) => {
                push(&inbox, Incoming::Ended);
                return;
            }
            Err(error) => {
                push(&inbox, Incoming::Failed(error.to_string()));
                return;
            }
        }
    }
}

/// Deliver every event the sources have queued. The page's event-loop pump
/// calls this after its timers, so an event reaches the page at the next task
/// and never from the reader's thread.
pub(crate) fn poll(interp: &mut Interpreter, state: &Rc<WebState>) -> swiftforge_js::Result<()> {
    let sources = std::mem::take(&mut *state.event_sources.borrow_mut());
    let mut alive = Vec::with_capacity(sources.len());
    for mut binding in sources {
        for event in binding.drain() {
            match event {
                Incoming::Open => {
                    set_state(&binding.target, OPEN);
                    let event =
                        messaging::message_event(&binding.target, "open", Value::Undefined, "");
                    messaging::dispatch_object(interp, &binding.target, "open", event)?;
                }
                Incoming::Event { data, event, id } => {
                    let kind = if event.is_empty() {
                        "message".to_string()
                    } else {
                        event
                    };
                    let message = messaging::message_event(
                        &binding.target,
                        &kind,
                        Value::string(data),
                        "",
                    );
                    if let Value::Object(o) = &message {
                        o.borrow_mut().set("lastEventId", Value::string(id));
                    }
                    messaging::dispatch_object(interp, &binding.target, &kind, message)?;
                }
                Incoming::Ended => {
                    binding.done = true;
                    set_state(&binding.target, CLOSED);
                    let event =
                        messaging::message_event(&binding.target, "error", Value::Undefined, "");
                    messaging::dispatch_object(interp, &binding.target, "error", event)?;
                }
                Incoming::Failed(why) => {
                    binding.done = true;
                    set_state(&binding.target, CLOSED);
                    let mut event =
                        messaging::message_event(&binding.target, "error", Value::Undefined, "");
                    if let Value::Object(o) = &event {
                        o.borrow_mut().set("message", Value::string(why));
                    }
                    messaging::dispatch_object(interp, &binding.target, "error", event)?;
                }
            }
        }
        // A `close()` in a listener is final: the source is not kept.
        if !binding.done && read_state(&binding.target) != CLOSED {
            alive.push(binding);
        }
    }
    // A listener may have created a source while this list was out: keep the
    // ones that arrived meanwhile, then the ones still open.
    let mut sources = state.event_sources.borrow_mut();
    sources.extend(alive);
    Ok(())
}

/// The `readyState` the page sees.
fn read_state(target: &Value) -> f64 {
    match target {
        Value::Object(o) => o
            .borrow()
            .get("readyState")
            .map(|v| v.to_number())
            .unwrap_or(CLOSED),
        _ => CLOSED,
    }
}

fn set_state(target: &Value, ready: f64) {
    if let Value::Object(o) = target {
        o.borrow_mut().set("readyState", Value::Number(ready));
    }
}

/// How many sources this document still holds open (diagnostics and tests).
pub(crate) fn live_sources(state: &WebState) -> usize {
    state.event_sources.borrow().len()
}

/// Whether an event is waiting for the page.
///
/// The host asks this before deciding a frame is not worth drawing: an event
/// queued by a reader thread is news the page has not seen, so the pump must
/// run — and a poll only runs while the page is being driven.
pub(crate) fn has_pending(state: &WebState) -> bool {
    state.event_sources.borrow().iter().any(|binding| {
        let queue = binding.inbox.lock().expect("the event queue is not poisoned");
        !queue.is_empty()
    })
}
