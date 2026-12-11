//! One renderer process: its pipe, its sandbox, and the documents it hosts.
//!
//! Split out of `lib.rs` so that file stays under the size limit (`AGENTS.md`
//! rule 6). The behaviour is the one that lived there: sessions share a
//! [`Host`], and when the last one lets go, the process goes too.

use super::*;

/// One renderer process: its pipe, its sandbox, and the documents (targets) it
/// hosts. Sessions share it; when the last one lets go, the process goes too.
pub(crate) struct Host {
    pub(crate) child: Child,
    pub(crate) transport: PipeTransport,
    /// The token this process puts in its shared-memory names.
    pub(crate) token: String,
    next_target: u64,
    /// Targets the browser still has a tab for.
    live: HashSet<u64>,
    /// Messages read off the pipe for a target whose session was not the one
    /// reading. Handed over when that session next pumps.
    inbox: HashMap<u64, VecDeque<Message>>,
    /// No more targets may join: the process is shutting down.
    closed: bool,
    /// What this process may use; set when it was spawned.
    pub(crate) limits: RendererLimits,
    /// When it last said anything, or was last spoken to.
    pub(crate) last_activity: Instant,
    /// A node limit a message already showed to be crossed.
    breach: Option<String>,
    /// Resident memory and CPU time of the child, resampled at most every
    /// [`USAGE_SAMPLE_EVERY`].
    resident: Option<u64>,
    cpu: Option<Duration>,
    /// CPU time when the current document was handed over; `None` until the
    /// first sample after a load establishes it.
    cpu_at_load: Option<Duration>,
    sampled_at: Instant,
}

impl Host {
    pub(crate) fn spawn(command: &RendererCommand) -> Result<Rc<RefCell<Host>>, SessionError> {
        let (child, mut transport) = spawn_child(command)?;
        let token = new_token();
        transport.send(Message::Attach {
            token: token.clone(),
        })?;
        Ok(Rc::new(RefCell::new(Host {
            child,
            transport,
            token,
            next_target: 0,
            live: HashSet::new(),
            inbox: HashMap::new(),
            closed: false,
            limits: command.limits.clone(),
            last_activity: Instant::now(),
            breach: None,
            resident: None,
            cpu: None,
            cpu_at_load: None,
            sampled_at: Instant::now(),
        })))
    }

    /// Add a document to this process and give it its viewport.
    pub(crate) fn attach_target(&mut self, width: u32, height: u32) -> Result<u64, SessionError> {
        let target = self.next_target;
        self.next_target += 1;
        self.live.insert(target);
        self.send(target, Message::Resize { width, height })?;
        Ok(target)
    }

    /// Send a message about `target`. Target 0 stays unscoped, which is the
    /// single-document shape the renderer also speaks on its own.
    pub(crate) fn send(&mut self, target: u64, msg: Message) -> Result<(), SessionError> {
        if target == 0 {
            self.transport.send(msg)?;
        } else {
            self.transport.send(Message::ToTarget {
                target,
                inner: Box::new(msg),
            })?;
        }
        // Being spoken to is progress, and the watchdog measures silence — but
        // only traffic that reached the pipe counts. A frame still waiting for
        // room says nothing about a peer that is not reading, and counting it
        // would let every deferred write push the hang budget forward, keeping
        // a stuck renderer alive for as long as anything kept trying.
        if !self.transport.has_backlog() {
            self.last_activity = Instant::now();
        }
        Ok(())
    }

    pub(crate) fn queue(&mut self, target: u64, msg: Message) {
        self.inbox.entry(target).or_default().push_back(msg);
    }

    pub(crate) fn take(&mut self, target: u64) -> Option<Message> {
        let queue = self.inbox.get_mut(&target)?;
        let msg = queue.pop_front();
        if queue.is_empty() {
            self.inbox.remove(&target);
        }
        msg
    }

    /// Let go of one document. The process keeps serving its other documents;
    /// when this was the last one it is asked to exit.
    pub(crate) fn close_target(&mut self, target: u64) {
        if !self.live.remove(&target) {
            return;
        }
        let _ = self.transport.send(Message::CloseTarget { target });
        if self.live.is_empty() {
            self.closed = true;
            let _ = self.transport.send(Message::Shutdown);
        }
    }

    pub(crate) fn is_dead(&self) -> bool {
        self.closed
    }

    /// Every message proves the renderer is alive; `FrameState` also carries
    /// the node count the browser enforces. The first crossed limit is kept, so
    /// the kill names the limit that was actually hit.
    pub(crate) fn observe(&mut self, msg: &Message) {
        self.last_activity = Instant::now();
        if let Message::FrameState { node_count, .. } = msg {
            if *node_count > self.limits.max_nodes && self.breach.is_none() {
                self.breach = Some(format!(
                    "renderer exceeded its node limit ({node_count} nodes, limit {})",
                    self.limits.max_nodes
                ));
            }
        }
    }

    /// A new document starts a fresh CPU budget: the renderer's CPU time is
    /// measured from here, not from process start.
    pub(crate) fn note_document(&mut self) {
        self.cpu_at_load = process_usage(self.child.id()).map(|usage| usage.cpu);
    }

    /// The first limit this process has crossed, if any. Memory and CPU are
    /// sampled at most every [`USAGE_SAMPLE_EVERY`]: the syscall is cheap, but
    /// not free at frame rate.
    pub(crate) fn limit_breach(&mut self) -> Option<String> {
        if let Some(reason) = self.breach.take() {
            return Some(reason);
        }
        if self.resident.is_none() || self.sampled_at.elapsed() >= USAGE_SAMPLE_EVERY {
            self.sampled_at = Instant::now();
            if let Some(usage) = process_usage(self.child.id()) {
                self.resident = Some(usage.resident);
                self.cpu = Some(usage.cpu);
            }
        }
        if let Some(bytes) = self.resident.filter(|b| *b > self.limits.max_memory_bytes) {
            return Some(format!(
                "renderer exceeded its memory limit ({} MiB, limit {} MiB)",
                bytes / (1024 * 1024),
                self.limits.max_memory_bytes / (1024 * 1024)
            ));
        }
        if self.cpu_at_load.is_none() {
            self.cpu_at_load = self.cpu;
        }
        if let (Some(cpu), Some(base)) = (self.cpu, self.cpu_at_load) {
            let used = cpu.saturating_sub(base);
            if used > self.limits.max_cpu_time {
                return Some(format!(
                    "renderer exceeded its CPU budget ({:.1} s, limit {:.1} s)",
                    used.as_secs_f32(),
                    self.limits.max_cpu_time.as_secs_f32()
                ));
            }
        }
        None
    }

    /// The process died: no tab may join it again, even if some sessions have
    /// not noticed yet.
    pub(crate) fn mark_dead(&mut self) {
        self.closed = true;
    }

    pub(crate) fn kill(&mut self) -> io::Result<()> {
        self.closed = true;
        self.child.kill()?;
        let _ = self.child.wait();
        Ok(())
    }

    pub(crate) fn exited(&mut self) -> io::Result<Option<std::process::ExitStatus>> {
        self.child.try_wait()
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        // The last session let go: ask the renderer to leave, then make sure it
        // did. A process that ignores `Shutdown` is killed.
        let _ = self.transport.send(Message::Shutdown);
        let deadline = Instant::now() + Duration::from_millis(200);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
