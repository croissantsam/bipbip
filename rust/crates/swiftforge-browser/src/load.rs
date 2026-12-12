//! `Session` — Giving a document to a renderer: the load path, the site a target lives in, and
//! what happens when the process dies.
//!
//! Split out of `lib.rs` so that file stays under the size limit
//! (`AGENTS.md` rule 6). The behaviour is the one that lived there: these are
//! inherent methods of the same `Session`, which is why an `impl` block lives in
//! more than one module.

use super::*;

/// How long `stop` waits for the renderer to prove it read `Stop`.
const STOP_BARRIER: Duration = Duration::from_secs(2);

impl Session {
    /// Hand a document to the renderer. The caller fetched it; the renderer
    /// only renders it.
    pub fn load(&mut self, url: &str, body: &[u8]) -> Result<(), SessionError> {
        self.load_with_headers(url, body, Vec::new())
    }

    /// The same, with the response headers the document arrived with: the
    /// renderer applies the document's own policy (`Content-Security-Policy`)
    /// before anything runs.

    /// The same, with the response headers the document arrived with: the
    /// renderer applies the document's own policy (`Content-Security-Policy`)
    /// before anything runs.
    pub fn load_with_headers(
        &mut self,
        url: &str,
        body: &[u8],
        headers: Vec<(String, String)>,
    ) -> Result<(), SessionError> {
        // Process-per-site: every tab of a site lives in the same process, and
        // a tab that moves to another site leaves its document behind and joins
        // (or starts) the process for the new one.
        let site = Site::from_url_str(url).map(|site| site.serialize());
        if let Some(site) = &site {
            if self.site.as_deref() != Some(site.as_str()) {
                self.attach_to_site(site)?;
            } else {
                // Keep the pool entry pointing at a live process, e.g. after a
                // crash recovery.
                SITE_HOSTS.with(|hosts| {
                    hosts
                        .borrow_mut()
                        .insert(site.clone(), Rc::downgrade(&self.host));
                });
            }
        }
        self.crash_page = false;
        self.crashed_url = None;
        self.crash_reason = None;
        // A new document is not the stopped one: its frames belong to the tab.
        self.stopped = false;
        self.last_document = Some((url.to_string(), body.to_vec(), headers.clone()));
        self.drop_children();
        // Nothing the last document asked for may answer for this one.
        self.cancel_resources();
        self.focused_child = None;
        // The pixels, the address and the referrer policy of the document on
        // screen stay until the new document paints (ADR 0054): a load that is
        // stopped, or slow, must not blank the tab or lose its address. The
        // first frame of the new document replaces them.
        self.info = None;
        self.state = SessionState::Loading;
        self.host.borrow_mut().note_document();
        // A frame document belongs to another site: the renderer must not
        // render it, and must report its box for this session to composite.
        // Without a loader there is no child process to feed, so isolation
        // stays off and the frame is rendered in-process as before.
        let isolate = self.frame_loader.is_some() && self.frame_depth < MAX_ISOLATED_DEPTH;
        self.send(Message::SetFrameIsolation { enabled: isolate })?;
        // The scheme goes first: the document's own scripts may read
        // `matchMedia` while they run, before its first frame.
        if let Some(dark) = self.color_scheme {
            self.send(Message::SetColorScheme { dark })?;
        }
        // The session history goes before the document too: its `:visited`
        // rules must match on the first paint.
        if !self.history.is_empty() {
            self.send(Message::SetHistory {
                urls: self.history.clone(),
            })?;
        }
        eprintln!("SF-DEBUG load_with_headers url={url}");
        self.send(Message::LoadDocument {
            request_id: 1,
            url: url.to_string(),
            body: body.to_vec(),
            content_type: "text/html".into(),
            headers,
        })?;
        Ok(())
    }

    /// Put this document into `site`'s process, joining a live one when another
    /// tab already has it open.

    /// Stop the load in flight (ADR 0054, D3).
    ///
    /// The state changes first, so a caller that pumps right after this call
    /// does not wait for a frame that will never come, and every frame the
    /// stopped document already put on the pipe is dropped when it arrives: the
    /// tab keeps the pixels it shows. The renderer is told to let the document
    /// go, so nothing of it stays alive in that process, and this call waits
    /// for the renderer to prove it read that order: one round trip, so the
    /// next document never inherits a frame of the one before it.
    pub fn stop(&mut self) -> Result<(), SessionError> {
        self.stopped = true;
        self.state = SessionState::Cancelled;
        // The stopped document wants no more subresources (ADR 0056, D7).
        self.cancel_resources();
        self.send(Message::Stop)?;
        // Every frame the stopped document already sent is behind this
        // barrier: the renderer answers only after it read `Stop`, and
        // `handle` drops the frames that arrive before the answer. Without it
        // the next document's first pump would hand back the stopped one's
        // frame, and the tab would keep pixels that are not its own.
        let settled = match self.query(QueryKind::ScrollY, STOP_BARRIER) {
            Ok(_) => true,
            // The renderer has no document left to answer about: it read
            // `Stop`, which is exactly what the barrier proves.
            Err(SessionError::QueryFailed(_)) => true,
            Err(_) => false,
        };
        if settled {
            self.stopped = false;
        }
        Ok(())
    }

    /// Put this document into `site`'s process, joining a live one when another
    /// tab already has it open.
    pub(crate) fn attach_to_site(&mut self, site: &str) -> Result<(), SessionError> {
        let joined = SITE_HOSTS
            .with(|hosts| hosts.borrow().get(site).and_then(Weak::upgrade))
            .filter(|host| !Rc::ptr_eq(host, &self.host) && !host.borrow().is_dead());
        match joined {
            Some(host) => {
                // Move the document: the old process loses this target but
                // keeps the tabs that are still on its site.
                self.release_target();
                let target = host
                    .borrow_mut()
                    .attach_target(self.command.width, self.command.height)?;
                self.host = host;
                self.target = target;
                self.reset_document_state();
            }
            None => {
                // No live process for the new site. A process is bound to the
                // site it was started for, so a navigation to a different site
                // never reuses it: this tab gets a new process, and the old one
                // keeps the tabs that are still on its site.
                if self.site.is_some() {
                    self.release_target();
                    self.start_renderer()?;
                }
                SITE_HOSTS.with(|hosts| {
                    hosts
                        .borrow_mut()
                        .insert(site.to_string(), Rc::downgrade(&self.host));
                });
            }
        }
        self.site = Some(site.to_string());
        Ok(())
    }

    /// Drop this document from its process without touching the other
    /// documents there.

    /// Drop this document from its process without touching the other
    /// documents there.
    pub(crate) fn release_target(&mut self) {
        self.host.borrow_mut().close_target(self.target);
    }

    /// Forget everything that belonged to the last document.

    /// Forget everything that belonged to the last document.
    pub(crate) fn reset_document_state(&mut self) {
        self.drop_children();
        self.cancel_resources();
        self.focused_child = None;
        self.base = None;
        self.frame = None;
        self.info = None;
        self.damage.clear();
        self.committed = None;
        self.referrer_policy = None;
        self.frames = 0;
        #[cfg(unix)]
        {
            self.shared = None;
        }
        self.shared_frames = false;
    }

    /// Spawn a fresh, unshared renderer process for this one document.

    /// Spawn a fresh, unshared renderer process for this one document.
    pub(crate) fn start_renderer(&mut self) -> Result<(), SessionError> {
        let host = Host::spawn(&self.command)?;
        let target = host
            .borrow_mut()
            .attach_target(self.command.width, self.command.height)?;
        self.host = host;
        self.target = target;
        self.reset_document_state();
        self.state = SessionState::Idle;
        Ok(())
    }

    /// The renderer died: put the crash page up, then let the tab reload.
    ///
    /// A tab whose renderer is killed should not go blank and stay blank. Every
    /// document in a dead process is lost, so this tab gets a fresh, unshared
    /// process for the same site and a stand-in document at the same URL;
    /// [`Self::reload`] then re-loads the real page. If the new renderer cannot
    /// be started the session stays `Crashed`, so the failure is visible rather
    /// than hidden behind an empty frame.

    /// The renderer died: put the crash page up, then let the tab reload.
    ///
    /// A tab whose renderer is killed should not go blank and stay blank. Every
    /// document in a dead process is lost, so this tab gets a fresh, unshared
    /// process for the same site and a stand-in document at the same URL;
    /// [`Self::reload`] then re-loads the real page. If the new renderer cannot
    /// be started the session stays `Crashed`, so the failure is visible rather
    /// than hidden behind an empty frame.
    pub(crate) fn renderer_died(&mut self, reason: String) {
        // The process that asked for them is gone: their answers are useless.
        self.cancel_resources();
        let url = self.last_document.as_ref().map(|(url, _, _)| url.clone());
        self.crash_reason = Some(reason.clone());
        self.state = SessionState::Crashed(reason);
        self.drop_children();
        self.base = None;
        let Some(url) = url else {
            return;
        };
        // Never recover from a crash page: that would loop.
        if self.crash_page {
            return;
        }
        self.host.borrow_mut().mark_dead();
        self.release_target();
        if self.start_renderer().is_err() {
            return;
        }
        self.crash_page = true;
        self.crashed_url = Some(url.clone());
        self.state = SessionState::Loading;
        // The crash page is a document too: its CPU budget starts here, not
        // against what the dead page spent.
        self.host.borrow_mut().note_document();
        let reason = self.crash_reason.as_deref().unwrap_or_default();
        let body = crash_page_html(&url, reason);
        let _ = self.send(Message::LoadDocument {
            request_id: 1,
            url,
            body: body.into_bytes(),
            content_type: "text/html".into(),
            headers: Vec::new(),
        });
    }

}
