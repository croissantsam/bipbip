//! The remote backend: the C ABI driving a renderer *process* (ADR 0010).
//!
//! Every call the shell makes is translated into a protocol message. The
//! browser side of this file owns the network: documents and subresources are
//! fetched here through a [`FetcherBroker`] (identity, cookies, policy), and the
//! renderer only ever receives bytes.
//!
//! Production always requires this backend; `SF_RENDERER_BIN` overrides the
//! renderer's path (otherwise the app bundle's `Contents/Resources` and the
//! executable's own directory are tried). Tests and development shells can opt
//! into the in-process engine with `SF_RENDERER=in-process`, but only when
//! their engine configuration allows it; production refuses that escape.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use swiftforge_browser::{RendererCommand, ResourceReply, Session, SessionState};
use swiftforge_net::ReferrerPolicy;
use swiftforge_ipc::{Credentials as IpcCredentials, LinkInfo, QueryKind, QueryValue};
use swiftforge_net::{Credentials, FetcherBroker, ResourceKind, UreqFetcher};

use crate::load::LoadPump;

/// How long one round-trip may take before it counts as a hang.
const TIMEOUT: Duration = Duration::from_secs(30);

/// How long `load` waits for isolated frames to paint before handing the
/// parent's frame to the shell anyway: a slow frame must not block the tab.
const FRAME_SETTLE: Duration = Duration::from_millis(250);

/// What a pointer move produced: the repaint flag and the link under it.
pub struct PointerResult {
    pub changed: bool,
    pub link: Option<LinkInfo>,
}

/// A page that lives in a renderer process.
pub struct RemotePage {
    session: Session,
    width: u32,
    height: u32,
    /// Shared with the session's resource workers, so a subresource is fetched
    /// off the pump loop (ADR 0056).
    broker: Arc<Mutex<FetcherBroker<UreqFetcher>>>,
    /// The browser's registry, so a navigation can ask the tab's worker first
    /// (ADR 0058, D6).
    service_workers: Arc<swiftforge_browser::ServiceWorkerStore>,
    /// The host processes the browser owns, when one is installed: a document
    /// they answer comes from a process that outlives every tab (ADR 0058, D2).
    worker_hosts: Option<std::rc::Rc<swiftforge_browser::worker_host::WorkerHosts>>,
}

impl RemotePage {
    /// Spawn a renderer for this page. The renderer does the engine work; this
    /// side keeps the network.
    pub fn spawn(width: u32, height: u32) -> Result<Self, String> {
        Self::spawn_with_service_workers(
            width,
            height,
            swiftforge_browser::ServiceWorkerStore::new(),
        )
    }

    /// Spawn a renderer whose page asks `store` (the browser's registry) about
    /// service workers: two tabs given the same store share one registry, so a
    /// registration made in one controls a document the other loads later
    /// (ADR 0058, D5).
    pub fn spawn_with_service_workers(
        width: u32,
        height: u32,
        service_workers: std::sync::Arc<swiftforge_browser::ServiceWorkerStore>,
    ) -> Result<Self, String> {
        let program = locate_renderer().ok_or_else(|| {
            "renderer binary not found; set SF_RENDERER_BIN or bundle swiftforge-renderer".to_string()
        })?;
        let mut session = Session::spawn(RendererCommand::new(program).with_viewport(width, height))
            .map_err(|e| e.to_string())?;
        session.set_service_worker_store(service_workers.clone());
        let broker = Arc::new(Mutex::new(FetcherBroker::new(UreqFetcher::new())));
        let handler_broker = broker.clone();
        session.set_resource_handler(Box::new(move |request| {
            let net_request = swiftforge_net::ResourceRequest::get(
                request.url.clone(),
                kind_of(request.kind),
            )
            .with_credentials(credentials_of(request.credentials));
            // The document's policy as its renderer reported it (it is the side
            // that read the `<meta>`); the broker composes the referrer itself.
            let policy = request
                .referrer_policy
                .as_deref()
                .and_then(swiftforge_net::ReferrerPolicy::parse);
            match handler_broker
                .lock()
                .unwrap()
                .fetch_resource_with_policy(&net_request, policy)
            {
                Ok(response) => {
                    let resource = response.into_resource();
                    Ok(ResourceReply::new(resource.content_type, resource.body))
                }
                Err(e) => Err(e.to_string()),
            }
        }));
        // A page's `EventSource` reads a live body: the browser opens it, on a
        // thread of its own, and writes the bytes as they arrive. The request
        // is a plain GET (no cookies yet), the same limit a download has.
        session.set_stream_handler(Box::new(move |request, sink| {
            let mut stream = UreqFetcher::new()
                .open(&request.url)
                .map_err(|e| e.to_string())?;
            let mut reader = stream.into_reader();
            let mut buf = [0u8; 8192];
            loop {
                let read = std::io::Read::read(&mut reader, &mut buf).map_err(|e| e.to_string())?;
                if read == 0 {
                    return Ok(());
                }
                if !sink(&buf[..read]) {
                    return Ok(());
                }
            }
        }));
        Ok(RemotePage {
            session,
            width,
            height,
            broker,
            service_workers,
            worker_hosts: None,
        })
    }

    /// Turn out-of-process iframes on (ADR 0010): the browser fetches frame
    /// documents of another site through the same broker as any other document
    /// (cookies, redirects, referrer) and composites each from its own renderer
    /// process. Without this call, cross-site frames stay inside the parent's
    /// renderer. Applies to documents loaded after it.
    /// Offer this tab's controlled requests to worker hosts the browser owns
    /// (ADR 0058, D2). One registry serves every tab, so the worker keeps
    /// answering after the tab that registered it is closed. Without this call
    /// the renderer's own realm answers, inside the tab's process.
    pub fn set_worker_hosts(
        &mut self,
        hosts: std::rc::Rc<swiftforge_browser::worker_host::WorkerHosts>,
    ) {
        self.session.set_worker_hosts(hosts.clone());
        self.worker_hosts = Some(hosts);
    }

    /// Give this tab the browser's Cache Storage, so a page and the worker
    /// that answers for it see the same entries (ADR 0010).
    pub fn set_cache_store(&mut self, store: std::sync::Arc<swiftforge_browser::cache_storage::CacheStore>) {
        self.session.set_cache_store(store);
    }

    pub fn set_frame_isolation(&mut self, enabled: bool) {
        if !enabled {
            self.session.clear_frame_loader();
            return;
        }
        let broker = self.broker.clone();
        self.session.set_frame_loader(Box::new(move |req| {
            let url = &req.url;
            let request = match req.method {
                swiftforge_ipc::NavMethod::Get => {
                    swiftforge_net::ResourceRequest::get(url, ResourceKind::Document)
                }
                // A form's body is the only thing a document navigates with.
                swiftforge_ipc::NavMethod::Post => swiftforge_net::ResourceRequest::post(
                    url,
                    ResourceKind::Document,
                    req.body.clone().unwrap_or_default(),
                ),
            };
            let response = broker
                .lock()
                .unwrap()
                .fetch_resource(&request)
                .map_err(|e| format!("{url}: {e}"))?;
            // A redirect changes the frame's URL: hand the final one back so the
            // child session and its site are the ones that answered.
            let final_url = response.url.clone();
            let headers = response.headers.clone();
            let resource = response.into_resource();
            Ok((
                final_url,
                ResourceReply::new(resource.content_type, resource.body).with_headers(headers),
            ))
        }));
    }

    /// How many cross-site frames are composited from their own processes.
    pub fn child_frame_count(&self) -> usize {
        self.session.child_frame_count()
    }

    /// Why the renderer was killed, while its crash page is showing.
    pub fn crash_reason(&self) -> Option<&str> {
        self.session.crash_reason()
    }


    /// One non-blocking pass over the renderer's pipe, for a tab nobody is
    /// touching: it notices a death (or a crossed limit) without a load, a
    /// query or a repaint. `true` means the page learned something.
    pub fn poll_idle(&mut self) -> bool {
        // A malformed message is not a death: it surfaces as an error at the
        // next real operation rather than being reported here as a crash.
        self.session.poll_idle().unwrap_or(false)
    }

    /// The renderer process behind this page, so a task manager (or a test)
    /// can name it before signalling it.
    pub fn pid(&self) -> u32 {
        self.session.pid()
    }

    /// Fetch a document here (cookies, redirects, origin) and hand the bytes to
    /// the renderer.
    pub fn load_url(&mut self, url: &str) -> Result<(), String> {
        self.load_url_with_referrer_policy(url, None)
    }

    /// The same, under the referrer policy the navigation named (`no-referrer`
    /// for `rel="noreferrer"`). The broker still composes every other identity
    /// header; `None` leaves the document's own policy in charge.
    pub fn load_url_with_referrer_policy(
        &mut self,
        url: &str,
        referrer_policy: Option<swiftforge_net::ReferrerPolicy>,
    ) -> Result<(), String> {
        // A worker that controls this document answers the reload with no
        // network (ADR 0058, D6). No answer means the network loads it.
        if let Some((content_type, body)) = self.offline_document(url) {
            return self.load_with_headers(
                url,
                &body,
                vec![("content-type".to_string(), content_type)],
            );
        }
        let request = swiftforge_net::ResourceRequest::get(url, ResourceKind::Document);
        let response = self
            .broker
            .lock()
            .unwrap()
            .fetch_resource_with_policy(&request, referrer_policy)
            .map_err(|e| format!("{url}: {e}"))?;
        let headers = response.headers.clone();
        let body = response.into_resource().body;
        self.load_with_headers(url, &body, headers)
    }

    /// Start a load without waiting for its frame (ADR 0054, D2).
    ///
    /// The document is fetched here, through the broker, and handed to the
    /// renderer. There is nothing else to step on this side: the parse lives in
    /// the other process, so the pump reads the pipe instead of blocking in one
    /// call.
    pub fn begin_load(
        &mut self,
        url: &str,
        referrer_policy: Option<ReferrerPolicy>,
    ) -> Result<(), String> {
        if let Some((content_type, body)) = self.offline_document(url) {
            return self.load_with_headers(
                url,
                &body,
                vec![("content-type".to_string(), content_type)],
            );
        }
        let request = swiftforge_net::ResourceRequest::get(url, ResourceKind::Document);
        let response = self
            .broker
            .lock()
            .unwrap()
            .fetch_resource_with_policy(&request, referrer_policy)
            .map_err(|e| format!("{url}: {e}"))?;
        let headers = response.headers.clone();
        let body = response.into_resource().body;
        // The response headers carry the document's `Referrer-Policy`, which its
        // subresource requests must obey.
        self.broker
            .lock()
            .unwrap()
            .set_document_with_headers(url, &headers);
        self.session
            .load_with_headers(url, &body, headers)
            .map_err(|e| e.to_string())
    }

    /// Advance the load by at most `budget`. A frame commits it; a stopped load
    /// answers `Cancelled` at once, without waiting for a frame that will not
    /// come.
    pub fn pump_load(&mut self, budget: Duration) -> LoadPump {
        match self.session.pump(budget) {
            Ok(Some(_)) => {
                self.settle_frames();
                LoadPump::Committed
            }
            Ok(None) => match self.session.state() {
                SessionState::Cancelled => LoadPump::Cancelled,
                SessionState::Crashed(reason) => {
                    LoadPump::Failed(format!("renderer crashed: {reason}"))
                }
                _ => LoadPump::Running,
            },
            Err(e) => LoadPump::Failed(e.to_string()),
        }
    }

    /// Stop the load: the session goes to `Cancelled`, so no frame of the
    /// stopped document reaches the tab, and the renderer is told to let the
    /// document go (ADR 0054, D3).
    pub fn cancel_load(&mut self) -> Result<(), String> {
        self.session.stop().map_err(|e| e.to_string())
    }

    /// Hand a document to the renderer and wait for its first frame.
    ///
    /// A renderer that dies mid-load is recovered by the session itself: it
    /// starts a fresh process for the same site and puts the crash page up, so
    /// the tab shows something and [`Self::reload`] brings the real page back.
    /// The caller therefore gets a frame either way; only a renderer that cannot
    /// be replaced at all surfaces as an error.
    pub fn load(&mut self, url: &str, body: &[u8]) -> Result<(), String> {
        self.load_with_headers(url, body, Vec::new())
    }

    /// The same, with the headers the document arrived with, so the renderer
    /// can enforce the document's own policy.
    pub fn load_with_headers(
        &mut self,
        url: &str,
        body: &[u8],
        headers: Vec<(String, String)>,
    ) -> Result<(), String> {
        // The response headers carry the document's `Referrer-Policy`, which
        // its subresource requests must obey.
        self.broker
            .lock()
            .unwrap()
            .set_document_with_headers(url, &headers);
        self.session
            .load_with_headers(url, body, headers)
            .map_err(|e| e.to_string())?;
        self.wait_for_frame()?;
        self.settle_frames();
        Ok(())
    }

    /// Give isolated frames a moment to paint: the parent's first frame reports
    /// their boxes, but their pixels only arrive once their own processes have
    /// rendered. The wait is bounded, so a frame that never paints cannot hold
    /// the tab's first paint back.
    fn settle_frames(&mut self) {
        let deadline = Instant::now() + FRAME_SETTLE;
        while self.session.pending_child_frames() > 0 {
            if Instant::now() >= deadline {
                return;
            }
            if self.session.pump(Duration::from_millis(5)).is_err() {
                return;
            }
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if (width, height) == (self.width, self.height) {
            return;
        }
        self.width = width;
        self.height = height;
        if let Err(e) = self.session.resize(width, height) {
            let _ = e;
            return;
        }
        let _ = self.wait_for_frame();
    }

    pub fn render(&mut self) {
        if self.ask(QueryKind::Render).is_ok() {
            let _ = self.wait_for_frame();
        }
    }

    /// Tell the renderer the host's colour scheme. A page that has already
    /// painted repaints under the new scheme, so its pixels are picked up
    /// before the shell reads them; a page with no document yet only records
    /// the preference for the load that follows.
    pub fn set_color_scheme(&mut self, dark: bool) -> Result<(), String> {
        self.session
            .set_color_scheme(dark)
            .map_err(|e| e.to_string())?;
        if self.session.frame().is_some() {
            self.wait_for_frame()?;
        }
        Ok(())
    }


    /// Hand the renderer the URLs this tab visited, so the document's
    /// `:visited` rules match them on its next frame.
    pub fn set_session_history(&mut self, urls: &[String]) -> Result<(), String> {
        self.session.set_history(urls).map_err(|e| e.to_string())
    }

    pub fn eval(&mut self, src: &str) -> Result<(), String> {
        self.ask(QueryKind::Eval(src.to_string()))?;
        let _ = self.wait_for_frame();
        Ok(())
    }

    pub fn eval_number(&mut self, src: &str) -> Result<f64, String> {
        match self.ask(QueryKind::EvalNumber(src.to_string()))? {
            QueryValue::Number(n) => Ok(n),
            other => Err(format!("expected a number, got {other:?}")),
        }
    }

    pub fn eval_string(&mut self, src: &str) -> Result<String, String> {
        match self.ask(QueryKind::EvalString(src.to_string()))? {
            QueryValue::Text(text) => Ok(text),
            other => Err(format!("expected a string, got {other:?}")),
        }
    }

    /// The prompts this page raised and the shell has not shown yet.
    ///
    /// The renderer sends a `NeedPermission` while a script runs, so a prompt can
    /// arrive in the middle of a load, an evaluation or a click. The browser
    /// holds it here until the shell asks.
    pub fn take_permissions(&mut self) -> Vec<swiftforge_browser::PermissionPrompt> {
        self.session.take_permissions()
    }

    /// The granted notifications the renderer showed and the shell has not
    /// collected yet.
    pub fn take_notifications(&mut self) -> Vec<swiftforge_browser::DeliveredNotification> {
        self.session.take_notifications()
    }

    /// The media elements whose page read a picture and the shell has not lent
    /// one yet, as node ids (ADR 0077).
    pub fn take_media_demands(&mut self) -> Vec<u32> {
        self.session.take_media_demands()
    }

    /// Send the user's answer for `request_id` to the renderer. `false` when no
    /// prompt with that id waits.
    pub fn answer_permission(
        &mut self,
        request_id: u64,
        granted: bool,
        payload: Option<&str>,
    ) -> bool {
        self.session
            .answer_permission(request_id, granted, payload.map(str::to_string))
    }

    /// The accessibility tree of the renderer's document, as its own JSON.
    pub fn accessibility_json(&mut self) -> Result<String, String> {
        match self.ask(QueryKind::AccessibilityJson)? {
            QueryValue::Text(text) => Ok(text),
            other => Err(format!("expected a string, got {other:?}")),
        }
    }

    /// The matches of a find query in the renderer's painted text, as JSON.
    pub fn find_json(&mut self, query: &str) -> Result<String, String> {
        match self.ask(QueryKind::FindJson(query.to_string()))? {
            QueryValue::Text(text) => Ok(text),
            other => Err(format!("expected a string, got {other:?}")),
        }
    }

    /// The media elements of the renderer's document, as JSON, with the URLs
    /// resolved and the boxes from the frame it painted (ADR 0066).
    pub fn media_json(&mut self) -> Result<String, String> {
        match self.ask(QueryKind::MediaJson)? {
            QueryValue::Text(text) => Ok(text),
            other => Err(format!("expected a string, got {other:?}")),
        }
    }

    /// Hand one media element in the renderer's document the picture the host
    /// paints, so the page's own capture and canvas reads see it (ADR 0077).
    pub fn media_picture(
        &mut self,
        node: u32,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    ) -> Result<(), String> {
        self.ask(QueryKind::MediaPicture {
            node,
            width,
            height,
            rgba,
        })
        .map(|_| ())
    }

    /// Drive one media element in the renderer's document; whether it took it.
    pub fn media_command(
        &mut self,
        node: u32,
        command: &str,
        value: f64,
    ) -> Result<bool, String> {
        match self.ask(QueryKind::MediaCommand {
            node,
            command: command.to_string(),
            value,
        })? {
            QueryValue::Bool(accepted) => Ok(accepted),
            other => Err(format!("expected a bool, got {other:?}")),
        }
    }

    /// Follow the link at a viewport point; the answer carries its URL, policy
    /// and target in one round-trip.
    pub fn click(&mut self, x: f32, y: f32) -> Option<LinkInfo> {
        match self.ask(QueryKind::Click { x, y }) {
            Ok(QueryValue::Click(link)) => Some(link),
            _ => None,
        }
    }

    /// Resolve the link a new-tab click would open, without following it.
    pub fn click_in_new_tab(&mut self, x: f32, y: f32) -> Option<LinkInfo> {
        match self.ask(QueryKind::ClickInNewTab { x, y }) {
            Ok(QueryValue::Click(link)) => Some(link),
            _ => None,
        }
    }

    /// Move the pointer: whether the page repainted, and the link it landed on.
    pub fn pointer(&mut self, x: f32, y: f32) -> PointerResult {
        let result = match self.ask(QueryKind::Pointer { x, y }) {
            Ok(QueryValue::Pointer { changed, link }) => PointerResult { changed, link },
            _ => PointerResult {
                changed: false,
                link: None,
            },
        };
        if result.changed {
            // A repaint is waiting; pick its pixels up before the shell asks.
            let _ = self.wait_for_frame();
        }
        result
    }

    /// Scroll the isolated frame under a viewport point by `dy` CSS pixels.
    /// Returns whether a frame took the scroll.
    pub fn scroll_child(&mut self, x: f32, y: f32, dy: f32) -> bool {
        self.session
            .scroll_child_at(x, y, dy, Duration::from_millis(250))
    }

    /// Deliver a key to the page's focused element (or to the isolated frame the
    /// last click went into). Behind the request/reply model, the changed frame
    /// arrives on the next pick-up.
    pub fn key(&mut self, key: &str) -> bool {
        let consumed = matches!(
            self.ask(QueryKind::Key { key: key.to_string() }),
            Ok(QueryValue::Bool(true))
        );
        if consumed {
            // The edit repaints, and a focused frame paints in its own process:
            // pick the pixels up before the shell presents them.
            self.settle_frames();
        }
        consumed
    }

    /// Write one IME composition update into the page's focused element (or
    /// the isolated frame the last click went into).
    pub fn compose(&mut self, text: &str, commit: bool) -> bool {
        let taken = self.session.compose(text, commit, TIMEOUT);
        if taken {
            self.settle_frames();
        }
        taken
    }

    /// Start or extend a text selection by dragging from one viewport point to
    /// another. Answers whether an editable element took it.
    pub fn select(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) -> bool {
        let selected = matches!(
            self.ask(QueryKind::Select { x0, y0, x1, y1 }),
            Ok(QueryValue::Bool(true))
        );
        if selected {
            // The selection paints in the frame that holds the caret.
            self.settle_frames();
        }
        selected
    }

    /// Extend the current selection to a viewport point, as a Shift+click does.
    /// Answers whether an editable element held a selection to extend.
    pub fn extend_selection(&mut self, x: f32, y: f32) -> bool {
        let extended = matches!(
            self.ask(QueryKind::ExtendSelection { x, y }),
            Ok(QueryValue::Bool(true))
        );
        if extended {
            // The new focus end paints a longer band or a moved caret.
            self.settle_frames();
        }
        extended
    }

    /// The caret's box in viewport CSS pixels, where an input method points its
    /// candidate window. `None` when no editable element holds the caret.
    pub fn caret_rect(&mut self) -> Option<(f32, f32, f32, f32)> {
        match self.ask(QueryKind::CaretRect) {
            Ok(QueryValue::Rect {
                x,
                y,
                width,
                height,
            }) => Some((x, y, width, height)),
            _ => None,
        }
    }

    pub fn scroll_to(&mut self, y: f32) {
        if self.ask(QueryKind::SetScroll(y)).is_ok() {
            // The new offset arrives with the frame; without waiting, the
            // shell would read the previous one back.
            let _ = self.wait_for_frame();
        }
    }

    // These come from the state the renderer sends with every frame, so the
    // shell can poll them at display rate without a pipe round-trip each.

    pub fn scroll_y(&self) -> f32 {
        self.session.scroll_y()
    }

    pub fn content_height(&self) -> f32 {
        self.session.content_height()
    }

    pub fn has_animations(&self) -> bool {
        self.session.has_animations()
    }

    pub fn node_count(&self) -> usize {
        self.session.node_count()
    }

    pub fn display_items(&self) -> usize {
        self.session.display_items()
    }

    pub fn dispatch(&mut self, node: u32, event: &str) {
        if self
            .ask(QueryKind::DispatchEvent {
                node,
                event: event.to_string(),
            })
            .is_ok()
        {
            let _ = self.wait_for_frame();
        }
    }

    /// The last frame's pixels, width and height.
    pub fn pixels(&self) -> Option<(&[u8], u32, u32)> {
        self.session
            .frame()
            .map(|frame| (frame.rgba.as_slice(), frame.width, frame.height))
    }

    /// Rects the last frame reported as changed, in device pixels.
    pub fn damage(&self) -> &[swiftforge_ipc::Rect] {
        self.session.last_damage()
    }

    /// How far the last frame scrolled, in device pixels.
    pub fn damage_shift(&self) -> i32 {
        self.session.last_damage_shift()
    }

    /// The last frame's glyph runs, in the JSON shape the shell parses.
    pub fn text_runs_json(&self) -> Option<String> {
        let frame = self.session.frame()?;
        let mut out = String::from("[");
        for (i, run) in frame.text_runs.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            // `transform: rotate()` on the run or an ancestor, which the host
            // applies when it shapes the line.
            let rot = match run.rotation {
                Some((angle, cx, cy)) => format!("[{angle},{cx},{cy}]"),
                None => "null".to_string(),
            };
            out.push_str(&format!(
                "{{\"x\":{},\"y\":{},\"size\":{},\"family\":{},\"weight\":{},\"italic\":{},\"r\":{},\"g\":{},\"b\":{},\"text\":{},\"rot\":{}}}",
                run.x,
                run.baseline_y,
                run.font_size,
                json_escape(&run.family),
                run.weight,
                run.italic,
                run.color[0],
                run.color[1],
                run.color[2],
                json_escape(&run.text),
                rot
            ));
        }
        out.push(']');
        Some(out)
    }

    /// The document this tab's worker answers for `url`, when the browser's
    /// registry says one controls it (ADR 0058, D6). A worker that has no
    /// answer returns `None`, and the load uses the network as usual.
    fn offline_document(&mut self, url: &str) -> Option<(String, Vec<u8>)> {
        let origin = swiftforge_origin::Origin::from_page_url(url);
        // A host the browser owns answers first: it survives tabs, so a
        // navigation it supplied does not depend on this tab's process. A host
        // that declines leaves the document to the network, never to a second
        // realm in the renderer.
        if let Some(hosts) = self.worker_hosts.as_ref() {
            return match hosts.document(&origin, url) {
                Some(swiftforge_browser::service_workers::FetchAnswer::Response {
                    content_type,
                    body,
                    ..
                }) => Some((content_type, body)),
                // A declined document, a host that could not answer: the
                // network serves it.
                Some(_) | None => None,
            };
        }
        if self.service_workers.controller_for(&origin, url).is_none() {
            return None;
        }
        self.session.service_worker_document(url)
    }

    fn ask(&mut self, kind: QueryKind) -> Result<QueryValue, String> {
        // A renderer that went away surfaces as an error, never a silent 0.
        self.session.query(kind, TIMEOUT).map_err(|e| e.to_string())
    }

    fn wait_for_frame(&mut self) -> Result<(), String> {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            match self.session.pump(Duration::from_millis(20)) {
                Ok(Some(_)) => return Ok(()),
                Ok(None) => {
                    if let SessionState::Crashed(reason) = self.session.state() {
                        return Err(format!("renderer crashed: {reason}"));
                    }
                    if Instant::now() >= deadline {
                        return Err("renderer did not paint in time".into());
                    }
                }
                Err(e) => return Err(e.to_string()),
            }
        }
    }
}

impl Drop for RemotePage {
    fn drop(&mut self) {
        // Let go of this tab's document. Other tabs of the same site share the
        // renderer process (ADR 0010, D2), so dropping one page must not kill
        // their process; the session closes its target and the process exits
        // when it was the last one.
        self.session.close();
    }
}

fn kind_of(kind: swiftforge_ipc::ResourceKind) -> ResourceKind {
    match kind {
        swiftforge_ipc::ResourceKind::Document => ResourceKind::Document,
        swiftforge_ipc::ResourceKind::Style => ResourceKind::Style,
        swiftforge_ipc::ResourceKind::Script => ResourceKind::Script,
        swiftforge_ipc::ResourceKind::Module => ResourceKind::Module,
        swiftforge_ipc::ResourceKind::Image => ResourceKind::Image,
        swiftforge_ipc::ResourceKind::Font => ResourceKind::Font,
        swiftforge_ipc::ResourceKind::Other => ResourceKind::Other,
    }
}

fn credentials_of(credentials: IpcCredentials) -> Credentials {
    match credentials {
        IpcCredentials::Include => Credentials::Include,
        IpcCredentials::Omit => Credentials::Omit,
        IpcCredentials::SameOrigin => Credentials::SameOrigin,
    }
}

/// Where the renderer binary lives.
fn locate_renderer() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("SF_RENDERER_BIN") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    // App bundle: Contents/MacOS/<binary> → Contents/Resources/…
    if let Some(contents) = dir.parent() {
        let bundled = contents.join("Resources").join("swiftforge-renderer");
        if bundled.is_file() {
            return Some(bundled);
        }
    }
    // Cargo layout or a copied build.
    let sibling = dir.join("swiftforge-renderer");
    sibling.is_file().then_some(sibling)
}

/// Where the worker host binary lives. A host is not needed to show a page;
/// without one, the renderer's own realm answers controlled requests.
pub(crate) fn locate_worker_host() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("SF_WORKER_HOST_BIN") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    // App bundle: Contents/MacOS/<binary> → Contents/Resources/…
    if let Some(contents) = dir.parent() {
        let bundled = contents.join("Resources").join("swiftforge-worker-host");
        if bundled.is_file() {
            return Some(bundled);
        }
    }
    let sibling = dir.join("swiftforge-worker-host");
    sibling.is_file().then_some(sibling)
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
