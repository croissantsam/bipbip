//! The session: what the renderer does with one message, and how it answers a
//! query about the document it holds.

use std::collections::HashMap;
use std::rc::Rc;

use swiftforge_ipc::{LinkInfo, Message, QueryKind, QueryValue};
use swiftforge_origin::Origin;
use swiftforge_page::{InteractivePage, Viewport};

use crate::brokered::BrokeredFetch;
use crate::link::Link;
use crate::service_worker::LinkServiceWorkers;
use crate::{LinkPermissionHost, NoNetwork, Renderer};

impl Renderer {
    pub fn new() -> Self {
        Renderer {
            painted: None,
            scroll_repaint: false,
            token: None,
            page: None,
            html: None,
            url: String::new(),
            origin: "null".into(),
            width: 800,
            height: 600,
            next_request: 1,
            pending: Vec::new(),
            css: String::new(),
            css_applied: false,
            script_bodies: HashMap::new(),
            shared_frames: true,
            #[cfg(unix)]
            shared: None,
            shared_counter: 0,
            link: None,
            fetch_router: std::sync::Arc::new(crate::brokered::FetchRouter::new()),
            stream_router: std::sync::Arc::new(crate::brokered::StreamRouter::new()),
            target: 0,
            isolate_frames: false,
            prefers_dark: false,
            history: Vec::new(),
        }
    }

    /// Name this renderer's document inside a process that hosts several.
    pub fn set_target(&mut self, target: u64) {
        self.target = target;
    }

    /// Choose how frames leave this process: shared memory (default) or copies
    /// over the pipe.
    pub fn set_shared_frames(&mut self, on: bool) {
        self.shared_frames = on;
    }

    /// Give the renderer its connection, so page script can fetch through the
    /// browser instead of failing closed.
    pub fn set_link(&mut self, link: Link) {
        self.link = Some(link);
    }

    /// Share the router the message loop answers fetch workers with, so a
    /// `fetch` that already left the interpreter can be settled (ADR 0056).
    pub fn set_fetch_router(&mut self, router: std::sync::Arc<crate::brokered::FetchRouter>) {
        self.fetch_router = router;
    }

    /// This document is closed: wake every fetch worker waiting on it instead
    /// of letting it hold a thread for an answer that will never be routed.
    pub fn close_fetches(&mut self) {
        self.fetch_router.close();
        self.stream_router.close();
    }

    /// Share the router the message loop feeds live bodies with, so an event
    /// stream reaches its reader while the page runs.
    pub fn set_stream_router(&mut self, router: std::sync::Arc<crate::brokered::StreamRouter>) {
        self.stream_router = router;
    }

    /// The frame-state message that tells the browser this document wants a
    /// frame, when a page task is waiting (a live body's bytes arrived).
    ///
    /// The browser answers `frame_due` from the last `FrameState` it saw, so a
    /// document that is otherwise idle would wait for a frame it never asks
    /// for. `None` means there is nothing new: no message, no wakeup.
    pub fn needs_frame(&self) -> Option<Message> {
        let page = self.page.as_ref()?;
        if !page.pending_event_source() {
            return None;
        }
        Some(Message::FrameState {
            scroll_y: page.scroll_y(),
            content_height: page.content_height(),
            has_animations: true,
            node_count: page.node_count() as u32,
            display_items: page.display_items() as u32,
        })
    }

    /// Install the page's fetcher: brokered when a link exists, denied otherwise.
    fn install_fetcher(&self, page: &mut InteractivePage) {
        match &self.link {
            Some(link) => {
                let brokered = Rc::new(BrokeredFetch::new(
                    link.clone(),
                    self.target,
                    self.stream_router.clone(),
                ));
                page.set_fetcher(brokered.clone());
                // A body with no end (an event stream) is read as it arrives:
                // the reader waits for the loop's chunks, so the page never
                // blocks on a body whose last byte may never come.
                let opener = brokered.clone();
                page.set_stream_opener(Rc::new(move |url: &str| opener.open_stream(url)));
                // Cache Storage is the browser's, so the page asks over this
                // pipe: the worker that answers it may run in another process
                // (ADR 0010, ADR 0058).
                swiftforge_cache_storage::use_backend(Rc::new(
                    crate::cache::BrokeredCache::new(link.clone()),
                ));
                // Page script's own `fetch` runs on a worker: the request goes
                // out on the shared writer, the loop routes the answer back
                // (ADR 0056, step 2). The inline fetcher above stays for the
                // paths that load a module from inside the page.
                let async_fetch = crate::brokered::AsyncBrokeredFetch::new(
                    link.writer(),
                    self.target,
                    self.fetch_router.clone(),
                );
                page.set_fetch_dispatch(std::sync::Arc::new(
                    move |req: &swiftforge_net::FetchRequest| async_fetch.request(req),
                ));
            }
            None => page.set_fetcher(Rc::new(NoNetwork)),
        }
    }

    /// Install the prompt path for a document: a request becomes
    /// [`Message::NeedPermission`] to the browser, and the browser's
    /// [`Message::PermissionAnswer`] settles it.
    ///
    /// A renderer without a link gets no host, so its page's requests stay
    /// pending — the same fail-closed rule as its fetcher. Nothing here can
    /// grant anything: the renderer is sandboxed (ADR 0010) and only reports
    /// what the document asked for.
    fn install_permission_host(&self, page: &mut InteractivePage) {
        let Some(link) = self.link.clone() else {
            return;
        };
        swiftforge_page::permissions::set_host(
            page,
            Rc::new(LinkPermissionHost {
                link,
                origin: self.origin.clone(),
            }),
        );
    }

    /// Install the service worker registry path: the browser owns the
    /// registrations, so `navigator.serviceWorker` asks it over the pipe and
    /// never keeps a copy that would die with this document (ADR 0058, D5).
    ///
    /// A renderer without a link gets no host, so a registration is refused
    /// rather than answered by a local stand-in.
    fn install_service_worker_host(&self, page: &mut InteractivePage) {
        let Some(link) = self.link.clone() else {
            return;
        };
        swiftforge_page::service_worker::set_host(
            page,
            Rc::new(LinkServiceWorkers::new(
                link,
                self.target,
                self.origin.clone(),
            )),
        );
    }

    fn viewport(&self) -> Viewport {
        Viewport {
            width: self.width as f32,
            height: self.height as f32,
        }
    }

    /// Handle one message. Replies are sent by the caller; the caller also
    /// calls [`Self::render`] when [`Self::needs_render`] says so.
    pub fn handle(&mut self, msg: &Message) -> Vec<Message> {
        match msg {
            Message::Attach { token } => {
                self.token = Some(token.clone());
                Vec::new()
            }
            Message::Stop => {
                // The browser stopped this load (ADR 0054, D3): let the document
                // go, so nothing of it stays alive here. This target keeps its
                // place in the process for the next document, and the browser
                // drops any frame that was already on the pipe.
                self.page = None;
                // An evaluated document is not a stopped one: the browser
                // evaluates and then pumps, and that frame is the tab's.
                self.painted = None;
                Vec::new()
            }
            Message::SetFrameIsolation { enabled } => {
                self.isolate_frames = *enabled;
                if let Some(page) = self.page.as_mut() {
                    page.set_isolate_cross_site_frames(*enabled);
                }
                Vec::new()
            }
            Message::SetColorScheme { dark } => {
                self.prefers_dark = *dark;
                if let Some(page) = self.page.as_mut() {
                    page.set_prefers_dark(*dark);
                }
                Vec::new()
            }
            Message::SetHistory { urls } => {
                // The list is kept, so the document this renderer builds next
                // already knows what the session visited.
                self.history = urls.clone();
                if let Some(page) = self.page.as_mut() {
                    page.set_session_history(urls.clone());
                }
                Vec::new()
            }
            Message::PermissionAnswer {
                request_id,
                granted,
                payload,
            } => {
                if let Some(page) = self.page.as_ref() {
                    // Settles the prompt and schedules the page's own callbacks
                    // for its next task, exactly as an in-process answer does.
                    swiftforge_page::permissions::resolve_host_answer(
                        page,
                        *request_id,
                        *granted,
                        payload.as_deref(),
                    );
                }
                Vec::new()
            }
            Message::LoadDocument {
                url,
                body,
                headers,
                ..
            } => {
                let html = String::from_utf8_lossy(body).into_owned();
                self.url = url.clone();
                self.origin = Origin::from_page_url(url).header_value();
                let mut page = InteractivePage::new(&html, self.viewport());
                // The shell plays the videos with the platform player (ADR 0066);
                // this confined process never asks the codec service.
                page.set_video_paint(false);
                page.set_prefers_dark(self.prefers_dark);
                page.set_session_history(self.history.clone());
                // Give the page its URL: `document.URL`, `location.href`, script
                // `fetch` and relative-link resolution all read it, and a page
                // with an empty URL resolves everything against nothing.
                page.set_page_url(url.clone());
                // The document's own policy, applied before anything runs: the
                // response header the browser sent with it, or its `<meta>` when
                // the response carried none (ADR 0010).
                if let Some(policy) = swiftforge_page::csp_header(headers) {
                    page.set_csp(&policy);
                }
                // The document's `Referrer-Policy` decides what its own
                // requests (script `fetch`) may say about where they came from.
                if let Some(policy) = swiftforge_page::referrer_policy_header(headers) {
                    page.set_referrer_policy(policy);
                }
                page.apply_meta_csp();
                // Its `<meta name="referrer">`, when the response named none.
                page.apply_meta_referrer_policy();
                // Only this process read the document, so only it can tell the
                // browser what policy its subresources must follow.
                let referrer_policy = page
                    .referrer_policy()
                    .map(|policy| policy.as_str().to_string());
                page.set_isolate_cross_site_frames(self.isolate_frames);
                self.install_fetcher(&mut page);
                self.install_permission_host(&mut page);
                self.install_service_worker_host(&mut page);
                self.page = Some(page);
                self.html = Some(html);
                // A new document shares nothing with the last one: the buffer
                // holds pixels of a page that no longer exists, so everything
                // must be repainted rather than diffed against them.
                self.painted = None;
                self.pending.clear();
                self.css.clear();
                self.css_applied = false;
                self.script_bodies.clear();
                vec![Message::DidCommit {
                    url: url.clone(),
                    origin: self.origin.clone(),
                    referrer_policy,
                }]
            }
            Message::Resize { width, height } => {
                self.width = *width;
                self.height = *height;
                // The page's viewport is fixed at construction, so rebuild it
                // from the source and the stylesheets we already have.
                if let Some(html) = &self.html {
                    let mut page = InteractivePage::new(html, self.viewport());
                    page.set_video_paint(false);
                    page.set_prefers_dark(self.prefers_dark);
                    page.set_session_history(self.history.clone());
                    page.set_page_url(self.url.clone());
                    page.apply_meta_csp();
                    page.set_isolate_cross_site_frames(self.isolate_frames);
                    self.install_fetcher(&mut page);
                    self.install_permission_host(&mut page);
                    self.install_service_worker_host(&mut page);
                    if !self.css.is_empty() {
                        page.add_author_css(&self.css);
                        self.css_applied = true;
                    }
                    self.page = Some(page);
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    /// Whether `msg` invalidates the current frame.
    pub fn needs_render(&self, msg: &Message) -> bool {
        matches!(
            msg,
            Message::LoadDocument { .. } | Message::Resize { .. }
        )
    }

    /// Answer a query against the current document. Returns the value (or a
    /// reason) and whether the page needs repainting.
    pub fn answer(&mut self, kind: &QueryKind) -> (Result<QueryValue, String>, bool) {
        let Some(page) = self.page.as_mut() else {
            return (Err("no document loaded".into()), false);
        };
        match kind {
            // A navigation's document, answered by the worker this process
            // already runs: the browser asks while this target still holds the
            // previous document, and a worker with no answer means the browser
            // loads from the network.
            QueryKind::ServiceWorkerDocument(url) => {
                match swiftforge_page::service_worker::controlled_document(url) {
                    Some((content_type, body)) => (
                        Ok(QueryValue::Document { content_type, body }),
                        false,
                    ),
                    None => (Err("no service worker answer".to_string()), false),
                }
            }
            QueryKind::Eval(src) => match page.run_script(src) {
                Ok(_) => (Ok(QueryValue::Null), true),
                Err(e) => (Err(e), false),
            },
            QueryKind::EvalNumber(src) => match page.run_script(src) {
                Ok(v) => (Ok(QueryValue::Number(v.to_number())), false),
                Err(e) => (Err(e), false),
            },
            QueryKind::EvalString(src) => match page.run_script(src) {
                Ok(v) => (Ok(QueryValue::Text(v.to_string())), false),
                Err(e) => (Err(e), false),
            },
            QueryKind::Click { x, y } => {
                if !x.is_finite() || !y.is_finite() {
                    return (Err("non-finite click point".into()), false);
                }
                // Only pay for a repaint when a handler changed the document.
                let before = page.dom_signature();
                let target = page.click_at(*x, *y);
                let repaint = page.dom_signature() != before;
                let no_referrer = page.take_link_noreferrer();
                let link_target = page.take_link_target();
                let value = match target {
                    Some(url) => QueryValue::Click(LinkInfo::new(url, no_referrer, link_target)),
                    None => QueryValue::Null,
                };
                (Ok(value), repaint)
            }
            QueryKind::ClickInNewTab { x, y } => {
                if !x.is_finite() || !y.is_finite() {
                    return (Err("non-finite click point".into()), false);
                }
                let value = match page.link_at(*x, *y) {
                    Some(link) => QueryValue::Click(LinkInfo::new(
                        link.url,
                        link.no_referrer,
                        link.target,
                    )),
                    None => QueryValue::Null,
                };
                (Ok(value), false)
            }
            QueryKind::Pointer { x, y } => {
                if !x.is_finite() || !y.is_finite() {
                    return (Err("non-finite pointer".into()), false);
                }
                let changed = page.set_hover_at(*x, *y);
                let link = page
                    .link_at(*x, *y)
                    .map(|link| LinkInfo::new(link.url, link.no_referrer, link.target));
                (Ok(QueryValue::Pointer { changed, link }), changed)
            }
            QueryKind::Key { key } => {
                // A text control that takes the key changes the document; a key
                // nobody wanted paints nothing.
                let before = page.dom_signature();
                let consumed = page.key(key);
                let repaint = page.dom_signature() != before;
                (Ok(QueryValue::Bool(consumed)), repaint)
            }
            QueryKind::Composition { text, commit } => {
                // Marked text is a document change too: the composition events
                // and the text they wrote both reach the next frame.
                let before = page.dom_signature();
                let taken = page.compose(text, *commit);
                let repaint = page.dom_signature() != before;
                (Ok(QueryValue::Bool(taken)), repaint)
            }
            QueryKind::Select { x0, y0, x1, y1 } => {
                if !x0.is_finite()
                    || !y0.is_finite()
                    || !x1.is_finite()
                    || !y1.is_finite()
                {
                    return (Err("non-finite selection point".into()), false);
                }
                // A selection paints a band and a caret even when no handler
                // touched the DOM, so it always wants a frame.
                let selected = page.select_range(*x0, *y0, *x1, *y1);
                (Ok(QueryValue::Bool(selected)), selected)
            }
            QueryKind::ExtendSelection { x, y } => {
                if !x.is_finite() || !y.is_finite() {
                    return (Err("non-finite selection point".into()), false);
                }
                let extended = page.extend_selection_at(*x, *y);
                (Ok(QueryValue::Bool(extended)), extended)
            }
            QueryKind::CaretRect => match page.caret_rect() {
                Some((x, y, width, height)) => (Ok(QueryValue::Rect { x, y, width, height }), false),
                None => (Ok(QueryValue::Null), false),
            },
            QueryKind::SetScroll(y) => {
                // `scroll_to` re-rasterizes from the cached display list
                // (~1.5 ms); the serve loop only has to ship the pixels.
                page.scroll_to(*y);
                self.scroll_repaint = true;
                (Ok(QueryValue::Null), false)
            }
            QueryKind::Render => (Ok(QueryValue::Null), true),
            QueryKind::ScrollY => (Ok(QueryValue::Number(page.scroll_y() as f64)), false),
            QueryKind::ContentHeight => {
                (Ok(QueryValue::Number(page.content_height() as f64)), false)
            }
            QueryKind::HasAnimations => (Ok(QueryValue::Bool(page.has_animations())), false),
            QueryKind::NodeCount => (Ok(QueryValue::Number(page.node_count() as f64)), false),
            QueryKind::DisplayItems => (Ok(QueryValue::Number(page.display_items() as f64)), false),
            QueryKind::DispatchEvent { node, event } => {
                page.dispatch(*node, event);
                (Ok(QueryValue::Null), true)
            }
            // Both are built here, where the document and its measured layout
            // are: the browser process has neither, so it forwards the answer.
            QueryKind::AccessibilityJson => {
                let tree = swiftforge_page::a11y::AccessibilityTree::of(page);
                (Ok(QueryValue::Text(tree.to_json())), false)
            }
            QueryKind::FindJson(query) => {
                let found = swiftforge_product::find::Find::of(page, query);
                (Ok(QueryValue::Text(found.to_json())), false)
            }
            QueryKind::MediaJson => (Ok(QueryValue::Text(page.media_json())), false),
            QueryKind::MediaCommand {
                node,
                command,
                value,
            } => {
                // A command changes what the page paints only through the
                // element itself; the playhead is the shell's to show (ADR 0066).
                let accepted = page.media_command(*node, command, *value);
                (Ok(QueryValue::Bool(accepted)), false)
            }
            QueryKind::MediaPicture {
                node,
                width,
                height,
                rgba,
            } => {
                // The host paints the picture in this confined process (ADR
                // 0066); it lends it here so the page's capture and canvas
                // reads see what is on screen (ADR 0077). No repaint: the page's
                // pixels do not change.
                page.set_media_picture(*node, *width, *height, rgba.clone());
                (Ok(QueryValue::Null), false)
            }
        }
    }
}
