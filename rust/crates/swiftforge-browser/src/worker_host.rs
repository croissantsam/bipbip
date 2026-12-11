//! The browser's side of a worker host: one process per origin (ADR 0058, D2).
//!
//! The realm lives in a process of its own, so it outlives every tab that used
//! it. The browser spawns the host, fetches the worker's script for it, and
//! offers every controlled request to it before the network. A host that is
//! missing, slow or dead changes nothing: the request goes to the network.
//!
//! The reader thread routes each answer to the request that is waiting for it;
//! the browser's own loop never blocks on a host.

use std::cell::{Cell, RefCell};
use std::time::Duration;
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

use swiftforge_origin::service_worker::ServiceWorkerStore;
use swiftforge_origin::Origin;
use swiftforge_worker_host::{
    read_frame, write_frame, HostCommand, HostEvent, Outcome as WireOutcome,
};

use crate::cache_storage::CacheStore;
use crate::service_workers::{FetchAnswer, FetchInterceptor};

/// Every worker host this browser owns, one per origin. Kept by the browser,
/// not by a tab: that is what makes the worker survive a closed tab.
pub struct WorkerHosts {
    store: Arc<ServiceWorkerStore>,
    /// The host binary this registry starts. The browser decides where it is;
    /// the bundle puts it beside the renderer.
    program: PathBuf,
    /// The one store a page and its worker share (ADR 0010).
    cache: Arc<CacheStore>,
    hosts: RefCell<HashMap<String, Rc<HostProcess>>>,
    /// Ids for navigations, apart from the subresource ids the session hands
    /// out, so a document and a script never share one.
    next_document: Cell<u64>,
}

impl WorkerHosts {
    /// A registry that starts `program` for each origin it needs (ADR 0058, D2).
    /// One registry per browser: the caller keeps it, not a tab.
    pub fn with_program(
        store: Arc<ServiceWorkerStore>,
        program: PathBuf,
        cache: Arc<CacheStore>,
    ) -> Rc<WorkerHosts> {
        Rc::new(WorkerHosts {
            store,
            program,
            cache,
            hosts: RefCell::new(HashMap::new()),
            next_document: Cell::new(1 << 32),
        })
    }

    /// A registry for `SF_WORKER_HOST_BIN`, or none when it is not set.
    pub fn new(store: Arc<ServiceWorkerStore>) -> Option<Rc<WorkerHosts>> {
        let program = PathBuf::from(std::env::var("SF_WORKER_HOST_BIN").ok()?);
        program
            .is_file()
            .then(|| Self::with_program(store, program, CacheStore::new()))
    }

    /// How many origins have a host process right now (diagnostics and tests).
    pub fn running(&self) -> usize {
        self.hosts.borrow().len()
    }

    /// The worker's answer for a document `url`, when a host answers for it.
    ///
    /// `None` means no registration controls the URL, or no host could start;
    /// then the caller uses its own path. `Some(Fallback)` means the worker
    /// declined and the network must serve the document.
    pub fn document(&self, origin: &Origin, url: &str) -> Option<FetchAnswer> {
        let host = self.answer_for(origin, url)?;
        let id = self.next_document.get();
        self.next_document.set(id + 1);
        let answers = host.start_fetch(id, url);
        match answers.recv_timeout(Duration::from_secs(5)) {
            Ok(answer) => Some(answer),
            // A host that missed its deadline is a request the network serves.
            Err(_) => Some(FetchAnswer::Fallback),
        }
    }

    /// The host that answers for `url`, when a registration controls it.
    fn answer_for(&self, origin: &Origin, url: &str) -> Option<Rc<HostProcess>> {
        let registration = self.store.controller_for(origin, url)?;
        if let Some(host) = self.hosts.borrow().get(&origin.key()) {
            if host.alive() {
                return Some(host.clone());
            }
        }
        let host = HostProcess::spawn(
            &self.program,
            &registration.script_url,
            &registration.scope,
            origin,
            self.cache.clone(),
        )?;
        self.hosts
            .borrow_mut()
            .insert(origin.key(), host.clone());
        Some(host)
    }
}

impl FetchInterceptor for WorkerHosts {
    fn start_fetch_event(&self, id: u64, origin: &Origin, url: &str) -> Receiver<FetchAnswer> {
        match self.answer_for(origin, url) {
            Some(host) => host.start_fetch(id, url),
            // No host, or one that could not start: the network answers now.
            None => channel().1,
        }
    }
}

/// One host process and the channel the answers travel on.
struct HostProcess {
    child: RefCell<Child>,
    /// The host's stdin, shared with the reader thread: it answers a cache call
    /// while the request that made it is still waiting.
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    /// Events the reader thread received, by fetch id. Shared with that thread.
    waiting: Arc<Mutex<HashMap<u64, Sender<FetchAnswer>>>>,
    alive: Arc<std::sync::atomic::AtomicBool>,
}

impl HostProcess {
    /// Spawn the host for a registration, hand it the script the browser fetched,
    /// and wait for `Ready`.
    fn spawn(
        program: &std::path::Path,
        script_url: &str,
        scope: &str,
        origin: &Origin,
        cache: Arc<CacheStore>,
    ) -> Option<Rc<HostProcess>> {
        // The script load is the browser's: the host is sandboxed and has no
        // network of its own to fetch it with.
        let fetcher = swiftforge_net::UreqFetcher::new();
        let response = swiftforge_net::Fetcher::fetch(
            &fetcher,
            script_url,
            swiftforge_net::RedirectPolicy::default(),
        )
        .ok()?;
        let source = response.into_resource().text();

        let mut child = Command::new(program)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .ok()?;
        let stdout = child.stdout.take()?;
        let mut stdin = child.stdin.take()?;
        write_frame(
            &mut stdin,
            &HostCommand::Init {
                script_url: script_url.to_string(),
                scope: scope.to_string(),
                origin: origin.key(),
                page_url: format!("{}/", origin.key()),
                source,
            },
        )
        .ok()?;
        let stdin = Arc::new(Mutex::new(Some(stdin)));

        let waiting: Arc<Mutex<HashMap<u64, Sender<FetchAnswer>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let pending = waiting.clone();
        let alive = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let running = alive.clone();
        let answers_to = stdin.clone();
        let store = cache.clone();
        std::thread::Builder::new()
            .name("swiftforge-worker-host-reader".to_string())
            .spawn(move || {
                let mut reader = std::io::BufReader::new(stdout);
                loop {
                    match read_frame::<_, HostEvent>(&mut reader) {
                        Ok(Some(HostEvent::Answer { id, outcome })) => {
                            if let Some(sender) = pending
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .remove(&id)
                            {
                                let _ = sender.send(answer(outcome));
                            }
                        }
                        Ok(Some(HostEvent::Cache { id, origin, op })) => {
                            let origin = Origin::from_page_url(&origin);
                            let result = store.apply(&origin, &op);
                            let mut out = answers_to.lock().unwrap_or_else(|e| e.into_inner());
                            if let Some(out) = out.as_mut() {
                                let _ = write_frame(
                                    out,
                                    &swiftforge_worker_host::HostCommand::CacheAnswer { id, result },
                                );
                            }
                        }
                        Ok(Some(HostEvent::Failed(_))) | Ok(None) | Err(_) => break,
                        Ok(Some(_)) => {}
                    }
                }
                running.store(false, std::sync::atomic::Ordering::Relaxed);
            })
            .ok()?;

        Some(Rc::new(HostProcess {
            child: RefCell::new(child),
            stdin,
            waiting,
            alive,
        }))
    }

    fn alive(&self) -> bool {
        self.alive.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn start_fetch(&self, id: u64, url: &str) -> Receiver<FetchAnswer> {
        let (sender, answers) = channel();
        self.waiting
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, sender);
        let event = HostCommand::Fetch {
            id,
            url: url.to_string(),
            method: "GET".to_string(),
        };
        let mut stdin = self.stdin.lock().unwrap_or_else(|e| e.into_inner());
        let sent = match stdin.as_mut() {
            Some(stdin) => write_frame(stdin, &event).is_ok(),
            None => false,
        };
        if !sent {
            self.waiting
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
        }
        answers
    }
}

impl Drop for HostProcess {
    fn drop(&mut self) {
        let stdin = self.stdin.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(mut stdin) = stdin {
            let _ = write_frame(&mut stdin, &HostCommand::Shutdown);
        }
        let _ = self.child.borrow_mut().kill();
    }
}

fn answer(outcome: WireOutcome) -> FetchAnswer {
    match outcome {
        WireOutcome::Response {
            status,
            content_type,
            body,
        } => FetchAnswer::Response {
            status,
            content_type,
            body,
        },
        WireOutcome::Fallback => FetchAnswer::Fallback,
        WireOutcome::Failed(why) => FetchAnswer::Failed(why),
    }
}
