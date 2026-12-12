//! `Session` — Node, memory and CPU limits, the watchdog, and the resource handler the
//! browser answers fetches with.
//!
//! Split out of `lib.rs` so that file stays under the size limit
//! (`AGENTS.md` rule 6). The behaviour is the one that lived there: these are
//! inherent methods of the same `Session`, which is why an `impl` block lives in
//! more than one module.

use super::*;

impl Session {
    /// Install the broker that answers subresource requests. Until then the
    /// renderer gets `ResourceFailed` and renders without them.
    ///
    /// The handler is called from this document's resource workers, several at
    /// once (ADR 0056, D2), so it must be `Send + Sync`. The pump never calls
    /// it: a slow answer holds a worker, never the tab.
    pub fn set_resource_handler(
        &mut self,
        handler: Box<dyn Fn(&ResourceRequest) -> Result<ResourceReply, String> + Send + Sync>,
    ) {
        let handler: SharedResourceHandler = Arc::from(handler);
        self.resource_handler = Some(handler.clone());
        // The session keeps the limiter it was spawned with: a document that
        // installs a handler here does not get a private six-per-host budget.
        self.resources = Some(crate::resources::ResourcePool::new(
            handler,
            self.resource_limiter.clone(),
        ));
    }

    /// Install the handler that opens live bodies (`Message::OpenStream`): an
    /// event stream the page reads as it arrives.
    ///
    /// It runs on a thread of its own and writes each chunk through its sink,
    /// so a body with no end holds neither the loop nor the pipe.
    pub fn set_stream_handler(&mut self, handler: StreamHandler) {
        self.stream_handler = Some(Arc::from(handler));
    }

    /// Kill the renderer when a limit the browser owns has been crossed;
    /// `true` when a kill happened (the pump's state is no longer this process).

    /// Kill the renderer when a limit the browser owns has been crossed;
    /// `true` when a kill happened (the pump's state is no longer this process).
    pub(crate) fn enforce_limits(&mut self) -> bool {
        // The borrow ends before the kill: `limit_hit` takes `&mut self`.
        let breach = self.host.borrow_mut().limit_breach();
        match breach {
            Some(reason) => {
                self.limit_hit(reason);
                true
            }
            None => false,
        }
    }

    /// Kill a renderer whose writes have piled up past the budget: bytes queued
    /// behind the frame in hand, which is what grows without limit when the peer
    /// stops. Checked on every pump, so an idle tab — where the hang timeout
    /// does not apply — is bounded too, and the kill takes the path the shell
    /// already knows: crash page, then reload.

    /// Kill a renderer whose writes have piled up past the budget: bytes queued
    /// behind the frame in hand, which is what grows without limit when the peer
    /// stops. Checked on every pump, so an idle tab — where the hang timeout
    /// does not apply — is bounded too, and the kill takes the path the shell
    /// already knows: crash page, then reload.
    pub(crate) fn check_backlog(&mut self) -> bool {
        let (pending, budget) = {
            let host = self.host.borrow();
            (host.transport.pending_bytes(), host.limits.max_backlog_bytes)
        };
        if pending <= budget {
            return false;
        }
        self.limit_hit(format!(
            "renderer stopped reading ({:.1} MiB of writes waiting for it)",
            pending as f64 / (1024.0 * 1024.0)
        ));
        true
    }

    /// Whether the renderer has said nothing for its whole hang timeout.

    /// Whether the renderer has said nothing for its whole hang timeout.
    pub(crate) fn watchdog_expired(&self) -> bool {
        let host = self.host.borrow();
        host.last_activity.elapsed() >= host.limits.hang_timeout
    }

    /// A document the renderer was given is still loading and nothing has come
    /// back: silence while an answer is owed means the process is stuck. An
    /// idle tab owes nothing, so it is never killed for being quiet.

    /// A document the renderer was given is still loading and nothing has come
    /// back: silence while an answer is owed means the process is stuck. An
    /// idle tab owes nothing, so it is never killed for being quiet.
    pub(crate) fn check_watchdog(&mut self) -> bool {
        if !matches!(self.state, SessionState::Loading) || !self.watchdog_expired() {
            return false;
        }
        let silence = self.host.borrow().last_activity.elapsed();
        self.limit_hit(format!(
            "renderer stopped responding (nothing for {:.1} s)",
            silence.as_secs_f32()
        ));
        true
    }

    /// A limit was crossed: this is a crash the browser caused, so it takes the
    /// same path as a renderer that died — kill, crash page, reload.

    /// A limit was crossed: this is a crash the browser caused, so it takes the
    /// same path as a renderer that died — kill, crash page, reload.
    pub(crate) fn limit_hit(&mut self, reason: String) {
        self.console.push(("error".into(), reason.clone()));
        let _ = self.host.borrow_mut().kill();
        self.renderer_died(reason);
    }

    /// The renderer is gone, unless this session already knows: the first reason
    /// is the one the user sees, so a limit kill is not relabelled "pipe closed"
    /// by the next read of the dead process.

    /// The renderer is gone, unless this session already knows: the first reason
    /// is the one the user sees, so a limit kill is not relabelled "pipe closed"
    /// by the next read of the dead process.
    pub(crate) fn renderer_gone(&mut self, reason: String) {
        if matches!(self.state, SessionState::Crashed(_)) {
            return;
        }
        self.renderer_died(reason);
    }

}
