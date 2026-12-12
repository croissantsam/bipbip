//! `Session` — Creating a session, turning features on, and the state the shell reads back.
//!
//! Split out of `lib.rs` so that file stays under the size limit
//! (`AGENTS.md` rule 6). The behaviour is the one that lived there: these are
//! inherent methods of the same `Session`, which is why an `impl` block lives in
//! more than one module.

use super::*;

impl Session {
    /// Spawn a renderer process and give it this document.
    pub fn spawn(command: RendererCommand) -> Result<Self, SessionError> {
        let host = Host::spawn(&command)?;
        let target = host
            .borrow_mut()
            .attach_target(command.width, command.height)?;
        let mut session = Session {
            cache_store: None,
            command,
            host,
            target,
            last_document: None,
            next_query: 1,
            permissions: Vec::new(),
            permissions_shown: 0,
            notifications: Vec::new(),
            notifications_shown: 0,
            media_demands: Vec::new(),
            frame: None,
            base: None,
            children: HashMap::new(),
            focused_child: None,
            state: SessionState::Idle,
            stopped: false,
            console: Vec::new(),
            info: None,
            #[cfg(unix)]
            shared: None,
            shared_frames: false,
            damage: Vec::new(),
            damage_shift: 0,
            frames: 0,
            site: None,
            crash_page: false,
            crashed_url: None,
            crash_reason: None,
            committed: None,
            referrer_policy: None,
            resource_handler: None,
            stream_handler: None,
            streams: Vec::new(),
            resource_limiter: Some(std::sync::Arc::new(crate::resources::HostLimiter::new())),
            resources: None,
            frame_loader: None,
            color_scheme: None,
            history: Vec::new(),
            frame_depth: 0,
            ancestors: Vec::new(),
            service_workers: crate::service_workers::ServiceWorkers::default(),
        };
        // A controlled request is answered by the worker this renderer runs, so
        // the browser sends it a fetch event and keeps pumping (ADR 0058, D6).
        // Without a store nothing is intercepted, so a session with no worker
        // costs nothing.
        let host = session.host.clone();
        let target = session.target;
        session
            .service_workers
            .set_renderer_host(Rc::new(move |msg| host.borrow_mut().send(target, msg)));
        Ok(session)
    }

    /// Load frame documents for cross-site `<iframe>`s through this callback,
    /// and turn out-of-process frames on for this document. Without it, frames
    /// of other sites stay in this renderer (the default).
    pub fn set_frame_loader(
        &mut self,
        loader: Box<dyn FnMut(&FrameRequest) -> Result<(String, ResourceReply), String>>,
    ) {
        self.frame_loader = Some(Rc::new(RefCell::new(loader)));
    }

    /// Turn isolation back off: cross-site frames stay in this document's own
    /// renderer again. Applies to documents loaded after the call.

    /// Turn isolation back off: cross-site frames stay in this document's own
    /// renderer again. Applies to documents loaded after the call.
    pub fn clear_frame_loader(&mut self) {
        self.frame_loader = None;
    }

    /// Tell the renderer which colour scheme the host uses, so
    /// `prefers-color-scheme` and `matchMedia` answer for the system theme. The
    /// preference is kept and sent with every later document, because a target
    /// may move to a renderer process that has not heard it.

    /// Tell the renderer which colour scheme the host uses, so
    /// `prefers-color-scheme` and `matchMedia` answer for the system theme. The
    /// preference is kept and sent with every later document, because a target
    /// may move to a renderer process that has not heard it.
    pub fn set_color_scheme(&mut self, dark: bool) -> Result<(), SessionError> {
        self.color_scheme = Some(dark);
        self.send(Message::SetColorScheme { dark })
    }

    /// Tell the renderer what this tab's session visited, so the document's
    /// `:visited` rules match those links. The list is kept and sent with every
    /// later document, because a target may move to a renderer that has not
    /// heard it.
    pub fn set_history(&mut self, urls: &[String]) -> Result<(), SessionError> {
        self.history = urls.to_vec();
        self.send(Message::SetHistory {
            urls: urls.to_vec(),
        })
    }

    /// Give this browser its service worker registry. Every tab of the browser
    /// gets the same store, so a registration made in one tab controls a
    /// document another tab loads later (ADR 0058, D5).
    pub fn set_service_worker_store(
        &mut self,
        store: std::sync::Arc<swiftforge_origin::service_worker::ServiceWorkerStore>,
    ) {
        self.service_workers.set_store(store);
    }

    /// The registry this browser owns, when one was installed.
    pub fn service_worker_store(
        &self,
    ) -> Option<std::sync::Arc<swiftforge_origin::service_worker::ServiceWorkerStore>> {
        self.service_workers.store()
    }

    /// Answer controlled requests from the worker host processes this browser
    /// owns, one per origin (ADR 0058, D2). A host outlives every tab, so a
    /// worker keeps answering after the document that registered it is gone.
    /// Give this browser one Cache Storage, so a page and the worker that
    /// answers for it see the same entries whichever processes they run in
    /// (ADR 0010, ADR 0058). Without this call a page's `caches` is refused.
    pub fn set_cache_store(&mut self, store: std::sync::Arc<crate::cache_storage::CacheStore>) {
        self.cache_store = Some(store);
    }

    pub fn set_worker_hosts(&mut self, hosts: std::rc::Rc<crate::worker_host::WorkerHosts>) {
        self.service_workers.set_interceptor(hosts);
        // The renderer must stop starting a realm of its own: one worker, one
        // realm, in the host (ADR 0058, D2). A renderer that never hears this
        // keeps its realm, which is the fallback when no host is installed.
        let _ = self.send(swiftforge_ipc::Message::ServiceWorkerHosted { hosted: true });
    }

    /// Install the worker host that answers a controlled request (ADR 0058,
    /// D6). Without one, every request reaches the network.
    pub fn set_fetch_interceptor(
        &mut self,
        interceptor: std::rc::Rc<dyn crate::service_workers::FetchInterceptor>,
    ) {
        self.service_workers.set_interceptor(interceptor);
    }

    /// Set how long a worker has to answer a `fetch` event before the network
    /// takes the request. The default is five seconds (ADR 0058, D6).
    pub fn set_fetch_deadline(&mut self, deadline: std::time::Duration) {
        self.service_workers.set_deadline(deadline);
    }

    /// The processes rendering this document's isolated frames, so a test (or a
    /// task manager) can tell them apart from this document's process.

    /// The processes rendering this document's isolated frames, so a test (or a
    /// task manager) can tell them apart from this document's process.
    pub fn child_pids(&self) -> Vec<u32> {
        self.children.values().map(|child| child.session.pid()).collect()
    }

    /// How many isolated frames are composited over this document.

    /// How many isolated frames are composited over this document.
    pub fn child_frame_count(&self) -> usize {
        self.children.len()
    }

    /// How many isolated frames have a process but have not painted yet, so an
    /// embedder can wait for a complete first frame instead of showing holes.

    /// How many isolated frames have a process but have not painted yet, so an
    /// embedder can wait for a complete first frame instead of showing holes.
    pub fn pending_child_frames(&self) -> usize {
        self.children
            .values()
            .filter(|child| child.session.frame().is_none())
            .count()
    }

    /// Hand a document to the renderer. The caller fetched it; the renderer
    /// only renders it.

    /// Whether the frame on screen is the crash page.
    pub fn is_crash_page(&self) -> bool {
        self.crash_page
    }

    /// The URL the crash page stands in for, while it is showing.

    /// The URL the crash page stands in for, while it is showing.
    pub fn crashed_url(&self) -> Option<&str> {
        self.crashed_url.as_deref()
    }

    /// Why the renderer was killed, while the crash page is showing: a limit
    /// the browser enforced, a crash or a hang. `None` once a new document is
    /// handed over.

    /// Why the renderer was killed, while the crash page is showing: a limit
    /// the browser enforced, a crash or a hang. `None` once a new document is
    /// handed over.
    pub fn crash_reason(&self) -> Option<&str> {
        self.crash_reason.as_deref()
    }


    /// The site whose renderer process this document lives in, if it has
    /// loaded anything yet.

    /// The site whose renderer process this document lives in, if it has
    /// loaded anything yet.
    pub fn site(&self) -> Option<&str> {
        self.site.as_deref()
    }

    /// Process incoming messages for up to `timeout`, returning the frame when
    /// the renderer reports one. A dead renderer sets [`Self::state`] to
    /// `Crashed` and returns `Ok(None)`.

    pub fn state(&self) -> &SessionState {
        &self.state
    }

    pub fn frame(&self) -> Option<&Frame> {
        self.frame.as_ref()
    }

    /// Rects the last shared frame reported as changed; empty means the pixels
    /// were identical to the previous frame.

    /// Rects the last shared frame reported as changed; empty means the pixels
    /// were identical to the previous frame.
    pub fn last_damage(&self) -> &[Rect] {
        &self.damage
    }

    /// How far the last frame scrolled, in device pixels (negative moves the
    /// content up). A host that patches `last_damage()` must move the pixels it
    /// shows by this much first, or the band lands at the old offset.

    /// How far the last frame scrolled, in device pixels (negative moves the
    /// content up). A host that patches `last_damage()` must move the pixels it
    /// shows by this much first, or the band lands at the old offset.
    pub fn last_damage_shift(&self) -> i32 {
        self.damage_shift
    }

    /// Whether the last frame arrived through shared memory rather than being
    /// copied over the pipe.

    /// Whether the last frame arrived through shared memory rather than being
    /// copied over the pipe.
    pub fn shared_frames(&self) -> bool {
        self.shared_frames
    }

    /// The latest per-frame state, as reported with the last frame.

    /// The latest per-frame state, as reported with the last frame.
    pub fn cached_state(&self) -> Option<FrameInfo> {
        self.info
    }

    /// Scroll offset from the last frame (no round-trip).

    /// Scroll offset from the last frame (no round-trip).
    pub fn scroll_y(&self) -> f32 {
        self.info.map_or(0.0, |i| i.scroll_y)
    }

    /// Content height from the last frame (no round-trip).

    /// Content height from the last frame (no round-trip).
    pub fn content_height(&self) -> f32 {
        self.info.map_or(0.0, |i| i.content_height)
    }

    /// Whether the last frame had a running animation (no round-trip).

    /// Whether the last frame had a running animation (no round-trip).
    pub fn has_animations(&self) -> bool {
        self.info.is_some_and(|i| i.has_animations)
    }

    /// DOM node count from the last frame (no round-trip).

    /// DOM node count from the last frame (no round-trip).
    pub fn node_count(&self) -> usize {
        self.info.map_or(0, |i| i.node_count as usize)
    }

    /// Display-item count from the last frame (no round-trip).

    /// Display-item count from the last frame (no round-trip).
    pub fn display_items(&self) -> usize {
        self.info.map_or(0, |i| i.display_items as usize)
    }

    /// Console output forwarded by the renderer, as `(level, text)`.

    /// Console output forwarded by the renderer, as `(level, text)`.
    pub fn console(&self) -> &[(String, String)] {
        &self.console
    }

    /// URL of the document the renderer committed, once it has.

    /// URL of the document the renderer committed, once it has.
    pub fn committed_url(&self) -> Option<&str> {
        self.committed.as_deref()
    }

    /// The renderer process this document lives in. Two tabs of one site report
    /// the same pid; that is what sharing a process means.

    /// The renderer process this document lives in. Two tabs of one site report
    /// the same pid; that is what sharing a process means.
    pub fn pid(&self) -> u32 {
        self.host.borrow().child.id()
    }

    /// Resize the renderer's viewport. The next frame is drawn at the new size.

    /// Resize the renderer's viewport. The next frame is drawn at the new size.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), SessionError> {
        self.command.width = width;
        self.command.height = height;
        self.send(Message::Resize { width, height })?;
        Ok(())
    }

    /// Kill the renderer process. Every document in it dies — the tabs that
    /// shared it recover on their next pump. Closing one tab uses
    /// [`Self::close`] instead.

    /// Kill the renderer process. Every document in it dies — the tabs that
    /// shared it recover on their next pump. Closing one tab uses
    /// [`Self::close`] instead.
    pub fn kill(&mut self) -> Result<(), SessionError> {
        self.drop_children();
        self.host.borrow_mut().kill()?;
        self.state = SessionState::Crashed("renderer killed".into());
        Ok(())
    }

    /// Let go of this document without disturbing other tabs of the site; the
    /// process exits when this was its last document.

    /// Let go of this document without disturbing other tabs of the site; the
    /// process exits when this was its last document.
    pub fn close(&mut self) {
        if matches!(self.state, SessionState::Crashed(_)) {
            return;
        }
        self.drop_children();
        self.cancel_resources();
        self.release_target();
    }

    /// Replace a crashed renderer and reload the last document. This is what a
    /// crash page's "Reload" does; the browser process is untouched.

    /// Replace a crashed renderer and reload the last document. This is what a
    /// crash page's "Reload" does; the browser process is untouched.
    pub fn reload(&mut self) -> Result<(), SessionError> {
        self.start_renderer()?;
        self.crash_page = false;
        self.crashed_url = None;
        match self.last_document.clone() {
            Some((url, body, headers)) => self.load_with_headers(&url, &body, headers),
            None => {
                self.state = SessionState::Idle;
                Ok(())
            }
        }
    }

    /// Ask the renderer to shut down cleanly.

    /// Ask the renderer to shut down cleanly.
    pub fn shutdown(&mut self) -> Result<(), SessionError> {
        self.release_target();
        Ok(())
    }

}
