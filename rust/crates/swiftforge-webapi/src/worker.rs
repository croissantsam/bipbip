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
//! `Interpreter` and no JS value ever crosses a thread boundary. The script is
//! fetched there too (with the engine's own transport — a thread cannot borrow
//! the page's `Rc<dyn Fetcher>`), so `new Worker` returns before the network
//! answers; `a_slow_worker_script_does_not_block_the_constructor` pins it.
//!
//! Messages are structured-cloned: primitives, arrays and plain objects are
//! copied, and anything else (a function, a DOM node, a cyclic graph) is refused
//! with a `DataCloneError`, as a browser refuses it. They are delivered at task
//! boundaries — [`poll`] on the page, the worker thread's own wait loop — so a
//! handler never runs inside the call that posted it.
//!
//! What a worker has: `self`, `postMessage`, `onmessage`, `close`, `console`,
//! `setTimeout`/`setInterval`/`clearTimeout` (on the worker's own clock),
//! `fetch`, `importScripts` and a module worker's `import` under the document's
//! own CORS, `connect-src` and mixed-content rules
//! (`worker_fetch.rs`, so a worker is not a way around the page's policy), and —
//! when the document is cross-origin isolated —
//! a `SharedArrayBuffer` that is the *same* memory on both sides, because the
//! message carries the `Arc` and not a copy: a write through `Atomics` in the
//! worker is the write the page reads
//! (`a_shared_buffer_is_shared_between_the_page_and_its_worker`). A module
//! worker (`new Worker(url, { type: 'module' })`) runs its script as a module
//! and resolves its `import`s over the network
//! (`a_module_worker_imports_another_module`). What it still does not have,
//! named: shared workers, nested workers, Worklets, a typed array over a shared
//! buffer as a message (send the buffer), and a process of its own — a fault in
//! native code would still take the page with it.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::time::Duration;

use swiftforge_js::{Error, Function, Interpreter, Value};

use crate::context::{resolve_against, WebContext, WebState};
use crate::messaging;
use crate::worker_fetch::{install_fetch, FetchPolicy, PolicyFetcher};

/// How many workers one document may keep alive at once.
const MAX_WORKERS: usize = 32;

/// How deeply a message may nest before it is refused. A structured clone is
/// recursive; a cyclic object is refused by this bound rather than by a hang.
const MAX_DEPTH: usize = 64;

/// A message that can cross a thread boundary: plain data only.
///
/// `Shared` is the one value that is not copied: it carries the same
/// `Arc<SharedBuffer>` the page's `SharedArrayBuffer` holds, so a write through
/// `Atomics` in the worker is the write the page reads. That is real sharing,
/// and it is why `SharedArrayBuffer` needs cross-origin isolation: the two
/// realms see one memory.
pub(crate) enum Plain {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    /// A `BigInt`, carried as its decimal digits: the value is exact, and the
    /// other realm rebuilds it (a BigInt cannot be split into limbs here).
    BigInt(String),
    Text(String),
    Array(Vec<Plain>),
    Object(Vec<(String, Plain)>),
    Shared(std::sync::Arc<swiftforge_js::value::SharedBuffer>),
}

/// What the page sends the worker thread.
pub(crate) enum ToWorker {
    Message(Plain),
    Terminate,
}

/// What the worker thread sends the page.
pub(crate) enum ToPage {
    Message(Plain),
    /// The worker script could not be loaded, did not parse, or threw while it
    /// started. It reaches the page as an `error` event, never as a throw from
    /// `new Worker`, and the worker is done.
    Error(String),
    /// A message handler threw. The page hears an `error` event and the worker
    /// keeps running, as a browser keeps it.
    Uncaught(String),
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
                spawn(&state, &raw, args.get(1))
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
/// thread, and answer the page's handle at once. No request is made here: the
/// thread loads the script.
fn spawn(
    state: &Rc<WebState>,
    raw: &str,
    options: Option<&Value>,
) -> swiftforge_js::Result<Value> {
    if raw.trim().is_empty() {
        return Err(Error::new("TypeError: a worker script URL is required"));
    }
    // `{ type: 'module' }` selects a module worker; anything else is classic.
    let kind = options
        .and_then(|options| match options {
            Value::Object(o) => o.borrow().get("type").map(|v| v.to_string()),
            _ => None,
        })
        .unwrap_or_else(|| "classic".to_string());
    let module = match kind.as_str() {
        "classic" | "" => false,
        "module" => true,
        other => {
            return Err(Error::new(format!(
                "TypeError: '{other}' is not a worker type (classic or module)"
            )))
        }
    };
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

    // Nothing is fetched here: the thread asks for the script, and its answer
    // or its failure reaches the page as a task.
    let script_url = url.clone();
    let page_url = page.clone();
    let file_root = state.mirror_root.borrow().clone();
    let isolated = state.cross_origin_isolated.get();
    // The worker's `fetch` obeys the document's own rules. The thread cannot
    // borrow the page's `RefCell`s, so it gets a plain copy.
    let policy = crate::worker_fetch::FetchPolicy {
        origin: state.document_origin.borrow().clone(),
        connect: state.connect_policy.borrow().clone(),
        document_url: page.clone(),
        referrer: state.referrer_policy.borrow().unwrap_or_default(),
        file_root: file_root.clone(),
    };
    std::thread::Builder::new()
        .name("swiftforge-worker".to_string())
        .spawn(move || {
            realm_thread(
                script_url,
                page_url,
                file_root,
                module,
                isolated,
                policy,
                page_tx,
                worker_rx,
            )
        })
        .map_err(|e| Error::new(format!("Error: cannot start a worker thread: {e}")))?;

    state.workers.borrow_mut().push(WorkerBinding {
        to_page: page_rx,
        commands: worker_tx,
        target: target.clone(),
        done: Cell::new(false),
    });
    Ok(target)
}

/// The worker thread: build a realm, load and run the script, then answer
/// messages and timers until the page terminates the worker or drops it.
fn realm_thread(
    script_url: String,
    page_url: String,
    file_root: String,
    module: bool,
    isolated: bool,
    policy: FetchPolicy,
    to_page: Sender<ToPage>,
    commands: Receiver<ToWorker>,
) {
    // Everything below lives on this thread: the context, the interpreter and
    // every JS value it holds. None of it is reached from the page, and none of
    // it outlives the thread.
    let worker_ctx = Box::new(WebContext::new().0);
    worker_ctx.set_page_url(page_url);
    let mut interp = Interpreter::new(&*worker_ctx);
    // The worker inherits the document's isolation: with it, `SharedArrayBuffer`
    // exists on both sides and names one memory; without it, neither side has
    // the constructor.
    if isolated {
        worker_ctx.set_cross_origin_isolated(&mut interp, true);
    }
    // A module worker's `import` resolves over the network, so the realm gets a
    // transport of its own. That transport is the policy: an import goes through
    // the same CORS, mixed-content and `connect-src` checks as `fetch`.
    if module {
        worker_ctx.set_fetcher(Rc::new(PolicyFetcher::new(policy.clone())));
    }
    let state = worker_ctx.state.clone();
    let closed = Rc::new(Cell::new(false));
    let global = install_worker_globals(
        &mut interp,
        &state,
        &script_url,
        module,
        policy,
        to_page.clone(),
        closed.clone(),
    );

    match fetch_source(&script_url, &file_root) {
        Ok(source) if module => {
            if let Err(error) =
                crate::EventLoop::run_module_source(&mut interp, &worker_ctx, &source, &script_url)
            {
                let _ = to_page.send(ToPage::Error(error.to_string()));
            }
        }
        Ok(source) => match swiftforge_js::parse(&source) {
            Ok(program) => {
                if let Err(error) = crate::EventLoop::run(&mut interp, &worker_ctx, &program) {
                    let _ = to_page.send(ToPage::Error(error.to_string()));
                }
            }
            Err(error) => {
                let _ = to_page.send(ToPage::Error(format!(
                    "SyntaxError: the worker script did not parse: {error}"
                )));
            }
        },
        Err(why) => {
            let _ = to_page.send(ToPage::Error(why));
        }
    }

    // The worker's own task loop: due timers, then the next message or the
    // next timer's deadline.
    while !closed.get() {
        run_due_timers(&mut interp, &state, &to_page);
        let wait = state
            .timers
            .borrow()
            .next_due_in()
            .unwrap_or(50.0)
            .clamp(0.0, 50.0);
        let timeout = Duration::from_millis(wait.ceil() as u64);
        match commands.recv_timeout(timeout) {
            Ok(ToWorker::Message(plain)) => {
                if let Err(error) = deliver(&mut interp, &global, decode(&plain)) {
                    // A handler that throws reports an error and leaves the
                    // worker running: the next message still arrives.
                    let _ = to_page.send(ToPage::Uncaught(error.to_string()));
                }
            }
            Ok(ToWorker::Terminate) => break,
            Err(RecvTimeoutError::Timeout) => state.timers.borrow_mut().advance_by(wait),
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

/// Fire every timer whose deadline the worker's clock has reached.
fn run_due_timers(interp: &mut Interpreter, state: &Rc<WebState>, to_page: &Sender<ToPage>) {
    loop {
        let callback = state.timers.borrow_mut().fire_due();
        let Some(callback) = callback else {
            return;
        };
        if let Err(error) = interp.invoke(Value::Undefined, callback, Vec::new()) {
            let _ = to_page.send(ToPage::Uncaught(error.to_string()));
        }
        if let Err(error) = interp.drain_microtasks() {
            let _ = to_page.send(ToPage::Uncaught(error.to_string()));
        }
    }
}

/// The globals a worker's scope has: `self`, `postMessage`, `onmessage`,
/// `close`, `console`, the timer family and `importScripts`. It has no
/// `document`, no `window` and no DOM, which is the point of a worker.
fn install_worker_globals(
    interp: &mut Interpreter,
    state: &Rc<WebState>,
    script_url: &str,
    module: bool,
    policy: FetchPolicy,
    to_page: Sender<ToPage>,
    closed: Rc<Cell<bool>>,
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
    // `close()` asks the thread's task loop to end after the handler returns.
    global.borrow_mut().define(
        "close".to_string(),
        Value::Function(Rc::new(Function::Native(Box::new(move |_it, _this, _args| {
            closed.set(true);
            Ok(Value::Undefined)
        })))),
    );
    global
        .borrow_mut()
        .define("self".to_string(), self_object.clone());
    global
        .borrow_mut()
        .define("globalThis".to_string(), self_object.clone());

    // A worker's clock is its own: `setTimeout` and `setInterval` schedule on
    // the worker's timer queue, and the task loop above fires them.
    for (name, repeat) in [("setTimeout", false), ("setInterval", true)] {
        let timer_state = state.clone();
        global.borrow_mut().define(
            name.to_string(),
            Value::Function(Rc::new(Function::Native(Box::new(
                move |_it, _this, args| {
                    let callback = args.first().cloned().unwrap_or(Value::Undefined);
                    let delay = args.get(1).map(|v| v.to_number()).unwrap_or(0.0);
                    let interval = repeat.then(|| delay.max(1.0));
                    let id = timer_state
                        .timers
                        .borrow_mut()
                        .schedule(delay.max(0.0), interval, callback);
                    Ok(Value::Number(id as f64))
                },
            )))),
        );
    }
    for name in ["clearTimeout", "clearInterval"] {
        let timer_state = state.clone();
        global.borrow_mut().define(
            name.to_string(),
            Value::Function(Rc::new(Function::Native(Box::new(
                move |_it, _this, args| {
                    let id = args.first().map(|v| v.to_number()).unwrap_or(0.0) as u64;
                    timer_state.timers.borrow_mut().clear(id);
                    Ok(Value::Undefined)
                },
            )))),
        );
    }
    let micro_state = state.clone();
    global.borrow_mut().define(
        "queueMicrotask".to_string(),
        Value::Function(Rc::new(Function::Native(Box::new(
            move |_it, _this, args| {
                let callback = args.first().cloned().unwrap_or(Value::Undefined);
                micro_state.timers.borrow_mut().schedule(0.0, None, callback);
                Ok(Value::Undefined)
            },
        )))),
    );

    // `importScripts`: load the named scripts, in order, in this very realm —
    // which is what makes their globals visible to the worker's own script.
    let imports = to_page.clone();
    let base = script_url.to_string();
    let import_global = self_object.clone();
    let import_policy = policy.clone();
    global.borrow_mut().define(
        "importScripts".to_string(),
        Value::Function(Rc::new(Function::Native(Box::new(
            move |it, _this, args| {
                if module {
                    return Err(Error::new(
                        "TypeError: importScripts() is not allowed in a module worker",
                    ));
                }
                for arg in &args {
                    let url = resolve_against(&base, &arg.to_string());
                    // A cross-origin script needs CORS, and `connect-src` and
                    // mixed content apply first, as for `fetch`.
                    let source = import_policy.load(&url).ok_or_else(|| {
                        Error::new(format!(
                            "NetworkError: importScripts({url}) is blocked by the document's policy"
                        ))
                    })?;
                    let program = swiftforge_js::parse(&source).map_err(|e| {
                        Error::new(format!("SyntaxError: {url} did not parse: {e}"))
                    })?;
                    it.run_with_this(&program, import_global.clone())?;
                }
                Ok(Value::Undefined)
            },
        )))),
    );
    let _ = imports;

    // `console.log` from a worker writes to the worker's own console. The page
    // does not see it: a worker's output is the shell's business when it grows
    // a worker inspector.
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

    // `fetch`, under the document's own rules: CORS, `connect-src` and mixed
    // content live in `worker_fetch.rs`, and they are the same helpers the
    // page's `fetch` uses. A worker is not a way around the page's policy.
    install_fetch(&global, script_url, policy);
    self_object
}

/// Load a script for the worker thread. The engine's own transport: the network
/// fetcher for `http(s)`, the document mirror otherwise. A thread cannot borrow
/// the page's `Rc<dyn Fetcher>`, so the page's injected fetcher is not used
/// here.
fn fetch_source(url: &str, file_root: &str) -> Result<String, String> {
    let lowered = url.to_ascii_lowercase();
    if lowered.starts_with("http://") || lowered.starts_with("https://") {
        let fetcher = swiftforge_net::UreqFetcher::new();
        return swiftforge_net::Fetcher::fetch(
            &fetcher,
            url,
            swiftforge_net::RedirectPolicy::default(),
        )
        .map(|response| response.into_resource().text())
        .map_err(|error| error.to_string());
    }
    let path = url.trim_start_matches("file://");
    let fetcher = swiftforge_net::FileFetcher::new(file_root);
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
        Value::BigInt(b) => Plain::BigInt(b.to_string()),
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
            // A shared buffer is not copied: the message carries the same
            // allocation, so both realms write one memory.
            if object.class == "SharedArrayBuffer" {
                let shared = object.shared.clone().ok_or_else(|| {
                    Error::new("DataCloneError: SharedArrayBuffer has no bytes")
                })?;
                return Ok(Plain::Shared(shared));
            }
            if object.shared.is_some() {
                return Err(Error::new(
                    "DataCloneError: a view over a SharedArrayBuffer cannot be sent; send the buffer",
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
        Plain::BigInt(digits) => Value::bigint(digits),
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
        Plain::Shared(shared) => {
            let length = shared.lock().len();
            let buffer = Value::object();
            let object = buffer.as_object().clone();
            let mut o = object.borrow_mut();
            o.class = "SharedArrayBuffer".to_string();
            o.is_array = false;
            o.shared = Some(shared.clone());
            o.set("byteLength", Value::Number(length as f64));
            drop(o);
            buffer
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
                Ok(ToPage::Uncaught(why)) => {
                    // A handler threw: the page hears `error` and the worker
                    // stays alive, as a browser keeps it.
                    let mut event =
                        messaging::message_event(&binding.target, "error", Value::Undefined, "");
                    if let Value::Object(o) = &event {
                        o.borrow_mut().set("message", Value::string(why));
                    }
                    messaging::dispatch_object(interp, &binding.target, "error", event)?;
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
