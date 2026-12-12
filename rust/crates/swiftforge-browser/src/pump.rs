//! `Session` — The message loop: one message at a time, and the frame it may produce.
//!
//! Split out of `lib.rs` so that file stays under the size limit
//! (`AGENTS.md` rule 6). The behaviour is the one that lived there: these are
//! inherent methods of the same `Session`, which is why an `impl` block lives in
//! more than one module.

use super::*;

impl Session {
    /// Process incoming messages for up to `timeout`, returning the frame when
    /// the renderer reports one. A dead renderer sets [`Self::state`] to
    /// `Crashed` and returns `Ok(None)`.
    pub fn pump(&mut self, timeout: Duration) -> Result<Option<Frame>, SessionError> {
        let deadline = Instant::now() + timeout;
        let seen = self.frames;
        loop {
            // The browser owns the limits: check them before waiting on a
            // renderer that may already be over one, or stuck. A kill starts a
            // new process, so this pump ends here rather than reading the dead
            // one's pipe (which would overwrite the reason with "pipe closed").
            if self.enforce_limits() || self.check_backlog() || self.check_watchdog() {
                return Ok(None);
            }
            // A worker's answer, or its deadline, is a message on its way to
            // the renderer: never a reason to wait (ADR 0058, D6).
            self.pump_service_worker_fetches()?;
            // Finished subresources go out here, on the pump's thread: a
            // worker never writes on the renderer's pipe (ADR 0056, D2).
            self.pump_resources()?;
            // The same for the bytes of a live body: a stream's reader thread
            // queues chunks and never writes on the pipe.
            self.pump_streams()?;
            // A child frame can change the composited result without the parent
            // renderer sending anything.
            self.pump_children();
            if self.frames > seen {
                if let (SessionState::Idle, Some(frame)) = (&self.state, &self.frame) {
                    return Ok(Some(frame.clone()));
                }
            }
            match self.next_message() {
                Ok(Some(msg)) => {
                    self.handle(msg)?;
                    // A request handled above may already have an answer.
                    self.pump_resources()?;
                    self.pump_streams()?;
                    self.pump_children();
                    // Only pixels count: a freshly handled `FrameState` must not
                    // hand back the frame the caller already has.
                    if self.frames > seen {
                        if let (SessionState::Idle, Some(frame)) = (&self.state, &self.frame) {
                            return Ok(Some(frame.clone()));
                        }
                    }
                }
                Ok(None) => {
                    let exited = self.host.borrow_mut().exited()?;
                    if let Some(status) = exited {
                        self.renderer_gone(format!("renderer exited: {status}"));
                        return Ok(None);
                    }
                    if Instant::now() >= deadline {
                        return Ok(None);
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(SessionError::Ipc(IpcError::Disconnected)) => {
                    self.renderer_gone("renderer pipe closed".into());
                    return Ok(None);
                }
                Err(err) => return Err(err),
            }
        }
    }

    /// A cheap liveness check for a tab nobody is touching.
    ///
    /// Loading, querying and scrolling already pump the renderer, so they
    /// notice a death on their own. An idle tab does none of those: without
    /// this, a renderer that dies while the user is reading goes unnoticed
    /// until the next click or reload. This is a single non-blocking pass —
    /// whatever the renderer has already sent, the OS's word on the child and
    /// the browser-owned limits — with no wait, no layout and no frame. `true`
    /// means the session learned something (the renderer is gone, a limit was
    /// crossed, the crash page painted), so a caller only re-reads its state
    /// when there is news.

    /// A cheap liveness check for a tab nobody is touching.
    ///
    /// Loading, querying and scrolling already pump the renderer, so they
    /// notice a death on their own. An idle tab does none of those: without
    /// this, a renderer that dies while the user is reading goes unnoticed
    /// until the next click or reload. This is a single non-blocking pass —
    /// whatever the renderer has already sent, the OS's word on the child and
    /// the browser-owned limits — with no wait, no layout and no frame. `true`
    /// means the session learned something (the renderer is gone, a limit was
    /// crossed, the crash page painted), so a caller only re-reads its state
    /// when there is news.
    pub fn poll_idle(&mut self) -> Result<bool, SessionError> {
        let before = self.state.clone();
        self.pump(Duration::ZERO)?;
        Ok(self.state != before)
    }

    /// The next message that belongs to this tab. A message another tab of the
    /// same process was supposed to read is queued for it rather than handled
    /// here: frames must never cross tabs.

    /// The next message that belongs to this tab. A message another tab of the
    /// same process was supposed to read is queued for it rather than handled
    /// here: frames must never cross tabs.
    pub(crate) fn next_message(&mut self) -> Result<Option<Message>, SessionError> {
        if let Some(msg) = self.host.borrow_mut().take(self.target) {
            return Ok(Some(msg));
        }
        loop {
            let next = self.host.borrow_mut().transport.try_recv()?;
            let Some(msg) = next else {
                return Ok(None);
            };
            self.host.borrow_mut().observe(&msg);
            match msg {
                Message::FromTarget { target, inner } => {
                    if target == self.target {
                        return Ok(Some(*inner));
                    }
                    self.host.borrow_mut().queue(target, *inner);
                }
                Message::ToTarget { target, inner } => {
                    self.console.push((
                        "error".into(),
                        format!(
                            "renderer sent a browser-only message ({}) for target {target}",
                            inner.name()
                        ),
                    ));
                }
                other => {
                    if self.target == 0 {
                        return Ok(Some(other));
                    }
                    // An unscoped reply belongs to the first document, which is
                    // the only one that is never enveloped.
                    self.host.borrow_mut().queue(0, other);
                }
            }
        }
    }

    /// The prompts this document raised and nobody has answered yet.
    pub fn permissions(&self) -> &[PermissionPrompt] {
        &self.permissions
    }

    /// The prompts the embedder has not seen yet, marking them shown.
    ///
    /// A shown prompt stays answerable: it leaves the list only when the user's
    /// answer is sent, so an id cannot settle twice and a prompt is never
    /// handed out twice.
    pub fn take_permissions(&mut self) -> Vec<PermissionPrompt> {
        let fresh = self.permissions[self.permissions_shown..].to_vec();
        self.permissions_shown = self.permissions.len();
        fresh
    }

    /// The granted notifications this document showed and the embedder has not
    /// collected yet.
    pub fn take_notifications(&mut self) -> Vec<DeliveredNotification> {
        let fresh = self.notifications[self.notifications_shown..].to_vec();
        self.notifications_shown = self.notifications.len();
        fresh
    }

    /// The media elements whose page read a picture since the last call, as
    /// node ids. The shell lends one for each (ADR 0077).
    pub fn take_media_demands(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.media_demands)
    }

    /// Send the user's answer for `request_id` to the renderer. Answers `false`
    /// when no prompt with that id waits, so an id answered twice settles
    /// nothing and is not forwarded.
    pub fn answer_permission(
        &mut self,
        request_id: u64,
        granted: bool,
        payload: Option<String>,
    ) -> bool {
        let waiting = self.permissions.iter().any(|p| p.request_id == request_id);
        if !waiting {
            return false;
        }
        self.permissions.retain(|p| p.request_id != request_id);
        self.permissions_shown = self.permissions_shown.min(self.permissions.len());
        self.send(Message::PermissionAnswer {
            request_id,
            granted,
            payload,
        })
        .is_ok()
    }

    pub(crate) fn send(&mut self, msg: Message) -> Result<(), SessionError> {
        let target = self.target;
        self.host.borrow_mut().send(target, msg)
    }

    /// Answer a request from the network, through the resource handler.
    ///
    /// Used when no worker controls the request, when the worker declined, and
    /// when it missed its deadline (ADR 0058, D6). The request goes to a worker
    /// and this returns at once; [`Self::pump_resources`] sends the answer
    /// (ADR 0056, D2).
    pub(crate) fn answer_from_network(
        &mut self,
        request_id: u64,
        request: &ResourceRequest,
    ) -> Result<(), SessionError> {
        match self.resources.as_mut() {
            Some(pool) => {
                pool.enqueue(request_id, request.clone());
                Ok(())
            }
            None => self.send(Message::ResourceFailed {
                request_id,
                reason: "no resource handler".to_string(),
            }),
        }
    }

    pub(crate) fn handle(&mut self, msg: Message) -> Result<(), SessionError> {
        // A stopped document was told to let the page go, but a frame it had
        // already sent can still be on the pipe. It is not the tab's frame: the
        // tab keeps what it had until a new document commits (ADR 0054).
        if self.arrived_after_stop(&msg) {
            return Ok(());
        }
        // A page's cache call is this browser's own store, so it is answered
        // here, never forwarded to a document (ADR 0010).
        if let Message::CacheRequest {
            request_id,
            origin,
            op,
        } = &msg
        {
            let origin = swiftforge_origin::Origin::from_page_url(origin);
            let result = match self.cache_store.as_ref() {
                Some(store) => store.apply(&origin, op),
                None => swiftforge_ipc::CacheResult::Error(
                    "UnknownError: this browser has no cache store".to_string(),
                ),
            };
            return self.send(Message::CacheAnswer {
                request_id: *request_id,
                result,
            });
        }
        // The service worker registry is this browser's own state, so its verbs
        // are answered before the document's messages (ADR 0058, D5).
        if let Some(answer) = self.service_workers.handle(&msg) {
            return self.send(answer);
        }
        match msg {
            Message::Frame {
                width,
                height,
                rgba,
                text_runs,
            } => {
                // A whole frame arrived over the pipe: every pixel is new, and
                // nothing scrolled. Saying so keeps the host from patching a
                // rect list left over from the frame before it.
                self.damage = vec![full_damage(width, height)];
                self.damage_shift = 0;
                self.base = Some(BaseFrame {
                    width,
                    height,
                    rgba,
                    text_runs,
                });
                self.state = SessionState::Idle;
                self.recomposite(true);
            }
            Message::FrameBoxes { boxes } => self.sync_children(&boxes),
            #[cfg(unix)]
            Message::FrameBufferReady {
                name,
                width,
                height,
            } => {
                // Only this session's own objects are mapped: the token is
                // issued by us, over the pipe, and never appears in argv or the
                // environment where another process could read it. The target
                // keeps the other tabs of this process out of our buffer.
                let owner = {
                    let host = self.host.borrow();
                    buffer_owner(&host.token, &name)
                };
                if owner.map(|(target, _)| target) != Some(self.target) {
                    self.console.push((
                        "error".into(),
                        format!("ignored a shared buffer this session did not create: {name}"),
                    ));
                    return Ok(());
                }
                let len = (width as usize) * (height as usize) * 4;
                match swiftforge_ipc::shm::SharedRegion::open(&name, len) {
                    Ok(region) => {
                        self.shared = Some(SharedFrame {
                            region,
                            width,
                            height,
                        })
                    }
                    Err(err) => self.console.push((
                        "error".into(),
                        format!("shared frame buffer {name}: {err}"),
                    )),
                }
            }
            #[cfg(unix)]
            Message::FrameShared {
                width,
                height,
                damage,
                shift,
                text_runs,
            } => {
                let patched = match &self.shared {
                    Some(shared) if shared.width == width && shared.height == height => {
                        let source = shared.region.as_slice();
                        let fresh = self.base.as_ref().map_or(true, |base| {
                            base.width != width || base.height != height
                        });
                        if fresh {
                            let mut rgba = vec![0u8; (width as usize) * (height as usize) * 4];
                            for rect in &damage {
                                copy_rect(source, &mut rgba, width, *rect);
                            }
                            self.base = Some(BaseFrame {
                                width,
                                height,
                                rgba,
                                text_runs,
                            });
                        } else if let Some(base) = self.base.as_mut() {
                            // A scroll first moves our own pixels, then the
                            // damaged bands are restamped from the buffer.
                            if shift != 0 {
                                shift_rows(&mut base.rgba, width, height, shift);
                            }
                            // Only the damaged rects are patched: an empty list
                            // means the pixels are unchanged.
                            for rect in &damage {
                                copy_rect(source, &mut base.rgba, width, *rect);
                            }
                            base.text_runs = text_runs;
                        }
                        self.damage = damage.clone();
                        self.damage_shift = shift;
                        self.shared_frames = true;
                        true
                    }
                    _ => false,
                };
                if patched {
                    self.state = SessionState::Idle;
                    // Child frames are composited over the patched pixels.
                    self.recomposite(true);
                }
            }
            Message::DidCommit {
                url,
                referrer_policy,
                ..
            } => {
                // The address bar moves when a document commits, not when its
                // load starts (ADR 0054): a slow or stopped load keeps the
                // address of the page on screen.
                self.committed = Some(url);
                // Every subresource request this document makes is answered
                // under the policy it committed with.
                self.referrer_policy = referrer_policy;
                // A prompt belongs to the document that raised it: ids restart
                // per page, so an old answer must not settle a new prompt.
                self.permissions.clear();
                self.permissions_shown = 0;
            }
            Message::NeedPermission {
                request_id,
                origin,
                feature,
                detail,
            } => {
                // Held for the embedder: the renderer is sandboxed and cannot
                // ask the user itself (ADR 0010).
                self.permissions.push(PermissionPrompt {
                    request_id,
                    origin,
                    feature,
                    detail,
                });
            }
            Message::NotificationShown {
                title,
                body,
                origin,
            } => {
                // Granted already, so there is no prompt and no answer: the
                // browser owns the notification centre the page cannot reach.
                self.notifications.push(DeliveredNotification {
                    title,
                    body,
                    origin,
                });
            }
            Message::RequestResource {
                request_id,
                url,
                kind,
                credentials,
                referrer,
            } => {
                let request = ResourceRequest {
                    url,
                    kind,
                    credentials,
                    referrer,
                    referrer_policy: self.referrer_policy.clone(),
                };
                // A request inside an activated worker's scope is offered to
                // that worker before the network (ADR 0058, D6). Starting the
                // event never waits: the answer, or the deadline, arrives on a
                // later pass of this same loop.
                let origin = swiftforge_origin::Origin::from_page_url(&request.url);
                if self
                    .service_workers
                    .begin_fetch(&origin, &request.url, request_id, request.clone())
                {
                    return Ok(());
                }
                self.answer_from_network(request_id, &request)?;
            }
            Message::OpenStream {
                request_id,
                url,
                kind,
                credentials,
                referrer,
            } => {
                let request = crate::StreamRequest {
                    url,
                    kind,
                    credentials,
                    referrer,
                };
                self.open_stream(request_id, request)?;
            }
            Message::NavigationRequested { url, method, body } => {
                // A document asked to navigate itself (or submitted a form). A
                // frame is loaded by the browser, in this same session (its own
                // process, or the process of the site it moves to); a tab is the
                // embedder's.
                if self.frame_depth > 0 {
                    self.navigate_self(FrameRequest {
                        url: url.clone(),
                        method,
                        body: body.clone(),
                    });
                } else {
                    self.console.push((
                        "error".into(),
                        format!("navigation to {url} needs the embedder"),
                    ));
                }
            }
            Message::Console { level, text } => {
                self.console.push((format!("{level:?}").to_lowercase(), text));
            }
            Message::MediaPictureWanted { node } => {
                if !self.media_demands.contains(&node) {
                    self.media_demands.push(node);
                }
            }
            Message::LimitExceeded { resource, limit } => {
                self.console
                    .push(("error".into(), format!("{resource} limit reached ({limit})")));
            }
            Message::FrameState {
                scroll_y,
                content_height,
                has_animations,
                node_count,
                display_items,
            } => {
                self.info = Some(FrameInfo {
                    scroll_y,
                    content_height,
                    has_animations,
                    node_count,
                    display_items,
                });
            }
            // FrameReady only announces damage; the pixels follow in `Frame`.
            _ => {}
        }
        Ok(())
    }

    /// Whether `msg` belongs to a document this session stopped.
    fn arrived_after_stop(&self, msg: &Message) -> bool {
        if !self.stopped {
            return false;
        }
        matches!(msg, Message::Frame { .. } | Message::DidCommit { .. })
            || matches!(msg, Message::FrameShared { .. })
    }

    /// Rebuild [`Self::frame`]: this document's own pixels, with every child
    /// frame composited over them at its box. Bumps the frame counter when
    /// `changed`, which is what tells [`Self::pump`] there is something new for
    /// the shell.

    /// Rebuild [`Self::frame`]: this document's own pixels, with every child
    /// frame composited over them at its box. Bumps the frame counter when
    /// `changed`, which is what tells [`Self::pump`] there is something new for
    /// the shell.
    pub(crate) fn recomposite(&mut self, changed: bool) {
        let Some(base) = &self.base else {
            return;
        };
        let mut rgba = base.rgba.clone();
        let mut text_runs = base.text_runs.clone();
        for child in self.children.values() {
            let Some(frame) = child.session.frame() else {
                continue;
            };
            blit(
                &frame.rgba,
                frame.width,
                frame.height,
                &mut rgba,
                base.width,
                base.height,
                child.x,
                child.y,
            );
            for run in &frame.text_runs {
                let mut run = run.clone();
                run.x += child.x as f32;
                run.baseline_y += child.y as f32;
                text_runs.push(run);
            }
        }
        self.frame = Some(Frame {
            width: base.width,
            height: base.height,
            rgba,
            text_runs,
        });
        if changed {
            self.frames += 1;
        }
    }

}


