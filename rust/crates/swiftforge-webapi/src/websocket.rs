//! `WebSocket`: a socket a page holds open, and the thread that reads it.
//!
//! The protocol lives in [`swiftforge_net::websocket`]. This module is the
//! binding: it turns a URL into a connection, `send()` into a frame, and an
//! incoming message into a `MessageEvent` the page's own listeners receive.
//!
//! Threading, stated plainly (ADR 0010): a thread of the socket's own dials, does
//! the handshake, waits on the socket and sends what the page queued. Nothing
//! from that thread touches the DOM or the interpreter: it pushes plain messages
//! onto a queue, and [`poll`] (called from the page's event-loop pump) delivers
//! them on the page's thread. The constructor only validates the URL and starts
//! the thread, so `new WebSocket` returns at once and the page keeps running
//! while the server answers; `a_blocked_handshake_does_not_block_the_page`
//! pins that.
//!
//! Limits, named rather than implied: `send()` carries text (`Blob`,
//! `ArrayBuffer` and `ArrayBufferView` are not accepted yet), no subprotocol is
//! negotiated beyond what the page passes, and no proxy or auto-reconnect is
//! attempted.

use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use swiftforge_js::{Error, Function, Interpreter, Value};
use swiftforge_net::{Message, Options, WebSocket};

use crate::context::{resolve_against, WebContext, WebState};
use crate::messaging;

/// How long the reader waits before it checks for a command from the page. It
/// bounds how late a `send()` leaves, not how long the page blocks.
const READ_SLICE: Duration = Duration::from_millis(25);

/// What the reader thread reports to the page.
enum Incoming {
    /// Connected: carries the subprotocol the server selected, if any.
    Open(String),
    Text(String),
    Binary(Vec<u8>),
    Closed(u16, String),
    Failed(String),
}

/// What the page asks the reader to do. The socket belongs to the thread, so
/// every write crosses this channel.
enum Outgoing {
    Text(String),
    Binary(Vec<u8>),
    Close(u16, String),
}

/// One live socket: its queue, the channel to its thread, and the object the
/// page holds.
pub(crate) struct Binding {
    inbox: Arc<Mutex<VecDeque<Incoming>>>,
    outbox: Sender<Outgoing>,
    target: Value,
    /// Set once the socket is closed, so the next poll drops the binding.
    done: bool,
}

impl Binding {
    /// Take everything the reader has queued.
    fn drain(&self) -> Vec<Incoming> {
        let mut queue = self.inbox.lock().expect("the socket queue is not poisoned");
        std::mem::take(&mut *queue).into_iter().collect()
    }
}

/// The four readiness values `WebSocket.readyState` reports.
const CONNECTING: f64 = 0.0;
const OPEN: f64 = 1.0;
const CLOSING: f64 = 2.0;
const CLOSED: f64 = 3.0;

impl WebContext {
    /// Install `WebSocket` as a global and as a `window` property.
    pub(crate) fn install_websocket(
        &self,
        interp: &mut Interpreter,
        global: &swiftforge_js::runtime::Env,
        window: &Value,
    ) {
        let state = self.state.clone();
        let constructor = Value::Function(Rc::new(Function::Native(Box::new(
            move |_it, _this, args| {
                let raw = args.first().map(|v| v.to_string()).unwrap_or_default();
                build(&state, &raw, args.get(1).cloned())
            },
        ))));
        // `WebSocket.OPEN` and its three neighbours, read before any socket
        // exists.
        install_constants(interp, &constructor);
        global
            .borrow_mut()
            .define("WebSocket".to_string(), constructor.clone());
        if let Value::Object(o) = window {
            o.borrow_mut().set("WebSocket", constructor);
        }
    }
}

/// Build one socket object. The connect happens here, before the object is
/// returned: `new WebSocket(url)` answers a socket that is already open (or
/// already failed, in which case `error` and `close` are queued).
fn build(
    state: &Rc<WebState>,
    raw: &str,
    protocols: Option<Value>,
) -> swiftforge_js::Result<Value> {
    let page = state.page_url.borrow().clone();
    let url = resolve_against(&page, raw);
    let lowered = url.to_ascii_lowercase();
    if !(lowered.starts_with("ws://") || lowered.starts_with("wss://")) {
        return Err(Error::new(format!(
            "SyntaxError: '{raw}' is not a ws: or wss: URL"
        )));
    }
    if swiftforge_origin::is_mixed_content(&page, &url) {
        state.console.borrow_mut().push(format!(
            "Mixed content: blocked WebSocket to {url} (opened by an https document)"
        ));
        return Err(Error::new(
            "SecurityError: an https document cannot open a plain ws: socket",
        ));
    }
    if let Some(policy) = state.connect_policy.borrow().clone() {
        if !policy.allows_url(&url, &page) {
            state
                .console
                .borrow_mut()
                .push(format!("CSP: WebSocket blocked by connect-src ({url})"));
            return Err(Error::new(format!(
                "SecurityError: connect-src does not allow {url}"
            )));
        }
    }

    let offered = subprotocols(protocols);
    let origin = state
        .document_origin
        .borrow()
        .as_ref()
        .map(|o| o.key())
        .filter(|key| key != "null");
    let options = Options {
        origin,
        subprotocols: offered,
        ..Options::default()
    };

    let target = Value::object();
    {
        let mut socket = target.as_object().borrow_mut();
        socket.set("url", Value::string(url.clone()));
        socket.set("readyState", Value::Number(CLOSING));
        socket.set("binaryType", Value::string("blob"));
        socket.set("bufferedAmount", Value::Number(0.0));
        socket.set("extensions", Value::string(""));
        socket.set("protocol", Value::string(""));
        for handler in ["onopen", "onmessage", "onerror", "onclose"] {
            socket.set(handler, Value::Null);
        }
    }
    messaging::install_event_target(&target);

    let inbox = Arc::new(Mutex::new(VecDeque::new()));
    let (outbox, commands) = channel();
    // The connect and the handshake happen on the socket's own thread: the
    // constructor returns while the server is still answering.
    let thread_url = url.clone();
    let thread_inbox = inbox.clone();
    std::thread::Builder::new()
        .name("swiftforge-websocket".to_string())
        .spawn(move || {
            match WebSocket::connect_with(&thread_url, &options) {
                Ok(socket) => {
                    let protocol = socket.subprotocol().unwrap_or("").to_string();
                    thread_inbox
                        .lock()
                        .expect("the socket queue is not poisoned")
                        .push_back(Incoming::Open(protocol));
                    read(socket, commands, thread_inbox);
                }
                Err(error) => thread_inbox
                    .lock()
                    .expect("the socket queue is not poisoned")
                    .push_back(Incoming::Failed(error.to_string())),
            }
        })
        .map_err(|e| Error::new(format!("Error: cannot start the socket thread: {e}")))?;

    {
        let mut socket = target.as_object().borrow_mut();
        socket.set("readyState", Value::Number(CONNECTING));
    }

    // send(data): text only, for now.
    let send_target = target.clone();
    let send_outbox = outbox.clone();
    target.as_object().borrow_mut().set(
        "send",
        Value::Function(Rc::new(Function::Native(Box::new(
            move |_it, _this, args| {
                // A send while CONNECTING is queued, as a browser queues it:
                // the thread sends it once the handshake has answered.
                let ready = ready_state(&send_target);
                if ready != CONNECTING && ready != OPEN {
                    return Err(Error::new(
                        "InvalidStateError: the socket is not open",
                    ));
                }
                let data = args.first().cloned().unwrap_or(Value::Undefined);
                let command = match &data {
                    Value::String(text) => Outgoing::Text(text.to_string()),
                    Value::Number(_) | Value::Bool(_) => Outgoing::Text(data.to_string()),
                    _ => {
                        return Err(Error::new(
                            "TypeError: send() carries text in this engine (Blob and ArrayBuffer are not accepted)",
                        ))
                    }
                };
                let _ = send_outbox.send(command);
                Ok(Value::Undefined)
            },
        )))),
    );

    // close(code, reason): asks the reader thread to send a close frame.
    let close_target = target.clone();
    let close_outbox = outbox.clone();
    target.as_object().borrow_mut().set(
        "close",
        Value::Function(Rc::new(Function::Native(Box::new(
            move |_it, _this, args| {
                let code = args
                    .first()
                    .map(|v| v.to_number() as u16)
                    .filter(|c| *c >= 1000 && *c < 5000)
                    .unwrap_or(1000);
                let reason = args.get(1).map(|v| v.to_string()).unwrap_or_default();
                if let Value::Object(o) = &close_target {
                    o.borrow_mut().set("readyState", Value::Number(CLOSING));
                }
                let _ = close_outbox.send(Outgoing::Close(code, reason));
                Ok(Value::Undefined)
            },
        )))),
    );

    state.sockets.borrow_mut().push(Binding {
        inbox,
        outbox,
        target: target.clone(),
        done: false,
    });
    Ok(target)
}

/// The `readyState` the page sees.
fn ready_state(target: &Value) -> f64 {
    match target {
        Value::Object(o) => o
            .borrow()
            .get("readyState")
            .map(|v| v.to_number())
            .unwrap_or(CLOSED),
        _ => CLOSED,
    }
}

/// The subprotocols the page offered: one name, or an array of names.
fn subprotocols(value: Option<Value>) -> Vec<String> {
    match value {
        Some(Value::String(name)) => vec![name.to_string()],
        Some(Value::Object(o)) => {
            let length = o
                .borrow()
                .get("length")
                .map(|v| v.to_number() as usize)
                .unwrap_or(0);
            (0..length)
                .filter_map(|i| o.borrow().get(&i.to_string()).map(|v| v.to_string()))
                .collect()
        }
        _ => Vec::new(),
    }
}

/// The reader thread: wait on the socket, answer what the page sent, and queue
/// what arrived. It ends when the socket closes, fails, or the page is gone.
fn read(
    mut socket: WebSocket,
    commands: Receiver<Outgoing>,
    inbox: Arc<Mutex<VecDeque<Incoming>>>,
) {
    let _ = socket.set_read_timeout(Some(READ_SLICE));
    let push = |event: Incoming| {
        inbox
            .lock()
            .expect("the socket queue is not poisoned")
            .push_back(event);
    };
    loop {
        let mut closing = false;
        loop {
            match commands.try_recv() {
                Ok(Outgoing::Text(text)) => {
                    if let Err(error) = socket.send_text(&text) {
                        push(Incoming::Failed(error.to_string()));
                        return;
                    }
                }
                Ok(Outgoing::Binary(bytes)) => {
                    if let Err(error) = socket.send_binary(&bytes) {
                        push(Incoming::Failed(error.to_string()));
                        return;
                    }
                }
                Ok(Outgoing::Close(code, reason)) => {
                    let _ = socket.close(code, &reason);
                    closing = true;
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    closing = true;
                    break;
                }
            }
        }
        if closing {
            push(Incoming::Closed(1000, String::new()));
            return;
        }
        match socket.recv() {
            Ok(Message::Text(text)) => push(Incoming::Text(text)),
            Ok(Message::Binary(bytes)) => push(Incoming::Binary(bytes)),
            Ok(Message::Pong(_)) => {}
            Ok(Message::Close { code, reason }) => {
                push(Incoming::Closed(code, reason));
                return;
            }
            Err(swiftforge_net::FetchError::Timeout) => continue,
            Err(error) => {
                push(Incoming::Failed(error.to_string()));
                return;
            }
        }
    }
}

/// Deliver every message the sockets have queued. The page's event-loop pump
/// calls this after its timers, so a message reaches the page at the next task
/// and never from the reader's thread.
pub(crate) fn poll(interp: &mut Interpreter, state: &Rc<WebState>) -> swiftforge_js::Result<()> {
    let sockets = std::mem::take(&mut *state.sockets.borrow_mut());
    let mut alive = Vec::with_capacity(sockets.len());
    for mut binding in sockets {
        for event in binding.drain() {
            match event {
                Incoming::Open(protocol) => {
                    if let Value::Object(o) = &binding.target {
                        let mut socket = o.borrow_mut();
                        socket.set("readyState", Value::Number(OPEN));
                        socket.set("protocol", Value::string(protocol));
                    }
                    let event = messaging::message_event(&binding.target, "open", Value::Undefined, "");
                    messaging::dispatch_object(interp, &binding.target, "open", event)?;
                }
                Incoming::Text(text) => {
                    let event = messaging::message_event(
                        &binding.target,
                        "message",
                        Value::string(text),
                        "",
                    );
                    messaging::dispatch_object(interp, &binding.target, "message", event)?;
                }
                Incoming::Binary(bytes) => {
                    // No `Blob` yet: the bytes arrive as a string of their
                    // characters, and the resource type says so.
                    let text = String::from_utf8_lossy(&bytes).into_owned();
                    let event = messaging::message_event(
                        &binding.target,
                        "message",
                        Value::string(text),
                        "",
                    );
                    messaging::dispatch_object(interp, &binding.target, "message", event)?;
                }
                Incoming::Closed(code, reason) => {
                    binding.done = true;
                    set_state(&binding.target, CLOSED);
                    let mut event = messaging::message_event(&binding.target, "close", Value::Undefined, "");
                    if let Value::Object(o) = &event {
                        let mut e = o.borrow_mut();
                        e.set("code", Value::Number(code as f64));
                        e.set("reason", Value::string(reason));
                        e.set("wasClean", Value::Bool(code == 1000));
                    }
                    messaging::dispatch_object(interp, &binding.target, "close", event)?;
                }
                Incoming::Failed(why) => {
                    binding.done = true;
                    set_state(&binding.target, CLOSED);
                    let mut event = messaging::message_event(&binding.target, "error", Value::Undefined, "");
                    if let Value::Object(o) = &event {
                        o.borrow_mut().set("message", Value::string(why.clone()));
                    }
                    messaging::dispatch_object(interp, &binding.target, "error", event)?;
                    let mut close = messaging::message_event(&binding.target, "close", Value::Undefined, "");
                    if let Value::Object(o) = &close {
                        let mut e = o.borrow_mut();
                        e.set("code", Value::Number(1006.0));
                        e.set("reason", Value::string(why));
                        e.set("wasClean", Value::Bool(false));
                    }
                    messaging::dispatch_object(interp, &binding.target, "close", close)?;
                }
            }
        }
        if !binding.done {
            alive.push(binding);
        }
    }
    // A listener may have created a socket while this list was out: keep the
    // sockets that arrived in the meantime, then the ones still open.
    let mut sockets = state.sockets.borrow_mut();
    sockets.extend(alive);
    Ok(())
}

fn set_state(target: &Value, ready: f64) {
    if let Value::Object(o) = target {
        o.borrow_mut().set("readyState", Value::Number(ready));
    }
}

/// The `WebSocket` statics, installed by the interpreter-aware caller.
pub(crate) fn install_constants(it: &mut Interpreter, constructor: &Value) {
    for (name, value) in [
        ("CONNECTING", CONNECTING),
        ("OPEN", OPEN),
        ("CLOSING", CLOSING),
        ("CLOSED", CLOSED),
    ] {
        let _ = it.set_function_property(constructor, name, Value::Number(value));
    }
}

/// A bound the module keeps for tests and diagnostics: how many sockets this
/// document still holds open.
pub(crate) fn live_sockets(state: &WebState) -> usize {
    state.sockets.borrow().len()
}
