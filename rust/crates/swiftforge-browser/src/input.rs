//! `Session` — Turning the shell's input and questions into protocol messages, including the
//! query path that routes input into an isolated frame.
//!
//! Split out of `lib.rs` so that file stays under the size limit
//! (`AGENTS.md` rule 6). The behaviour is the one that lived there: these are
//! inherent methods of the same `Session`, which is why an `impl` block lives in
//! more than one module.

use super::*;

impl Session {
    /// The isolated frame whose box contains a viewport point. The boxes are
    /// the ones the renderer last reported, already adjusted for the parent's
    /// scroll; when two overlap, the later one is on top.
    pub(crate) fn child_at(&self, x: f32, y: f32) -> Option<u32> {
        self.children
            .values()
            .filter(|child| {
                x >= child.x as f32
                    && y >= child.y as f32
                    && x < child.x as f32 + child.width as f32
                    && y < child.y as f32 + child.height as f32
            })
            .map(|child| child.node)
            .max()
    }

    /// Deliver a key to whatever has focus: the isolated frame the last click
    /// went into, or this document. Returns whether a text control took it.

    /// Deliver a key to whatever has focus: the isolated frame the last click
    /// went into, or this document. Returns whether a text control took it.
    pub fn key(&mut self, key: &str, timeout: Duration) -> bool {
        if let Some(node) = self.focused_child {
            if let Some(child) = self.children.get_mut(&node) {
                return matches!(
                    child
                        .session
                        .query(QueryKind::Key { key: key.to_string() }, timeout),
                    Ok(QueryValue::Bool(true))
                );
            }
            // The frame is gone: the document has the keyboard again.
            self.focused_child = None;
        }
        matches!(
            self.query(QueryKind::Key { key: key.to_string() }, timeout),
            Ok(QueryValue::Bool(true))
        )
    }

    /// Deliver one IME composition update to whatever has focus: the isolated
    /// frame the last click went into, or this document. Returns whether an
    /// editable element took it.
    pub fn compose(&mut self, text: &str, commit: bool, timeout: Duration) -> bool {
        let kind = QueryKind::Composition {
            text: text.to_string(),
            commit,
        };
        if let Some(node) = self.focused_child {
            if let Some(child) = self.children.get_mut(&node) {
                return matches!(child.session.query(kind, timeout), Ok(QueryValue::Bool(true)));
            }
            // The frame is gone: the document has the keyboard again.
            self.focused_child = None;
        }
        matches!(self.query(kind, timeout), Ok(QueryValue::Bool(true)))
    }

    /// Scroll the isolated frame under a viewport point by `dy` CSS pixels,
    /// clamped to that frame's own content. A wheel over a frame belongs to the
    /// frame, not to the page it is embedded in. Returns whether a frame took
    /// the scroll; when it returns false the embedder scrolls the page itself.

    /// Scroll the isolated frame under a viewport point by `dy` CSS pixels,
    /// clamped to that frame's own content. A wheel over a frame belongs to the
    /// frame, not to the page it is embedded in. Returns whether a frame took
    /// the scroll; when it returns false the embedder scrolls the page itself.
    pub fn scroll_child_at(
        &mut self,
        x: f32,
        y: f32,
        dy: f32,
        timeout: Duration,
    ) -> bool {
        let Some(node) = self.child_at(x, y) else {
            return false;
        };
        let scrolled = {
            let Some(child) = self.children.get_mut(&node) else {
                return false;
            };
            let current = child.session.scroll_y();
            // Only the frame's own document scrolls: the box is its viewport.
            let max = (child.session.content_height() - child.height as f32).max(0.0);
            let target = (current + dy).clamp(0.0, max);
            if (target - current).abs() < 0.5 {
                // At an end already: let the page have the scroll.
                return false;
            }
            if child
                .session
                .query(QueryKind::SetScroll(target), timeout)
                .is_err()
            {
                return false;
            }
            // The frame's new pixels arrive right after its answer; wait for
            // them (bounded) so the shell's next copy is the scrolled frame.
            let deadline = Instant::now() + Duration::from_millis(100);
            loop {
                match child.session.pump(Duration::from_millis(5)) {
                    Ok(Some(_)) => break,
                    Ok(None) => {
                        if Instant::now() >= deadline {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            true
        };
        if scrolled {
            self.recomposite(true);
        }
        scrolled
    }

    /// Deliver a click to an isolated frame, at frame-local coordinates, and
    /// keep that frame's process. A link the frame may navigate is loaded into
    /// it; a link that targets a new tab (see [`opens_in_new_tab`]) is returned
    /// so the embedder opens it and the frame keeps its document.

    /// Deliver a click to an isolated frame, at frame-local coordinates, and
    /// keep that frame's process. A link the frame may navigate is loaded into
    /// it; a link that targets a new tab (see [`opens_in_new_tab`]) is returned
    /// so the embedder opens it and the frame keeps its document.
    pub(crate) fn click_child(
        &mut self,
        node: u32,
        x: f32,
        y: f32,
        timeout: Duration,
    ) -> Result<Option<LinkInfo>, SessionError> {
        self.focused_child = Some(node);
        let Some(child) = self.children.get_mut(&node) else {
            return Ok(None);
        };
        let local = QueryKind::Click {
            x: x - child.x as f32,
            y: y - child.y as f32,
        };
        let link = match child.session.query(local, timeout)? {
            QueryValue::Click(link) => link,
            _ => return Ok(None),
        };
        if opens_in_new_tab(link.target.as_deref()) {
            return Ok(Some(link));
        }
        self.navigate_child(node, FrameRequest::get(link.url));
        Ok(None)
    }

    /// Load a navigation the document asked for (`location.assign`) into this
    /// session, through the browser's frame loader. The frame keeps its session:
    /// only its document changes.

    /// Load a navigation the document asked for (`location.assign`) into this
    /// session, through the browser's frame loader. The frame keeps its session:
    /// only its document changes.
    pub(crate) fn navigate_self(&mut self, request: FrameRequest) {
        let url = request.url.clone();
        let loaded = match &self.frame_loader {
            Some(loader) => (loader.borrow_mut())(&request),
            None => Err("no frame loader".to_string()),
        };
        match loaded {
            Ok((final_url, reply)) => {
                if let Err(err) = self.load(&final_url, &reply.body) {
                    self.console
                        .push(("error".into(), format!("frame {url}: {err}")));
                }
            }
            Err(reason) => self
                .console
                .push(("error".into(), format!("frame {url}: {reason}"))),
        }
    }

    /// Load a followed link into an isolated frame through the browser's frame
    /// loader, then repaint with the frame's new document.

    /// Load a followed link into an isolated frame through the browser's frame
    /// loader, then repaint with the frame's new document.
    pub(crate) fn navigate_child(&mut self, node: u32, request: FrameRequest) {
        let url = request.url.clone();
        let loaded = match &self.frame_loader {
            Some(loader) => (loader.borrow_mut())(&request),
            None => Err("no frame loader".to_string()),
        };
        let (final_url, reply) = match loaded {
            Ok(loaded) => loaded,
            Err(reason) => {
                self.console
                    .push(("error".into(), format!("frame {url}: {reason}")));
                return;
            }
        };
        // A frame that navigates into a document refusing this ancestor keeps
        // its old document.
        let ancestors = self.ancestor_chain();
        let chain: Vec<&str> = ancestors.iter().map(|url| url.as_str()).collect();
        if let Some(policy) = swiftforge_net::csp::framing_refused(&reply.headers, &chain, &final_url) {
            self.console.push((
                "error".into(),
                format!(
                    "frame {final_url}: refused to be framed (Content-Security-Policy: {policy})"
                ),
            ));
            return;
        }
        let outcome = {
            let Some(child) = self.children.get_mut(&node) else {
                return;
            };
            let loaded = child
                .session
                .load_with_headers(&final_url, &reply.body, reply.headers.clone());
            if loaded.is_ok() {
                // The frame's document moved; its `src` did not, so the parent's
                // next report of the same box does not restart it.
                child.url = final_url;
            }
            loaded
        };
        match outcome {
            Ok(()) => self.recomposite(true),
            Err(err) => self
                .console
                .push(("error".into(), format!("frame {url}: {err}"))),
        }
    }

    /// Close every child renderer: its document is gone with this one.

    /// The document a service worker in this tab's renderer answers for `url`,
    /// when one does: a navigation served with no network (ADR 0058, D6).
    ///
    /// `None` means the worker has no answer — no running worker, a declined
    /// event, or a renderer that did not reply — and the browser loads from the
    /// network as usual.
    pub fn service_worker_document(&mut self, url: &str) -> Option<(String, Vec<u8>)> {
        match self.query(
            QueryKind::ServiceWorkerDocument(url.to_string()),
            Duration::from_secs(5),
        ) {
            Ok(QueryValue::Document { content_type, body }) => Some((content_type, body)),
            _ => None,
        }
    }

    /// Ask the renderer a question and block until it answers. Frames that
    /// arrive meanwhile are kept, so a repaint-triggering query leaves the
    /// session with a fresh [`Self::frame`].
    pub fn query(
        &mut self,
        kind: QueryKind,
        timeout: Duration,
    ) -> Result<QueryValue, SessionError> {
        // An isolated frame owns the input over its box. A followed click is
        // delivered in the frame's own coordinates: a link it may navigate is
        // loaded there, while a link that names a tab (`_blank` or a name)
        // comes back for the embedder to open. A new-tab click returns the
        // frame's link without loading it.
        // The pointer over an isolated frame belongs to the frame's document,
        // so that document's `:hover` rules are the ones that apply. Its answer
        // is kept for the repaint only: the top document previews links from its
        // own layout, as the in-process engine does.
        if let QueryKind::Pointer { x, y } = &kind {
            if let Some(node) = self.child_at(*x, *y) {
                if let Some(child) = self.children.get_mut(&node) {
                    // The frame's document lays out from its own origin, so the
                    // point is translated like a click's.
                    let local = QueryKind::Pointer {
                        x: *x - child.x as f32,
                        y: *y - child.y as f32,
                    };
                    let changed = match child.session.query(local, timeout)? {
                        QueryValue::Pointer { changed, .. } => changed,
                        _ => false,
                    };
                    return Ok(QueryValue::Pointer {
                        changed,
                        link: None,
                    });
                }
            }
        }
        // A new-tab click belongs to the frame under the point, but it opens a
        // tab in the embedder: the frame answers with its link and keeps its
        // document, unlike a followed click.
        if let QueryKind::ClickInNewTab { x, y } = &kind {
            if let Some(node) = self.child_at(*x, *y) {
                if let Some(child) = self.children.get_mut(&node) {
                    let local = QueryKind::ClickInNewTab {
                        x: *x - child.x as f32,
                        y: *y - child.y as f32,
                    };
                    return child.session.query(local, timeout);
                }
            }
        }
        // A selection drag belongs to the frame under its anchor, for the same
        // reason a click does: that frame's document holds the caret.
        if let QueryKind::Select { x0, y0, x1, y1 } = &kind {
            if let Some(node) = self.child_at(*x0, *y0) {
                if let Some(child) = self.children.get_mut(&node) {
                    self.focused_child = Some(node);
                    let local = QueryKind::Select {
                        x0: *x0 - child.x as f32,
                        y0: *y0 - child.y as f32,
                        x1: *x1 - child.x as f32,
                        y1: *y1 - child.y as f32,
                    };
                    return child.session.query(local, timeout);
                }
            }
        }
        // A Shift+click extends the selection the frame under it holds.
        if let QueryKind::ExtendSelection { x, y } = &kind {
            if let Some(node) = self.child_at(*x, *y) {
                if let Some(child) = self.children.get_mut(&node) {
                    let local = QueryKind::ExtendSelection {
                        x: *x - child.x as f32,
                        y: *y - child.y as f32,
                    };
                    return child.session.query(local, timeout);
                }
            }
        }
        if let QueryKind::Click { x, y } = &kind {
            match self.child_at(*x, *y) {
                Some(node) => {
                    return Ok(match self.click_child(node, *x, *y, timeout)? {
                        Some(link) => QueryValue::Click(link),
                        None => QueryValue::Null,
                    });
                }
                // A click outside every frame takes the keyboard back.
                None => self.focused_child = None,
            }
        }
        let request_id = self.next_query;
        self.next_query += 1;
        self.send(Message::Query { request_id, kind })?;
        let deadline = Instant::now() + timeout;
        loop {
            // A worker answering, or running out of time, is progress the
            // renderer is waiting for; the loop must not sit on it.
            self.pump_service_worker_fetches()?;
            // A live body's bytes are progress too: a page whose script waits
            // on a query must still receive its events.
            self.pump_streams()?;
            self.pump_children();
            match self.next_message() {
                Ok(Some(Message::QueryResult {
                    request_id: id,
                    value,
                })) if id == request_id => return Ok(value),
                Ok(Some(Message::QueryFailed {
                    request_id: id,
                    reason,
                })) if id == request_id => return Err(SessionError::QueryFailed(reason)),
                Ok(Some(msg)) => self.handle(msg)?,
                Ok(None) => {
                    let exited = self.host.borrow_mut().exited()?;
                    if let Some(status) = exited {
                        self.renderer_gone(format!("renderer exited: {status}"));
                        return Err(SessionError::Ipc(IpcError::Disconnected));
                    }
                    // Writes nobody has taken, or an answer that never comes:
                    // either way the renderer has stopped, not slowed down.
                    if self.check_backlog() {
                        return Err(SessionError::Timeout);
                    }
                    // A query is an answer owed: silence for the whole hang
                    // timeout is a stuck renderer, not a slow one.
                    if self.watchdog_expired() {
                        self.limit_hit(
                            "renderer stopped responding while answering a query".into(),
                        );
                        return Err(SessionError::Timeout);
                    }
                    if Instant::now() >= deadline {
                        return Err(SessionError::Timeout);
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(SessionError::Ipc(IpcError::Disconnected)) => {
                    self.renderer_gone("renderer pipe closed".into());
                    return Err(SessionError::Ipc(IpcError::Disconnected));
                }
                Err(err) => return Err(err),
            }
        }
    }

}
