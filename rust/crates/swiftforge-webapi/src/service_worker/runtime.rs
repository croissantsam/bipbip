//! The service worker's own script: a realm of its own, its `install` and
//! `activate` steps, and the fetch events it answers.
//!
//! ADR 0058 asks for a worker global scope that loads its script and answers a
//! controlled request with `respondWith` (D1/D2/D6). This module is that
//! scope: a thread builds an `Interpreter` over its own globals — no `document`,
//! no `window`, no DOM — runs the script its host loaded for it, dispatches
//! `install` and `activate`, and then answers one `fetch` event at a time. The
//! page's own fetcher loads the script, so a sandboxed renderer gets it through
//! the browser broker and an in-process page through the engine transport
//! (ADR 0058, D1); the policy checks are `worker_fetch.rs`'s, the same ones the
//! page's `fetch` applies.
//!
//! **The worker outlives the document.** A registration is recorded in this
//! process by origin ([`note_registration`]), and the realm starts on the first
//! request it must answer, not when the page registers. A later document of the
//! same origin — a navigation, or a reload — finds the same worker, so a page
//! that cached itself during `install` still answers after the document that
//! registered it is gone. A registration alone fetches no script.
//!
//! The page thread never touches this realm. It sends a request and waits on a
//! channel, so the worker's `Interpreter` and every JS value it holds stay on
//! the thread that built them (ADR 0045).
//!
//! Cache Storage is the process's store (one `StorageManager` per process), so a
//! page and its worker see each other's entries, `importScripts` loads helper
//! scripts into the same realm, and `postMessage` crosses the two: the page's
//! controller posts a `message` event here, and `clients.matchAll()[0]
//! .postMessage` queues one for the page's next task. What this step does not
//! do, named rather than hidden: the worker lives in the process that hosts the
//! document (a browser keeps one in a host process of its own, which is the next
//! step), a navigation's own document bytes are still the browser's, and there
//! is no push or Background Sync.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use swiftforge_js::{Context, Function, Interpreter, Value};

use crate::worker::Plain;
use swiftforge_origin::Origin;

use crate::context::resolve_against;
use crate::messaging;
use crate::worker_fetch::{install_fetch, FetchPolicy};

use super::event::{self, Caught, Outcome};

/// How long the page waits for a worker's fetch event before the network takes
/// the request. It is the broker's own deadline (ADR 0058, D6): a slow worker
/// must never hold a tab.
pub(crate) const FETCH_DEADLINE: Duration = Duration::from_secs(5);

/// How long a `respondWith` promise may stay pending before the event counts as
/// unanswered and the network takes the request.
const RESPONSE_DEADLINE: Duration = Duration::from_secs(2);

/// What the worker answered a controlled request with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Answer {
    /// `respondWith` answered: these bytes, this status and this content type.
    Responded(Caught),
    /// The worker was asked and declined: the network answers.
    Fallback,
    /// `respondWith` rejected, or the event dispatch threw.
    Failed(String),
    /// The worker did not answer in time: the network answers.
    Timeout,
}

/// The running worker of one origin, and the channel to its thread.
pub(crate) struct Runtime {
    events: Sender<Event>,
    /// False once the worker's thread has ended.
    alive: Arc<AtomicBool>,
    /// Why the script never started, when it did not.
    error: Arc<Mutex<Option<String>>>,
    /// Console lines the worker wrote, waiting for the page to read them.
    logs: Arc<Mutex<Vec<String>>>,
}

enum Event {
    Fetch {
        url: String,
        method: String,
        answer: Sender<Answer>,
    },
    /// `controller.postMessage(data)`, from the page that controls this worker.
    Message(Plain),
}

/// One origin's registration in this process, and its realm once it started.
struct Entry {
    origin: String,
    script_url: String,
    scope: String,
    runtime: Option<Rc<Runtime>>,
    /// What this worker posted to its page, waiting for the page's next task.
    inbox: Arc<Mutex<Vec<Plain>>>,
}

thread_local! {
    /// Whether this process' browser answers controlled requests from worker
    /// host processes of its own (ADR 0058, D2). Then this process starts no
    /// realm: the host has the one copy of the worker.
    static HOSTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };

    /// The registrations this process holds, one per origin. The page's thread
    /// owns the list, so a document that goes away leaves its worker alone
    /// (ADR 0058, D2, as far as one process goes).
    static WORKERS: RefCell<Vec<Entry>> = const { RefCell::new(Vec::new()) };
}

/// Record that `script_url` is registered for the origin of `script_url`, with
/// `scope`. A second registration of the same origin replaces the first, and a
/// changed script stops the running realm: the next request starts the new one.
pub(crate) fn note_registration(script_url: &str, scope: &str) {
    let origin = Origin::from_page_url(script_url).key();
    WORKERS.with(|workers| {
        let mut workers = workers.borrow_mut();
        workers.retain(|entry| entry.origin != origin);
        workers.push(Entry {
            origin,
            script_url: script_url.to_string(),
            scope: scope.to_string(),
            runtime: None,
            inbox: Arc::new(Mutex::new(Vec::new())),
        });
    });
}

/// Drop the registration of `origin` (`registration.unregister()`), and its
/// realm with it.
pub(crate) fn note_unregistered(origin: &Origin) {
    let key = origin.key();
    WORKERS.with(|workers| workers.borrow_mut().retain(|entry| entry.origin != key));
}

/// The worker that controls `url`, or `None` when the process holds no
/// registration whose scope covers it.
///
/// The realm starts here, on the first request it must answer, so a page that
/// registers a worker costs no network request until it is controlled. Its
/// script is loaded with the page's own fetcher (a renderer's is the browser
/// broker), or with the engine transport when the page has none. The policy is
/// the asking document's: a worker inherits the rules of the document that
/// calls it first, which is the policy this process can see.
pub(crate) fn controller_for(
    url: &str,
    policy: FetchPolicy,
    fetcher: Option<Rc<dyn swiftforge_net::Fetcher>>,
) -> Option<Rc<Runtime>> {
    if HOSTED.with(std::cell::Cell::get) {
        return None;
    }
    let origin = Origin::from_page_url(url).key();
    let path = path_of(url);
    let (script_url, scope, inbox) = WORKERS.with(|workers| {
        let workers = workers.borrow();
        let entry = workers.iter().find(|entry| entry.origin == origin)?;
        if !swiftforge_origin::service_worker::scope_covers(&path_of(&entry.scope), &path) {
            return None;
        }
        Some((
            entry.script_url.clone(),
            entry.scope.clone(),
            entry.inbox.clone(),
        ))
    })?;
    if let Some(runtime) = running(&origin) {
        return Some(runtime);
    }
    // The load can ask this very registry for the worker (a renderer's fetcher
    // is a pipe round-trip), so no borrow is held across it.
    let runtime = start_worker(&script_url, &scope, &origin, &inbox, policy, fetcher.as_ref())?;
    remember(&origin, &script_url, &runtime);
    Some(runtime)
}

/// Start the registered worker now, before any request, when this process can
/// load its script (a renderer asks the browser for it). A registration whose
/// install must cache a document gets to run before the reload that needs it.
pub(crate) fn start_registered(
    script_url: &str,
    policy: FetchPolicy,
    fetcher: Rc<dyn swiftforge_net::Fetcher>,
) {
    if HOSTED.with(std::cell::Cell::get) {
        return;
    }
    let origin = Origin::from_page_url(script_url).key();
    let Some((script, scope, inbox)) = WORKERS.with(|workers| {
        let workers = workers.borrow();
        let entry = workers.iter().find(|entry| entry.origin == origin)?;
        Some((
            entry.script_url.clone(),
            entry.scope.clone(),
            entry.inbox.clone(),
        ))
    }) else {
        return;
    };
    if running(&origin).is_some() {
        return;
    }
    if let Some(runtime) =
        start_worker(&script, &scope, &origin, &inbox, policy, Some(&fetcher))
    {
        remember(&origin, &script, &runtime);
    }
}

/// The realm already running for `origin`, when its thread is still alive.
fn running(origin: &str) -> Option<Rc<Runtime>> {
    WORKERS.with(|workers| {
        let workers = workers.borrow();
        let entry = workers.iter().find(|entry| entry.origin == origin)?;
        let runtime = entry.runtime.as_ref()?;
        runtime.alive().then(|| runtime.clone())
    })
}

/// Record `runtime` as the realm of `origin`, unless the registration changed
/// while its script was loading.
fn remember(origin: &str, script_url: &str, runtime: &Rc<Runtime>) {
    WORKERS.with(|workers| {
        if let Some(entry) = workers
            .borrow_mut()
            .iter_mut()
            .find(|entry| entry.origin == origin && entry.script_url == script_url)
        {
            entry.runtime = Some(runtime.clone());
        }
    });
}

/// Load a worker's script and start its realm. The source comes from the page's
/// fetcher, or from the engine transport when the page has none; a script that
/// could not be loaded starts nothing, and the next request tries again.
fn start_worker(
    script_url: &str,
    scope: &str,
    origin: &str,
    inbox: &Arc<Mutex<Vec<Plain>>>,
    policy: FetchPolicy,
    fetcher: Option<&Rc<dyn swiftforge_net::Fetcher>>,
) -> Option<Rc<Runtime>> {
    let source = match fetcher {
        Some(fetcher) => swiftforge_net::Fetcher::fetch(
            fetcher.as_ref(),
            script_url,
            swiftforge_net::RedirectPolicy::default(),
        )
        .ok()
        .map(|response| response.into_resource().text()),
        None => policy.load(script_url),
    }?;
    Some(Runtime::spawn(
        script_url,
        source,
        scope,
        origin.to_string(),
        inbox.clone(),
        policy,
    ))
}

/// Record that the browser hosts workers in processes of their own, so this
/// process starts no realm for a registration (ADR 0058, D2).
pub(crate) fn set_hosted(hosted: bool) {
    HOSTED.with(|flag| flag.set(hosted));
}

/// Start a realm that belongs to a host process of its own (ADR 0058, D2).
///
/// No page state, no registry entry, and no script load: the browser already
/// fetched the script and sends it here. The realm answers fetch events for the
/// life of the host, so it outlives every tab.
pub(crate) fn hosted(
    script_url: &str,
    source: String,
    scope: &str,
    origin: &str,
    page_url: &str,
    inbox: Arc<Mutex<Vec<Plain>>>,
) -> Rc<Runtime> {
    let policy = FetchPolicy {
        origin: Some(Origin::from_page_url(page_url)),
        connect: None,
        document_url: page_url.to_string(),
        referrer: swiftforge_origin::ReferrerPolicy::default(),
        file_root: String::new(),
    };
    Runtime::spawn(
        script_url,
        source,
        scope,
        origin.to_string(),
        inbox,
        policy,
    )
}

/// What a worker posted to the page it controls, waiting for the page's next
/// task. Only a realm already running in this process has an inbox.
pub(crate) fn inbox_for(page_url: &str) -> Option<Arc<Mutex<Vec<Plain>>>> {
    let path = path_of(page_url);
    WORKERS.with(|workers| {
        workers
            .borrow()
            .iter()
            .find(|entry| {
                swiftforge_origin::service_worker::scope_covers(&path_of(&entry.scope), &path)
            })
            .map(|entry| entry.inbox.clone())
    })
}

/// The document a running worker answers for `url`, when one controls it. A
/// navigation never starts a worker here: only the realm already running in
/// this process can answer, and the browser uses the network otherwise.
pub(crate) fn document_for(url: &str) -> Option<Caught> {
    match fetch_for(url, "GET")? {
        Answer::Responded(caught) => Some(caught),
        _ => None,
    }
}

/// The answer the running worker of `url` gives a request the browser offered
/// it, before the network (ADR 0058, D6). Only a realm already running in this
/// process can answer: a registration that never started answers `Fallback`,
/// which the caller reads as "the network answers".
pub(crate) fn fetch_for(url: &str, method: &str) -> Option<Answer> {
    let origin = Origin::from_page_url(url).key();
    let path = path_of(url);
    let worker = WORKERS.with(|workers| {
        let workers = workers.borrow();
        let entry = workers.iter().find(|entry| entry.origin == origin)?;
        if !swiftforge_origin::service_worker::scope_covers(&path_of(&entry.scope), &path) {
            return None;
        }
        let runtime = entry.runtime.as_ref()?;
        runtime.alive().then(|| runtime.clone())
    })?;
    Some(worker.fetch(url, method))
}

impl Runtime {
    /// Start the worker for `script_url` in `scope`, running `source` on its
    /// thread. The host loaded the text before the call, on the page's thread,
    /// because a renderer's fetcher is a pipe round-trip and cannot cross.
    fn spawn(
        script_url: &str,
        source: String,
        scope: &str,
        origin: String,
        inbox: Arc<Mutex<Vec<Plain>>>,
        policy: FetchPolicy,
    ) -> Rc<Runtime> {
        let (events, commands) = channel();
        let error = Arc::new(Mutex::new(None));
        let logs = Arc::new(Mutex::new(Vec::new()));
        let alive = Arc::new(AtomicBool::new(true));
        let script = script_url.to_string();
        let scope = scope.to_string();
        let slot = error.clone();
        let lines = logs.clone();
        let running = alive.clone();
        let spawned = std::thread::Builder::new()
            .name("swiftforge-service-worker".to_string())
            .spawn(move || {
                if let Err(why) =
                    serve(&script, &source, &scope, origin, inbox, policy, &lines, commands)
                {
                    lines
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push(format!("ServiceWorker: {why}"));
                    *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(why);
                }
                running.store(false, Ordering::Relaxed);
            });
        if let Err(why) = spawned {
            alive.store(false, Ordering::Relaxed);
            *error.lock().unwrap_or_else(|e| e.into_inner()) =
                Some(format!("Error: cannot start a service worker thread: {why}"));
        }
        Rc::new(Runtime {
            events,
            alive,
            error,
            logs,
        })
    }

    /// Whether the worker's thread is still running.
    pub(crate) fn alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }

    /// Ask the worker for `url` without waiting: the caller pumps its own
    /// channels (a host's cache calls) while the answer is on its way.
    pub(crate) fn start_fetch(
        &self,
        url: &str,
        method: &str,
    ) -> Option<std::sync::mpsc::Receiver<Answer>> {
        if self.error.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
            return None;
        }
        let (answer, answers) = channel();
        let event = Event::Fetch {
            url: url.to_string(),
            method: method.to_string(),
            answer,
        };
        if self.events.send(event).is_err() {
            return None;
        }
        Some(answers)
    }

    /// Ask the worker for `url`, and wait at most [`FETCH_DEADLINE`] for it.
    pub(crate) fn fetch(&self, url: &str, method: &str) -> Answer {
        match self.start_fetch(url, method) {
            Some(answers) => match answers.recv_timeout(FETCH_DEADLINE) {
                Ok(answer) => answer,
                Err(_) => Answer::Timeout,
            },
            None => Answer::Fallback,
        }
    }

            // A worker whose script never loaded has no handler to answer with:
            // the request belongs to the network, not to a failed worker. The
            // reason is in the console lines.
    /// Hand the worker a `message` event from its page.
    pub(crate) fn post_message(&self, data: Plain) {
        let _ = self.events.send(Event::Message(data));
    }

    /// Take the console lines the worker wrote since the last read.
    pub(crate) fn take_logs(&self) -> Vec<String> {
        std::mem::take(&mut *self.logs.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

/// The worker thread: load the script, run it, run `install` and `activate`,
/// then answer fetch events until this worker is dropped or replaced.
fn serve(
    script_url: &str,
    source: &str,
    scope: &str,
    origin: String,
    inbox: Arc<Mutex<Vec<Plain>>>,
    policy: FetchPolicy,
    logs: &Arc<Mutex<Vec<String>>>,
    commands: Receiver<Event>,
) -> Result<(), String> {
    // Everything below lives on this thread: the realm, the interpreter and
    // every JS value it holds.
    let realm = Box::new(Realm {
        logs: logs.clone(),
    });
    let mut interp = Interpreter::new(&*realm);
    let globals = install_globals(&mut interp, script_url, scope, &origin, policy, logs, inbox);
    let program =
        swiftforge_js::parse(source).map_err(|error| format!("SyntaxError: {error}"))?;
    interp
        .run_with_this(&program, globals.clone())
        .map_err(|error| error.to_string())?;
    dispatch_lifecycle(&mut interp, &globals, "install");
    dispatch_lifecycle(&mut interp, &globals, "activate");

    while let Ok(event) = commands.recv() {
        match event {
            Event::Fetch { url, method, answer } => {
                let _ = answer.send(answer_fetch(&mut interp, &globals, &url, &method));
            }
            // The page posted to the worker: one `message` task.
            Event::Message(plain) => {
                let event = crate::messaging::message_event(
                    &globals,
                    "message",
                    crate::worker::decode(&plain),
                    "",
                );
                let _ =
                    crate::messaging::dispatch_object(&mut interp, &globals, "message", event);
                let _ = interp.drain_microtasks();
            }
        }
    }
    Ok(())
}

/// Run one task of a lifecycle event and settle what it started.
fn dispatch_lifecycle(it: &mut Interpreter, scope: &Value, ty: &str) {
    let event = event::extendable_event(scope, ty);
    let _ = messaging::dispatch_object(it, scope, ty, event);
    let _ = it.drain_microtasks();
}

/// Dispatch a `fetch` event and read the response its handler named.
fn answer_fetch(it: &mut Interpreter, scope: &Value, url: &str, method: &str) -> Answer {
    let event = event::fetch_event(scope, url, method);
    if let Err(why) = messaging::dispatch_object(it, scope, "fetch", event.clone()) {
        return Answer::Failed(why.to_string());
    }
    let deadline = Instant::now() + RESPONSE_DEADLINE;
    loop {
        let _ = it.drain_microtasks();
        match event::outcome(it, &event) {
            Outcome::AnsweredNone => return Answer::Fallback,
            Outcome::Responded(caught) => return Answer::Responded(caught),
            Outcome::Failed(why) => return Answer::Failed(why),
            Outcome::Pending if Instant::now() >= deadline => return Answer::Fallback,
            Outcome::Pending => std::thread::sleep(Duration::from_millis(1)),
        }
    }
}

/// The globals a service worker's scope has: `self`, `addEventListener`,
/// `skipWaiting`, `clients`, `fetch`, `caches`, `console`, `location` and
/// `registration`. It has no `document`, no `window` and no DOM.
fn install_globals(
    it: &mut Interpreter,
    script_url: &str,
    scope_url: &str,
    origin: &str,
    policy: FetchPolicy,
    logs: &Arc<Mutex<Vec<String>>>,
    inbox: Arc<Mutex<Vec<Plain>>>,
) -> Value {
    let global = it.global();
    let scope = Value::object();
    messaging::install_event_target(&scope);

    // The bare `addEventListener` family, on the same target as `self`: a
    // worker script uses both spellings, and a listener must land in one list.
    for name in ["addEventListener", "removeEventListener", "dispatchEvent"] {
        let target = scope.clone();
        let method = match &target {
            Value::Object(object) => object.borrow().get(name).cloned(),
            _ => None,
        };
        let Some(method) = method else {
            continue;
        };
        global.borrow_mut().define(
            name.to_string(),
            Value::Function(Rc::new(Function::Native(Box::new(move |it, _this, args| {
                it.invoke(target.clone(), method.clone(), args)
            })))),
        );
    }
    global.borrow_mut().define("self".to_string(), scope.clone());
    global
        .borrow_mut()
        .define("globalThis".to_string(), scope.clone());

    // The registration is already activated when this script starts, so
    // `skipWaiting()` has nothing left to skip; a promise is what it returns.
    global.borrow_mut().define(
        "skipWaiting".to_string(),
        Value::Function(Rc::new(Function::Native(Box::new(|it, _this, _args| {
            let promise = it.new_promise();
            it.resolve_promise(promise.clone(), Value::Undefined)?;
            Ok(Value::Promise(promise))
        })))),
    );

    // `registration`: the scope this worker answers for.
    let registration = Value::object();
    registration
        .as_object()
        .borrow_mut()
        .set("scope", Value::string(scope_url.to_string()));
    global
        .borrow_mut()
        .define("registration".to_string(), registration);

    // `clients`: the document that asked this worker is the one client it sees,
    // named by its URL. `matchAll()` answers it, `get(id)` finds it by that id,
    // and `postMessage` queues a `message` for the page's next task.
    let page_url = policy.document_url.clone();
    let client = Value::object();
    {
        let mut b = client.as_object().borrow_mut();
        b.set("id", Value::string(page_url.clone()));
        b.set("url", Value::string(page_url.clone()));
        b.set("type", Value::string("window"));
        b.set("frameType", Value::string("top-level"));
    }
    {
        let reply = inbox.clone();
        client.as_object().borrow_mut().set(
            "postMessage",
            Value::Function(Rc::new(Function::Native(Box::new(move |_it, _this, args| {
                let data = args.first().cloned().unwrap_or(Value::Undefined);
                let plain = crate::worker::encode(&data, 0)?;
                reply
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(plain);
                Ok(Value::Undefined)
            })))),
        );
    }
    let clients = Value::object();
    clients.as_object().borrow_mut().set(
        "claim",
        Value::Function(Rc::new(Function::Native(Box::new(|it, _this, _args| {
            let promise = it.new_promise();
            it.resolve_promise(promise.clone(), Value::Undefined)?;
            Ok(Value::Promise(promise))
        })))),
    );
    {
        let all = client.clone();
        clients.as_object().borrow_mut().set(
            "matchAll",
            Value::Function(Rc::new(Function::Native(Box::new(move |it, _this, _args| {
                let promise = it.new_promise();
                it.resolve_promise(promise.clone(), Value::array(vec![all.clone()]))?;
                Ok(Value::Promise(promise))
            })))),
        );
    }
    {
        let found = client.clone();
        let id = page_url.clone();
        clients.as_object().borrow_mut().set(
            "get",
            Value::Function(Rc::new(Function::Native(Box::new(move |it, _this, args| {
                let asked = args.first().map(|v| v.to_string()).unwrap_or_default();
                let promise = it.new_promise();
                let value = if asked == id {
                    found.clone()
                } else {
                    Value::Undefined
                };
                it.resolve_promise(promise.clone(), value)?;
                Ok(Value::Promise(promise))
            })))),
        );
    }
    global.borrow_mut().define("clients".to_string(), clients);

    let console = Console::new(logs.clone());
    global.borrow_mut().define("console".to_string(), console.0);

    let location = Value::object();
    location
        .as_object()
        .borrow_mut()
        .set("href", Value::string(script_url.to_string()));
    global.borrow_mut().define("location".to_string(), location);

    // Cache Storage, under the worker's own origin. A PWA's `install` fills it
    // and its `fetch` handler answers from it.
    let host: swiftforge_cache_storage::HostRef = Rc::new(CacheHost {
        origin: Origin::from_page_url(script_url),
        document_url: script_url.to_string(),
    });
    let caches = swiftforge_cache_storage::install(&scope, &host);
    global.borrow_mut().define("caches".to_string(), caches);

    // `importScripts`: load the named scripts, in order, in this very realm, so
    // a helper's globals are the worker's (ADR 0058, D1). The load passes the
    // document's policy checks, as `fetch` does.
    let import_policy = policy.clone();
    let import_base = script_url.to_string();
    let import_scope = scope.clone();
    global.borrow_mut().define(
        "importScripts".to_string(),
        Value::Function(Rc::new(Function::Native(Box::new(
            move |it, _this, args| {
                for arg in &args {
                    let url = resolve_against(&import_base, &arg.to_string());
                    let source = import_policy.load(&url).ok_or_else(|| {
                        swiftforge_js::Error::new(format!(
                            "NetworkError: importScripts({url}) is blocked by the document's policy"
                        ))
                    })?;
                    let program = swiftforge_js::parse(&source).map_err(|e| {
                        swiftforge_js::Error::new(format!("SyntaxError: {url} did not parse: {e}"))
                    })?;
                    it.run_with_this(&program, import_scope.clone())?;
                }
                Ok(Value::Undefined)
            },
        )))),
    );

    // `fetch` under the document's own policy: the same helpers the page's
    // `fetch` uses, so a worker is not a way around CORS or `connect-src`.
    install_fetch(&global, script_url, policy);

    // A worker script reads `self.clients` as often as bare `clients`, and the
    // object it calls `self` is the scope: both spellings must find one value.
    for name in [
        "skipWaiting",
        "registration",
        "clients",
        "console",
        "location",
        "caches",
        "importScripts",
        "fetch",
    ] {
        if let Some(value) = global.borrow().get(name) {
            scope.as_object().borrow_mut().set(name, value);
        }
    }
    let _ = origin;
    scope
}

/// The worker's `console`: every line reaches the page that owns the worker.
struct Console(Value);

impl Console {
    fn new(logs: Arc<Mutex<Vec<String>>>) -> Console {
        let console = Value::object();
        for method in ["log", "warn", "error", "info", "debug"] {
            let lines = logs.clone();
            console.as_object().borrow_mut().set(
                method,
                Value::Function(Rc::new(Function::Native(Box::new(
                    move |_it, _this, args| {
                        let text = args
                            .iter()
                            .map(|value| value.to_string())
                            .collect::<Vec<_>>()
                            .join(" ");
                        lines
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .push(format!("ServiceWorker: {text}"));
                        Ok(Value::Undefined)
                    },
                )))),
            );
        }
        Console(console)
    }
}

/// The origin and base URL a worker's Cache Storage calls belong to.
struct CacheHost {
    origin: Origin,
    document_url: String,
}

impl swiftforge_cache_storage::Host for CacheHost {
    fn origin(&self) -> Option<Origin> {
        Some(self.origin.clone())
    }

    fn document_url(&self) -> String {
        self.document_url.clone()
    }

    fn resolve(&self, url: &str) -> String {
        resolve_against(&self.document_url, url)
    }
}

/// The worker realm's context: every global is defined on the interpreter's own
/// scope, so there is no host object to reach and no DOM to touch.
struct Realm {
    logs: Arc<Mutex<Vec<String>>>,
}

impl Context for Realm {
    fn get_global(&self, _name: &str) -> Option<Value> {
        None
    }

    fn get_prop(&self, _object: &Value, _key: &str) -> Option<Value> {
        None
    }

    fn set_prop(&self, _object: &Value, _key: &str, _value: Value) -> bool {
        false
    }

    fn call_method(
        &self,
        _this: &Value,
        _method: &str,
        _args: Vec<Value>,
    ) -> Option<swiftforge_js::Result<Value>> {
        None
    }

    fn report_error(&self, message: &str) {
        self.logs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(format!("ServiceWorker: {message}"));
    }
}

/// The path of an absolute URL, `?` and `#` dropped, `/` when it has none. The
/// scope rule matches paths only, and a URL parser here would be a dependency
/// for one split.
fn path_of(url: &str) -> String {
    let after_scheme = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    let path = match after_scheme.find('/') {
        Some(i) => &after_scheme[i..],
        None => "/",
    };
    let end = path.find(['?', '#']).unwrap_or(path.len());
    path[..end].to_string()
}
