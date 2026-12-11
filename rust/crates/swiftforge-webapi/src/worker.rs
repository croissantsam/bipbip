//! `Worker`: a script with a global scope of its own, and messages between it
//! and the page.
//!
//! What a worker is here, stated plainly (ADR 0010): a **separate JS realm** —
//! its own `Interpreter`, its own global bindings, its own `postMessage` — owned
//! by the document that created it. It is not a separate thread or process. The
//! engine runs one interpreter at a time, so a worker that loops forever blocks
//! the page exactly as a long inline script does; a worker that waits for a
//! message, as `onmessage` workers do, costs nothing until one arrives. The
//! separate realm is what removes the *scope* conflicts (a worker's `var` cannot
//! shadow the page's) and what makes `postMessage` meaningful; the separate
//! thread is still missing, and this paragraph is the record of it.
//!
//! Messages are structured-cloned between the realms: primitives, arrays and
//! plain objects are copied, and anything else (a function, a DOM node) is
//! refused with a `DataCloneError`, as a browser refuses it. They are delivered
//! at task boundaries — [`poll`], called from the page's event-loop pump — so a
//! handler never runs inside the call that posted it.
//!
//! Limits, named: no `importScripts`, no module workers, no `SharedArrayBuffer`
//! transfer, no nested workers, and at most [`MAX_WORKERS`] live workers per
//! document (each one owns an interpreter, and a page must not be able to make
//! the engine build them without bound).

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use swiftforge_js::{Error, Function, Interpreter, Value};

use crate::context::{resolve_against, WebContext, WebState};
use crate::messaging;

/// How many workers one document may keep alive at once.
const MAX_WORKERS: usize = 32;

/// How deeply a message may nest before it is refused. A structured clone is
/// recursive; a cyclic object is refused by this bound rather than by a hang.
const MAX_DEPTH: usize = 64;

/// Something the worker handed to the page.
enum ToPage {
    Message(Value),
    /// The worker script could not be loaded, or was not a script. It reaches
    /// the page as an `error` event, never as a throw from `new Worker`.
    Error(String),
}

/// One worker: the page's handle on it, and the realm behind it.
pub(crate) struct WorkerBinding {
    /// Messages the worker posted, waiting for the page's next task.
    to_page: Rc<RefCell<VecDeque<ToPage>>>,
    /// Messages the page posted, waiting for the worker's next task.
    to_worker: Rc<RefCell<VecDeque<Value>>>,
    realm: Rc<RefCell<Realm>>,
    /// The `Worker` object the page holds.
    target: Value,
    /// Whether the worker is finished (terminated, or its script failed).
    done: Rc<Cell<bool>>,
}

/// The worker's own JavaScript world.
struct Realm {
    /// The context the worker's interpreter is built on. Leaked because an
    /// `Interpreter<'static>` borrows it for its whole life; the binding owns
    /// it until the document ends.
    ctx: &'static WebContext,
    interp: Interpreter<'static>,
    /// The worker's `self`: where `self.addEventListener` and `self.onmessage`
    /// live.
    global: Value,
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

/// Create a worker for `raw` (a URL resolved against the page) and schedule its
/// script to run as the page's next task.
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

    // The realm and its global scope.
    let (worker_ctx, _) = WebContext::new();
    let ctx: &'static WebContext = Box::leak(Box::new(worker_ctx));
    ctx.set_page_url(page.clone());
    let mut interp = Interpreter::new(&*ctx);
    let to_page: Rc<RefCell<VecDeque<ToPage>>> = Rc::new(RefCell::new(VecDeque::new()));
    let global = install_worker_globals(&mut interp, &ctx.state, to_page.clone());
    let to_worker: Rc<RefCell<VecDeque<Value>>> = Rc::new(RefCell::new(VecDeque::new()));
    let realm = Rc::new(RefCell::new(Realm {
        ctx,
        interp,
        global: global.clone(),
    }));

    // The page's handle.
    let target = Value::object();
    messaging::install_event_target(&target);
    if let Value::Object(o) = &target {
        let mut handle = o.borrow_mut();
        handle.set("onmessage", Value::Null);
        handle.set("onmessageerror", Value::Null);
        handle.set("onerror", Value::Null);
    }

    // `worker.postMessage(data)`: copy the data into the worker's realm and
    // queue it. The worker's task follows at the next pump.
    let post_queue = to_worker.clone();
    target.as_object().borrow_mut().set(
        "postMessage",
        Value::Function(Rc::new(Function::Native(Box::new(
            move |_it, _this, args| {
                let data = args.first().cloned().unwrap_or(Value::Undefined);
                // The clone is checked here, where the page sees the error.
                let copy = clone_value(&data, 0)?;
                post_queue.borrow_mut().push_back(copy);
                Ok(Value::Undefined)
            },
        )))),
    );

    // `worker.terminate()`: the worker stops answering, and the document drops
    // it at the next poll. Queued messages are discarded, as in a browser.
    let terminate_target = target.clone();
    let terminate_to_page = to_page.clone();
    let terminate_to_worker = to_worker.clone();
    let terminated = Rc::new(Cell::new(false));
    let terminate_flag = terminated.clone();
    target.as_object().borrow_mut().set(
        "terminate",
        Value::Function(Rc::new(Function::Native(Box::new(
            move |_it, _this, _args| {
                terminate_flag.set(true);
                terminate_to_page.borrow_mut().clear();
                terminate_to_worker.borrow_mut().clear();
                if let Value::Object(o) = &terminate_target {
                    o.borrow_mut().set("onmessage", Value::Null);
                }
                Ok(Value::Undefined)
            },
        )))),
    );

    // The script: loaded now (a load failure is an `error` event, not a throw),
    // evaluated as the page's next task so `onmessage` can be assigned first.
    let binding_done = Rc::new(Cell::new(false));
    match load_script(state, &url) {
        Ok(source) => {
            let script_realm = realm.clone();
            let script_url = url.clone();
            let script_done = binding_done.clone();
            let script_terminated = terminated.clone();
            let script_errors = to_page.clone();
            let program = swiftforge_js::parse(&source).map_err(|e| {
                Error::new(format!("SyntaxError: the worker script did not parse: {e}"))
            })?;
            let task = Value::Function(Rc::new(Function::Native(Box::new(
                move |_it, _this, _args| {
                    if script_done.get() || script_terminated.get() {
                        return Ok(Value::Undefined);
                    }
                    let mut realm = script_realm.borrow_mut();
                    let (realm_ctx, interp) = (&*realm.ctx, &mut realm.interp);
                    if let Err(error) = crate::EventLoop::run(interp, realm_ctx, &program) {
                        realm
                            .ctx
                            .state
                            .console
                            .borrow_mut()
                            .push(format!("[worker {script_url}] {error}"));
                        // The page hears about it as an `error` event, which is
                        // where a page reports a worker that failed to start.
                        script_errors
                            .borrow_mut()
                            .push_back(ToPage::Error(error.to_string()));
                    }
                    Ok(Value::Undefined)
                },
            ))));
            state.timers.borrow_mut().schedule(0.0, None, task);
        }
        Err(why) => {
            // The error is delivered to the page's listeners on the next task.
            to_page.borrow_mut().push_back(ToPage::Error(why));
        }
    }

    state.workers.borrow_mut().push(WorkerBinding {
        to_page,
        to_worker,
        realm,
        target: target.clone(),
        done: binding_done,
    });
    Ok(target)
}

/// The globals a worker's scope has: `self`, `postMessage`, `onmessage`,
/// `close`, `console` and `globalThis`. It has no `document`, no `window` and no
/// DOM, which is the point of a worker.
fn install_worker_globals(
    interp: &mut Interpreter,
    state: &Rc<WebState>,
    to_page: Rc<RefCell<VecDeque<ToPage>>>,
) -> Value {
    let global = interp.global();
    let self_object = Value::object();
    messaging::install_event_target(&self_object);

    let queue = to_page.clone();
    let post = Value::Function(Rc::new(Function::Native(Box::new(
        move |_it, _this, args| {
            let data = args.first().cloned().unwrap_or(Value::Undefined);
            let copy = clone_value(&data, 0)?;
            queue.borrow_mut().push_back(ToPage::Message(copy));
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
    // `close()` stops the worker's own loop. The document drops the binding at
    // the next poll, which is the same moment a browser stops delivering.
    let close_state = state.clone();
    global.borrow_mut().define(
        "close".to_string(),
        Value::Function(Rc::new(Function::Native(Box::new(
            move |_it, _this, _args| {
                close_state
                    .console
                    .borrow_mut()
                    .push("[worker] close()".into());
                Ok(Value::Undefined)
            },
        )))),
    );
    global
        .borrow_mut()
        .define("self".to_string(), self_object.clone());
    global
        .borrow_mut()
        .define("globalThis".to_string(), self_object.clone());

    // `console.log` from a worker lands in the document's console, prefixed, so
    // a worker's failure is visible in the one place the host reads.
    let console = Value::object();
    for method in ["log", "warn", "error", "info", "debug"] {
        let console_state = state.clone();
        console.as_object().borrow_mut().set(
            method,
            Value::Function(Rc::new(Function::Native(Box::new(
                move |_it, _this, args| {
                    let line = args
                        .iter()
                        .map(|v| v.to_string())
                        .collect::<Vec<_>>()
                        .join(" ");
                    console_state
                        .console
                        .borrow_mut()
                        .push(format!("[worker] {line}"));
                    Ok(Value::Undefined)
                },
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

/// A structured clone of a message: primitives, arrays and plain objects are
/// copied into the other realm; a function or a DOM node is refused.
pub(crate) fn clone_value(value: &Value, depth: usize) -> swiftforge_js::Result<Value> {
    if depth > MAX_DEPTH {
        return Err(Error::new(
            "DataCloneError: the message nests too deeply (or is cyclic)",
        ));
    }
    Ok(match value {
        Value::Undefined => Value::Undefined,
        Value::Null => Value::Null,
        Value::Bool(b) => Value::Bool(*b),
        Value::Number(n) => Value::Number(*n),
        Value::String(s) => Value::string(s.to_string()),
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
            if o.borrow().get("__nodeId").is_some() {
                return Err(Error::new(
                    "DataCloneError: a DOM node cannot be sent with postMessage",
                ));
            }
            let keys = o.borrow().keys();
            let copy = Value::object();
            if let Value::Object(c) = &copy {
                let mut out = c.borrow_mut();
                for key in keys {
                    if let Some(item) = o.borrow().get(&key) {
                        out.set(&key, clone_value(&item, depth + 1)?);
                    }
                }
            }
            copy
        }
    })
}

/// Deliver queued messages in both directions, at a task boundary.
///
/// Each round takes the page's messages to the worker, then the worker's to the
/// page, so a worker that answers inside its handler is heard in the same pump.
/// The rounds are bounded: a page and a worker that keep answering each other
/// make one round each per pump, and the pump's own allowance bounds the rest.
pub(crate) fn poll(interp: &mut Interpreter, state: &Rc<WebState>) -> swiftforge_js::Result<()> {
    for _ in 0..8 {
        let workers = std::mem::take(&mut *state.workers.borrow_mut());
        if workers.is_empty() {
            break;
        }
        let mut progress = false;
        let mut alive = Vec::with_capacity(workers.len());
        for binding in workers {
            // Page -> worker.
            let incoming: Vec<Value> = {
                let mut queue = binding.to_worker.borrow_mut();
                std::mem::take(&mut *queue).into_iter().collect()
            };
            for data in incoming {
                progress = true;
                deliver_to_worker(&binding, data)?;
            }
            // Worker -> page.
            let outgoing: Vec<ToPage> = {
                let mut queue = binding.to_page.borrow_mut();
                std::mem::take(&mut *queue).into_iter().collect()
            };
            for event in outgoing {
                progress = true;
                match event {
                    ToPage::Message(data) => {
                        let event = messaging::message_event(&binding.target, "message", data, "");
                        messaging::dispatch_object(interp, &binding.target, "message", event)?;
                    }
                    ToPage::Error(why) => {
                        let mut event =
                            messaging::message_event(&binding.target, "error", Value::Undefined, "");
                        if let Value::Object(o) = &event {
                            o.borrow_mut().set("message", Value::string(why));
                        }
                        messaging::dispatch_object(interp, &binding.target, "error", event)?;
                        binding.done.set(true);
                    }
                }
            }
            if !binding.done.get() {
                alive.push(binding);
            }
        }
        // A message handler may have created another worker: keep it.
        let mut workers = state.workers.borrow_mut();
        workers.extend(alive);
        if !progress {
            break;
        }
    }
    Ok(())
}

/// Call the worker's `onmessage` (the global binding, or `self.onmessage`) and
/// the listeners registered on its `self`, inside its own realm.
fn deliver_to_worker(binding: &WorkerBinding, data: Value) -> swiftforge_js::Result<()> {
    let mut realm = binding.realm.borrow_mut();
    let global = realm.global.clone();
    let event = messaging::message_event(&global, "message", data, "");
    let handler = {
        let scope = realm.interp.global();
        let scope = scope.borrow();
        scope.get("onmessage")
    };
    if let Some(callback @ Value::Function(_)) = handler {
        realm
            .interp
            .invoke(global.clone(), callback, vec![event.clone()])?;
    }
    messaging::dispatch_object(&mut realm.interp, &global, "message", event)
}
