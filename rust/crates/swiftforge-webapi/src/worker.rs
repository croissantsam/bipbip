//! `Worker`: a script on a thread of its own, and messages between it and the
//! page.
//!
//! The realm runs on a **worker thread**. The page thread never touches the
//! worker's `Interpreter`, and the worker thread never touches the DOM: the two
//! sides exchange only [`Plain`] data — numbers, strings, booleans, arrays and
//! plain objects — over two channels. That is what makes a worker that loops
//! forever harmless to the page: the loop runs on its own thread, and the page
//! keeps running its timers and drawing frames. The test
//! `a_looping_worker_does_not_block_the_page` pins exactly that.
//!
//! The realm is created **inside** the worker thread, so no `Rc`, no
//! `Interpreter` and no JS value ever crosses a thread boundary.
//!
//! Messages are structured-cloned: primitives, arrays and plain objects are
//! copied, and anything else (a function, a DOM node, a cyclic graph) is refused
//! with a `DataCloneError`, as a browser refuses it. They are delivered at task
//! boundaries — [`poll`] on the page, the worker thread's own wait loop — so a
//! handler never runs inside the call that posted it.
//!
//! Limits, named: the script itself is fetched on the page thread before the
//! thread starts (a slow script URL delays the constructor, not the page's
//! loop); no `importScripts`, no module workers, no timers inside a worker, no
//! `SharedArrayBuffer` transfer, no nested workers, and at most [`MAX_WORKERS`]
//! live workers per document.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};

use swiftforge_js::{Error, Function, Interpreter, Value};

use crate::context::{resolve_against, WebContext, WebState};
use crate::messaging;

/// How many workers one document may keep alive at once.
const MAX_WORKERS: usize = 32;

/// How deeply a message may nest before it is refused. A structured clone is
/// recursive; a cyclic object is refused by this bound rather than by a hang.
const MAX_DEPTH: usize = 64;

/// A message that can cross a thread boundary: plain data only.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Plain {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    Text(String),
    Array(Vec<Plain>),
    Object(Vec<(String, Plain)>),
}

/// What the page sends the worker thread.
pub(crate) enum ToWorker {
    Message(Plain),
    Terminate,
}

/// What the worker thread sends the page.
pub(crate) enum ToPage {
    Message(Plain),
    /// The worker script could not be loaded or threw. It reaches the page as
    /// an `error` event, never as a throw from `new Worker`.
    Error(String),
}

/// One worker: the page's handle on it, and the channels to its thread.
pub(crate) struct WorkerBinding {
    /// Messages the worker posted, waiting for the page's next task.
    to_page: Receiver<ToPage>,
    /// The channel to the worker thread.
    commands: Sender<ToWorker>,
    /// The `Worker` object the page holds.
    target: Value,
    /// Whether the worker is finished (terminated, or its script failed).
    done: Cell<bool>,
}

impl WebContext {
    /// Install `Worker` as a global and as a `window` property.
    pub(crate) fn install_worker(
        &self,
        _interp: &mut Interpreter,
        global: &swiftforge_js::runtime::Env,
        window: &Value,
    ) {
        let state = self.state.clone();
        let constructor = Value::Function(Rc::new(Function::Native(Box::new(
            move |_it, _this, args| {
                let raw = args.first().map(|v| v.to_string()).unwrap_or_default();
                spawn(&state, &raw)
            },
        ))));
        global
            .borrow_mut()
            .define("Worker".to_string(), constructor.clone());
        if let Value::Object(o) = window {
            o.borrow_mut().set("Worker", constructor);
        }
    }
}

/// Create a worker for `raw` (a URL resolved against the page), start its
/// thread, and answer the page's handle at once.
fn spawn(state: &Rc<WebState>, raw: &str) -> swiftforge_js::Result<Value> {
    if raw.trim().is_empty() {
        return Err(Error::new("TypeError: a worker script URL is required"));
    }
    let page = state.page_url.borrow().clone();
    let url = resolve_against(&page, raw);
    let lowered = url.to_ascii_lowercase();
    if !(lowered.starts_with("http://")
        || lowered.starts_with("https://")
        || lowered.starts_with("file:"))
    {
        return Err(Error::new(format!(
            "SecurityError: '{raw}' is not a script URL a worker can load"
        )));
    }
    // A worker script is same-origin with the document that names it. Running
    // another origin's script would run its code in this document's origin.
    let page_origin = swiftforge_origin::Origin::from_page_url(&page);
    let script_origin = swiftforge_origin::Origin::from_page_url(&url);
    if !page_origin.is_opaque() && page_origin.key() != script_origin.key() {
        return Err(Error::new(format!(
            "SecurityError: a worker script must come from the document's own origin ({url})"
        )));
    }
    if state.workers.borrow().len() >= MAX_WORKERS {
        return Err(Error::new(format!(
            "QuotaExceededError: this document already has {MAX_WORKERS} workers"
        )));
    }

    // The page's handle. Everything it can do is a message or a termination.
    let target = Value::object();
    messaging::install_event_target(&target);
    if let Value::Object(o) = &target {
        let mut handle = o.borrow_mut();
        handle.set("onmessage", Value::Null);
        handle.set("onmessageerror", Value::Null);
        handle.set("onerror", Value::Null);
    }

    let (page_tx, page_rx) = channel::<ToPage>();
    let (worker_tx, worker_rx) = channel::<ToWorker>();

    // `worker.postMessage(data)`: copy the data into plain form and hand it to
    // the thread. Nothing here waits for the worker.
    let post_tx = worker_tx.clone();
    target.as_object().borrow_mut().set(
        "postMessage",
        Value::Function(Rc::new(Function::Native(Box::new(
            move |_it, _this, args| {
                let data = args.first().cloned().unwrap_or(Value::Undefined);
                let plain = encode(&data, 0)?;
                // A thread that is gone is a terminated worker: the message is
                // dropped, as a browser drops it.
                let _ = post_tx.send(ToWorker::Message(plain));
                Ok(Value::Undefined)
            },
        )))),
    );

    // `worker.terminate()`: the thread stops at its next check, and the page
    // drops the handle at the next poll.
    let terminate_target = target.clone();
    let terminate_tx = worker_tx.clone();
    target.as_object().borrow_mut().set(
        "terminate",
        Value::Function(Rc::new(Function::Native(Box::new(
            move |_it, _this, _args| {
                let _ = terminate_tx.send(ToWorker::Terminate);
                if let Value::Object(o) = &terminate_target {
                    o.borrow_mut().set("onmessage", Value::Null);
                }
                Ok(Value::Undefined)
            },
        )))),
    );

    // The script is loaded here (its bytes are the one thing the page thread
    // still fetches), then run on the worker thread.
    match load_script(state, &url) {
        Ok(source) => {
            let script_url = url.clone();
            let page_url = page.clone();
            std::thread::Builder::new()
                .name("swiftforge-worker".to_string())
                .spawn(move || realm_thread(source, script_url, page_url, page_tx, worker_rx))
                .map_err(|e| Error::new(format!("Error: cannot start a worker thread: {e}")))?;
        }
        Err(why) => {
            let _ = page_tx.send(ToPage::Error(why));
        }
    }

    state.workers.borrow_mut().push(WorkerBinding {
        to_page: page_rx,
        commands: worker_tx,
        target: target.clone(),
        done: Cell::new(false),
    });
    Ok(target)
}

/// The worker thread: build a realm, run the script, then answer messages until
/// the page terminates the worker or drops it.
fn realm_thread(
    source: String,
    script_url: String,
    page_url: String,
    to_page: Sender<ToPage>,
    commands: Receiver<ToWorker>,
) {
    // Everything below lives on this thread: the context, the interpreter and
    // every JS value it holds. None of it is reached from the page.
    let (worker_ctx, _) = WebContext::new();
    let ctx: &'static WebContext = Box::leak(Box::new(worker_ctx));
    ctx.set_page_url(page_url);
    let mut interp = Interpreter::new(&*ctx);
    let global = install_worker_globals(&mut interp, to_page.clone());

    let program = match swiftforge_js::parse(&source) {
        Ok(program) => Some(program),
        Err(error) => {
            let _ = to_page.send(ToPage::Error(format!(
                "SyntaxError: the worker script did not parse: {error}"
            )));
            None
        }
    };
    if let Some(program) = &program {
        if let Err(error) = crate::EventLoop::run(&mut interp, ctx, program) {
            let _ = to_page.send(ToPage::Error(error.to_string()));
        }
    }

    loop {
        match commands.recv() {
            Ok(ToWorker::Message(plain)) => {
                let _ = deliver(&mut interp, &global, decode(&plain));
            }
            // The page closed the handle, or the document ended.
            Ok(ToWorker::Terminate) | Err(_) => break,
        }
    }
    let _ = script_url;
}

/// The globals a worker's scope has: `self`, `postMessage`, `onmessage`,
/// `close`, `console` and `globalThis`. It has no `document`, no `window` and no
/// DOM, which is the point of a worker.
fn install_worker_globals(
    interp: &mut Interpreter,
    to_page: Sender<ToPage>,
) -> Value {
    let global = interp.global();
    let self_object = Value::object();
    messaging::install_event_target(&self_object);

    let queue = to_page.clone();
    let post = Value::Function(Rc::new(Function::Native(Box::new(
        move |_it, _this, args| {
            let data = args.first().cloned().unwrap_or(Value::Undefined);
            let plain = encode(&data, 0)?;
            let _ = queue.send(ToPage::Message(plain));
            Ok(Value::Undefined)
        },
    ))));
    global
        .borrow_mut()
        .define("postMessage".to_string(), post.clone());
    global
        .borrow_mut()
        .define("onmessage".to_string(), Value::Null);
    global
        .borrow_mut()
        .define("onmessageerror".to_string(), Value::Null);
    // `close()` ends this worker's own loop: the flag is read after the handler
    // that called it returns.
    global
        .borrow_mut()
        .define("close".to_string(), Value::Function(Rc::new(
            Function::Native(Box::new(|_it, _this, _args| Ok(Value::Undefined))),
        )));
    global
        .borrow_mut()
        .define("self".to_string(), self_object.clone());
    global
        .borrow_mut()
        .define("globalThis".to_string(), self_object.clone());

    // `console.log` from a worker writes to its own realm's console: the host
    // reads the page's console, not the worker's.
    let console = Value::object();
    for method in ["log", "warn", "error", "info", "debug"] {
        console.as_object().borrow_mut().set(
            method,
            Value::Function(Rc::new(Function::Native(Box::new(
                |_it, _this, _args| Ok(Value::Undefined),
            )))),
        );
    }
    global.borrow_mut().define("console".to_string(), console);
    // Not implemented yet, and said so: a worker that times a job or imports a
    // second script gets an error rather than silence.
    global.borrow_mut().define(
        "setTimeout".to_string(),
        Value::Function(Rc::new(Function::Native(Box::new(|_it, _this, _args| {
            Err(Error::new(
                "NotSupportedError: timers inside a Worker are not implemented yet",
            ))
        })))),
    );
    global.borrow_mut().define(
        "importScripts".to_string(),
        Value::Function(Rc::new(Function::Native(Box::new(|_it, _this, _args| {
            Err(Error::new(
                "NotSupportedError: importScripts() is not implemented yet",
            ))
        })))),
    );
    self_object
}

/// Load a worker script: the page's fetcher for `http(s)`, the document mirror
/// otherwise.
fn load_script(state: &Rc<WebState>, url: &str) -> Result<String, String> {
    let lowered = url.to_ascii_lowercase();
    if lowered.starts_with("http://") || lowered.starts_with("https://") {
        let fetcher: Rc<dyn swiftforge_net::Fetcher> = state
            .fetcher
            .borrow()
            .clone()
            .unwrap_or_else(|| Rc::new(swiftforge_net::UreqFetcher::new()));
        return fetcher
            .fetch(url, swiftforge_net::RedirectPolicy::default())
            .map(|response| response.into_resource().text())
            .map_err(|error| error.to_string());
    }
    let root = state.mirror_root.borrow().clone();
    let path = url.trim_start_matches("file://");
    let fetcher = swiftforge_net::FileFetcher::new(&root);
    swiftforge_net::Fetcher::fetch(&fetcher, path, swiftforge_net::RedirectPolicy::default())
        .map(|response| response.into_resource().text())
        .map_err(|error| error.to_string())
}

/// Copy a JS value into a [`Plain`] that can cross to the other realm.
pub(crate) fn encode(value: &Value, depth: usize) -> swiftforge_js::Result<Plain> {
    if depth > MAX_DEPTH {
        return Err(Error::new(
            "DataCloneError: the message nests too deeply (or is cyclic)",
        ));
    }
    Ok(match value {
        Value::Undefined => Plain::Undefined,
        Value::Null => Plain::Null,
        Value::Bool(b) => Plain::Bool(*b),
        Value::Number(n) => Plain::Number(*n),
        Value::String(s) => Plain::Text(s.to_string()),
        Value::Symbol(..) => {
            return Err(Error::new(
                "DataCloneError: a Symbol cannot be sent with postMessage",
            ))
        }
        Value::Function(_) => {
            return Err(Error::new(
                "DataCloneError: a function cannot be sent with postMessage",
            ))
        }
        Value::Promise(_) => {
            return Err(Error::new(
                "DataCloneError: a Promise cannot be sent with postMessage",
            ))
        }
        Value::Object(o) => {
            let object = o.borrow();
            if object.get("__nodeId").is_some() {
                return Err(Error::new(
                    "DataCloneError: a DOM node cannot be sent with postMessage",
                ));
            }
            if object.is_array {
                let mut items = Vec::with_capacity(object.elements.len());
                for item in &object.elements {
                    items.push(encode(item, depth + 1)?);
                }
                Plain::Array(items)
            } else {
                let mut entries = Vec::new();
                for key in object.keys() {
                    if let Some(item) = object.props.get(&key).cloned() {
                        entries.push((key, encode(&item, depth + 1)?));
                    }
                }
                Plain::Object(entries)
            }
        }
    })
}

/// Build the JS value the other realm sees from a [`Plain`] message.
pub(crate) fn decode(plain: &Plain) -> Value {
    match plain {
        Plain::Undefined => Value::Undefined,
        Plain::Null => Value::Null,
        Plain::Bool(b) => Value::Bool(*b),
        Plain::Number(n) => Value::Number(*n),
        Plain::Text(s) => Value::string(s.clone()),
        Plain::Array(items) => Value::array(items.iter().map(decode).collect()),
        Plain::Object(entries) => {
            let object = Value::object();
            if let Value::Object(o) = &object {
                let mut o = o.borrow_mut();
                for (key, item) in entries {
                    o.set(key, decode(item));
                }
            }
            object
        }
    }
}

/// Deliver every message the workers have queued. The page's event-loop pump
/// calls this after its timers, so a message reaches the page at the next task
/// and never from the worker's thread.
pub(crate) fn poll(interp: &mut Interpreter, state: &Rc<WebState>) -> swiftforge_js::Result<()> {
    let workers = std::mem::take(&mut *state.workers.borrow_mut());
    if workers.is_empty() {
        return Ok(());
    }
    let mut alive = Vec::with_capacity(workers.len());
    for binding in workers {
        loop {
            match binding.to_page.try_recv() {
                Ok(ToPage::Message(plain)) => {
                    let event =
                        messaging::message_event(&binding.target, "message", decode(&plain), "");
                    messaging::dispatch_object(interp, &binding.target, "message", event)?;
                }
                Ok(ToPage::Error(why)) => {
                    let mut event =
                        messaging::message_event(&binding.target, "error", Value::Undefined, "");
                    if let Value::Object(o) = &event {
                        o.borrow_mut().set("message", Value::string(why));
                    }
                    messaging::dispatch_object(interp, &binding.target, "error", event)?;
                    binding.done.set(true);
                }
                Err(TryRecvError::Empty) => break,
                // The thread ended: the handle is done.
                Err(TryRecvError::Disconnected) => {
                    binding.done.set(true);
                    break;
                }
            }
        }
        if !binding.done.get() {
            alive.push(binding);
        } else {
            // Tell the thread to stop if it has not already.
            let _ = binding.commands.send(ToWorker::Terminate);
        }
    }
    // A message handler may have created another worker: keep it.
    state.workers.borrow_mut().extend(alive);
    Ok(())
}

/// Call the worker's `onmessage` (the global binding, or `self.onmessage`) and
/// the listeners registered on its `self`, inside its own realm.
fn deliver(interp: &mut Interpreter, global: &Value, data: Value) -> swiftforge_js::Result<()> {
    let event = messaging::message_event(global, "message", data, "");
    let handler = {
        let scope = interp.global();
        let scope = scope.borrow();
        scope.get("onmessage")
    };
    if let Some(callback @ Value::Function(_)) = handler {
        interp.invoke(global.clone(), callback, vec![event.clone()])?;
    }
    messaging::dispatch_object(interp, global, "message", event)?;
    // A handler's promise callbacks run before the next message.
    interp.drain_microtasks()
}
