//! One worker's host process (ADR 0058, D2).
//!
//! The browser starts it, sends the script it already fetched, and offers it
//! controlled requests. The realm lives here, so closing every tab leaves it
//! running: that is what a registration means.
//!
//! Cache Storage is the browser's (ADR 0010), so a `caches` call in the realm is
//! one frame to the browser and one frame back: the host forwards it while the
//! realm waits, and never answers it from memory of its own.

use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};

use swiftforge_cache_storage::Backend;
use swiftforge_ipc::{CacheOp, CacheResult};
use swiftforge_origin::storage::{CacheKey, StoredResponse};
use swiftforge_origin::Origin;
use swiftforge_webapi::worker_host::{Outcome, WorkerHost};
use swiftforge_worker_host::{
    read_frame, write_frame, HostCommand, HostEvent, Outcome as WireOutcome,
};

/// A cache call the realm made: its origin, the operation, and where the answer
/// goes. The realm's thread blocks on the reply; the host's thread answers it.
type CacheCall = (String, CacheOp, mpsc::Sender<CacheResult>);

/// The realm's cache calls, forwarded to the browser over the host's pipe.
struct BrowserCache {
    calls: Mutex<mpsc::Sender<CacheCall>>,
    next: AtomicU64,
}

impl BrowserCache {
    fn call(&self, origin: &Origin, op: CacheOp) -> CacheResult {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let _ = id;
        let (reply, answer) = mpsc::channel();
        let sent = self
            .calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .send((origin.key(), op, reply))
            .is_ok();
        if !sent {
            return CacheResult::Error("UnknownError: the host is gone".to_string());
        }
        answer.recv().unwrap_or_else(|_| {
            CacheResult::Error("UnknownError: the browser did not answer".to_string())
        })
    }
}

fn refused(result: CacheResult) -> String {
    match result {
        CacheResult::Error(why) => why,
        _ => "UnknownError: the browser answered a different operation".to_string(),
    }
}

fn content_type(stored: &StoredResponse) -> String {
    stored
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
        .map(|(_, value)| value.clone())
        .unwrap_or_default()
}

impl Backend for BrowserCache {
    fn open(&self, origin: &Origin, name: &str) -> Result<(), String> {
        match self.call(origin, CacheOp::Open { name: name.to_string() }) {
            CacheResult::Unit => Ok(()),
            other => Err(refused(other)),
        }
    }
    fn put(
        &self,
        origin: &Origin,
        name: &str,
        key: CacheKey,
        response: StoredResponse,
    ) -> Result<(), String> {
        let op = CacheOp::Put {
            name: name.to_string(),
            method: key.method.clone(),
            url: key.url.clone(),
            status: response.status,
            content_type: content_type(&response),
            body: response.body,
        };
        match self.call(origin, op) {
            CacheResult::Unit => Ok(()),
            other => Err(refused(other)),
        }
    }
    fn get(&self, origin: &Origin, name: &str, key: &CacheKey) -> Option<StoredResponse> {
        let op = CacheOp::Match {
            name: name.to_string(),
            method: key.method.clone(),
            url: key.url.clone(),
        };
        match self.call(origin, op) {
            CacheResult::Entry(Some(entry)) => {
                Some(StoredResponse::new(entry.status, &entry.content_type, entry.body))
            }
            _ => None,
        }
    }
    fn delete(&self, origin: &Origin, name: &str, key: &CacheKey) -> Result<bool, String> {
        let op = CacheOp::Delete {
            name: name.to_string(),
            method: key.method.clone(),
            url: key.url.clone(),
        };
        match self.call(origin, op) {
            CacheResult::Bool(removed) => Ok(removed),
            other => Err(refused(other)),
        }
    }
    fn delete_cache(&self, origin: &Origin, name: &str) -> Result<bool, String> {
        let op = CacheOp::DeleteCache {
            name: name.to_string(),
        };
        match self.call(origin, op) {
            CacheResult::Bool(removed) => Ok(removed),
            other => Err(refused(other)),
        }
    }
    fn cache_names(&self, origin: &Origin) -> Vec<String> {
        match self.call(origin, CacheOp::Names) {
            CacheResult::Names(names) => names,
            _ => Vec::new(),
        }
    }
    fn keys(&self, origin: &Origin, name: &str) -> Result<Vec<CacheKey>, String> {
        let op = CacheOp::Keys {
            name: name.to_string(),
        };
        match self.call(origin, op) {
            CacheResult::Keys(keys) => Ok(keys
                .into_iter()
                .map(|(method, url)| CacheKey::new(&method, &url))
                .collect()),
            other => Err(refused(other)),
        }
    }
}

fn outcome(outcome: Outcome) -> WireOutcome {
    match outcome {
        Outcome::Response {
            status,
            content_type,
            body,
        } => WireOutcome::Response {
            status,
            content_type,
            body,
        },
        Outcome::Fallback => WireOutcome::Fallback,
        Outcome::Failed(why) => WireOutcome::Failed(why),
    }
}

fn main() -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();

    let first: Option<HostCommand> = read_frame(&mut input)?;
    let Some(HostCommand::Init {
        script_url,
        scope,
        origin,
        page_url,
        source,
    }) = first
    else {
        write_frame(
            &mut output,
            &HostEvent::Failed("the host needs an Init command first".to_string()),
        )?;
        return Ok(());
    };

    // The realm asks for the browser's store from its own thread; the host's
    // thread forwards each call while it waits for the realm's answer.
    let (calls, cache_calls) = mpsc::channel::<CacheCall>();
    swiftforge_cache_storage::use_shared_backend(Arc::new(BrowserCache {
        calls: Mutex::new(calls),
        next: AtomicU64::new(1),
    }));

    let host = WorkerHost::start(&script_url, source, &scope, &origin, &page_url);
    write_frame(&mut output, &HostEvent::Ready)?;
    for line in host.take_logs() {
        write_frame(&mut output, &HostEvent::Console(line))?;
    }

    let mut next_cache = 1u64;
    while let Some(command) = read_frame(&mut input)? {
        match command {
            HostCommand::Fetch { id, url, method } => {
                let mut pump = || {
                    while let Ok((origin, op, reply)) = cache_calls.try_recv() {
                        let cache_id = next_cache;
                        next_cache += 1;
                        if write_frame(
                            &mut output,
                            &HostEvent::Cache {
                                id: cache_id,
                                origin,
                                op,
                            },
                        )
                        .is_err()
                        {
                            return;
                        }
                        // Nothing else can arrive while the realm waits.
                        loop {
                            match read_frame::<_, HostCommand>(&mut input) {
                                Ok(Some(HostCommand::CacheAnswer { id, result }))
                                    if id == cache_id =>
                                {
                                    let _ = reply.send(result);
                                    break;
                                }
                                Ok(Some(HostCommand::Shutdown)) | Ok(None) | Err(_) => return,
                                Ok(Some(_)) => {}
                            }
                        }
                    }
                };
                let answer = host.fetch(&url, &method, &mut pump);
                drop(pump);
                write_frame(&mut output, &HostEvent::Answer { id, outcome: outcome(answer) })?;
                for line in host.take_logs() {
                    write_frame(&mut output, &HostEvent::Console(line))?;
                }
            }
            HostCommand::CacheAnswer { .. } => {}
            HostCommand::Shutdown => break,
            HostCommand::Init { .. } => {
                write_frame(
                    &mut output,
                    &HostEvent::Failed("this host already started".to_string()),
                )?;
            }
        }
    }
    Ok(())
}
