//! The renderer process (ADR 0010, phase 3a/3c).
//!
//! It owns the engine — HTML, CSS, layout, raster — and nothing else. Documents
//! arrive from the browser process already fetched; stylesheets and images are
//! requested through it ([`Message::RequestResource`]); pixels leave through a
//! shared-memory buffer ([`Message::FrameBufferReady`] + [`Message::FrameShared`])
//! and glyph runs over the pipe. When this process dies, only this process dies.
//!
//! Classic scripts run here, and their `fetch` is **brokered**: the page's
//! fetcher turns a fetch into `RequestResource` and waits for the browser's
//! answer, so the renderer never needs a socket. Without a connection (unit
//! tests build a `Renderer` directly) the page gets a fetcher that refuses
//! everything — fail closed, never fall through to a local HTTP client. OS-level
//! socket denial arrives with the sandbox (phase 4).

mod brokered;
mod link;
mod resources;
pub mod sandbox;

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::rc::Rc;

use swiftforge_display::{DisplayList, Paint};
use swiftforge_ipc::{IpcError, LinkInfo, Message, QueryKind, QueryValue, Rect};
use swiftforge_origin::Origin;
use brokered::BrokeredFetch;
pub use link::Link;
use swiftforge_page::{InteractivePage, Viewport};

/// What a request was for, so its answer can be applied.
enum Pending {
    Style,
    Script { url: String },
    Image { raw: String, url: String },
}

/// A fetcher that refuses everything.
///
/// Used when the renderer has no [`Link`] to the browser. It must never fall
/// back to the built-in HTTP client: that would hand the renderer an
/// unrestrained socket, which ADR 0010 forbids.
struct NoNetwork;

impl swiftforge_net::Fetcher for NoNetwork {
    fn fetch(
        &self,
        _url: &str,
        _policy: swiftforge_net::RedirectPolicy,
    ) -> Result<swiftforge_net::Response, swiftforge_net::FetchError> {
        Err(swiftforge_net::FetchError::Transport(
            "renderer has no network access; script fetches are not brokered yet".into(),
        ))
    }
}

/// A shared-memory frame buffer the renderer writes into (phase 3b).
#[cfg(unix)]
struct SharedFrame {
    region: swiftforge_ipc::shm::SharedRegion,
    width: u32,
    height: u32,
}

/// What the renderer knows between messages.
pub struct Renderer {
    page: Option<InteractivePage>,
    /// The document source, kept so a resize can rebuild the page.
    html: Option<String>,
    url: String,
    origin: String,
    width: u32,
    height: u32,
    next_request: u64,
    pending: Vec<(u64, Pending)>,
    /// Stylesheets received for the current document, applied before painting.
    css: String,
    /// Whether `css` has been handed to the page for the current document.
    css_applied: bool,
    /// Classic script bodies by absolute URL, executed in document order.
    script_bodies: HashMap<String, Vec<u8>>,
    /// Whether frames go through shared memory (off forces copied frames).
    shared_frames: bool,
    /// The current shared frame buffer, when one has been negotiated.
    #[cfg(unix)]
    shared: Option<SharedFrame>,
    shared_counter: u64,
    /// The display list the shared buffer currently holds, so the next frame's
    /// damage is the diff of the two lists rather than a full-canvas compare.
    painted: Option<DisplayList>,
    /// A scroll already re-rasterized from the cached layout: the next frame
    /// needs no re-layout, only the pixel plumbing.
    scroll_repaint: bool,
    /// The per-session token from [`Message::Attach`]; shared-memory objects are
    /// named with it so the browser can tell its own buffers from a stranger's.
    /// Without one the renderer sends copied frames.
    token: Option<String>,
    /// Connection to the browser, installed by [`serve`]; script `fetch` needs
    /// it, and without it (unit tests) the page gets [`NoNetwork`].
    link: Option<Link>,
    /// Which document of this process this renderer is, as the browser named
    /// it. It goes into shared-memory names so two documents in one process
    /// cannot announce the same buffer.
    target: u64,
    /// Whether cross-site frames run in another process and are reported as
    /// boxes for the browser to composite (ADR 0010, out-of-process iframes).
    isolate_frames: bool,
    /// The host's colour scheme. Documents created after it was set inherit
    /// it, and `matchMedia` in their scripts answers with it.
    prefers_dark: bool,
}

impl Default for Renderer {
    fn default() -> Self {
        Self::new()
    }
}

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
            target: 0,
            isolate_frames: false,
            prefers_dark: false,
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

    /// Install the page's fetcher: brokered when a link exists, denied otherwise.
    fn install_fetcher(&self, page: &mut InteractivePage) {
        match &self.link {
            Some(link) => {
                page.set_fetcher(Rc::new(BrokeredFetch::new(link.clone(), self.target)))
            }
            None => page.set_fetcher(Rc::new(NoNetwork)),
        }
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
                page.set_prefers_dark(self.prefers_dark);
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
                    page.set_prefers_dark(self.prefers_dark);
                    page.set_page_url(self.url.clone());
                    page.apply_meta_csp();
                    page.set_isolate_cross_site_frames(self.isolate_frames);
                    self.install_fetcher(&mut page);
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
                let found = swiftforge_page::find::Find::of(page, query);
                (Ok(QueryValue::Text(found.to_json())), false)
            }
        }
    }

    /// A navigation the document asked for (`location.assign`), if any, as the
    /// message the browser handles.
    pub fn take_navigation(&mut self) -> Option<Message> {
        let nav = self.page.as_mut()?.take_navigation()?;
        Some(Message::NavigationRequested {
            url: nav.url,
            // A navigation is a `GET` unless a form submitted a body.
            method: match nav.method {
                swiftforge_net::Method::Post => swiftforge_ipc::NavMethod::Post,
                _ => swiftforge_ipc::NavMethod::Get,
            },
            body: nav.body,
        })
    }

    /// Whether a scroll has already rasterized a frame that is not sent yet.
    pub fn take_scroll_repaint(&mut self) -> bool {
        std::mem::take(&mut self.scroll_repaint)
    }

    /// Requests for the subresources of the current document.
    pub fn request_resources(&mut self) -> Vec<Message> {
        self.pending.clear();
        let Some(html) = self.html.clone() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for resource in resources::collect(&self.url, &html) {
            // CSP: a subresource the document's policy refuses is never
            // requested. The page logs the refusal on its own console; the
            // browser only sees console messages, so the new line is forwarded.
            let logged = self
                .page
                .as_ref()
                .map(|page| page.console_output().len())
                .unwrap_or(0);
            let allowed = match self.page.as_mut() {
                Some(page) => match resource.kind {
                    swiftforge_ipc::ResourceKind::Style => page.allow_stylesheet(&resource.url),
                    swiftforge_ipc::ResourceKind::Image => page.allow_image(&resource.url),
                    _ => page.allow_external_script(&resource.url),
                },
                None => true,
            };
            if !allowed {
                if let Some(page) = self.page.as_ref() {
                    let lines = page.console_output();
                    for line in lines.into_iter().skip(logged) {
                        out.push(Message::Console {
                            level: swiftforge_ipc::ConsoleLevel::Error,
                            text: line,
                        });
                    }
                }
                continue;
            }
            let id = self.next_request;
            self.next_request += 1;
            self.pending.push((
                id,
                match resource.kind {
                    swiftforge_ipc::ResourceKind::Style => Pending::Style,
                    swiftforge_ipc::ResourceKind::Script => Pending::Script {
                        url: resource.url.clone(),
                    },
                    _ => Pending::Image {
                        raw: resource.raw.clone(),
                        url: resource.url.clone(),
                    },
                },
            ));
            out.push(Message::RequestResource {
                request_id: id,
                url: resource.url,
                kind: resource.kind,
                credentials: swiftforge_ipc::Credentials::Include,
                referrer: Some(self.url.clone()),
            });
        }
        out
    }

    /// Apply one answer. Returns an console message when the browser could not
    /// supply the resource.
    pub fn apply_resource(
        &mut self,
        request_id: u64,
        _content_type: &str,
        body: &[u8],
    ) -> Option<Message> {
        let Some(pos) = self.pending.iter().position(|(id, _)| *id == request_id) else {
            return None;
        };
        let (_, pending) = self.pending.remove(pos);
        match pending {
            Pending::Style => {
                if !body.is_empty() {
                    self.css.push_str(&String::from_utf8_lossy(body));
                    self.css.push('\n');
                }
                None
            }
            Pending::Script { url } => {
                if !body.is_empty() {
                    self.script_bodies.insert(url, body.to_vec());
                }
                None
            }
            Pending::Image { raw, url } => {
                let _ = swiftforge_render::cache_image(&url, body);
                let _ = swiftforge_render::cache_image(&raw, body);
                None
            }
        }
    }

    /// Drop a failed request from the pending list.
    pub fn fail_resource(&mut self, request_id: u64, reason: &str) -> Message {
        self.pending.retain(|(id, _)| *id != request_id);
        Message::Console {
            level: swiftforge_ipc::ConsoleLevel::Error,
            text: format!("resource failed: {reason}"),
        }
    }

    pub fn has_pending_resources(&self) -> bool {
        !self.pending.is_empty()
    }

    /// The stylesheets received so far, applied to the page before painting.
    pub fn apply_stylesheets(&mut self) {
        if self.css.is_empty() || self.css_applied {
            return;
        }
        if let Some(page) = self.page.as_mut() {
            page.add_author_css(&self.css);
            self.css_applied = true;
        }
    }

    /// Execute the document's classic scripts in order. Errors become console
    /// messages; a failing script never stops the ones after it.
    pub fn run_scripts(&mut self) -> Vec<Message> {
        let url = self.url.clone();
        let bodies = std::mem::take(&mut self.script_bodies);
        let Some(page) = self.page.as_mut() else {
            return Vec::new();
        };
        let errors = page.run_scripts(&bodies, &url);
        self.script_bodies = bodies;
        errors
            .into_iter()
            .map(|text| Message::Console {
                level: swiftforge_ipc::ConsoleLevel::Error,
                text,
            })
            .collect()
    }

    /// Execute the document's module scripts. Their import graphs are fetched
    /// through the browser, so this can block on the pipe.
    pub fn run_module_scripts(&mut self) -> Vec<Message> {
        let url = self.url.clone();
        let Some(page) = self.page.as_mut() else {
            return Vec::new();
        };
        page.run_module_scripts(&url)
            .into_iter()
            .map(|text| Message::Console {
                level: swiftforge_ipc::ConsoleLevel::Error,
                text,
            })
            .collect()
    }

    /// Fire the document's `DOMContentLoaded` and `load` once its module scripts
    /// have run. A module is deferred, so a page that adds its listeners there
    /// (Speedometer's start button does) starts before these events. The page
    /// fires them only once.
    pub fn fire_load_events(&mut self) {
        if let Some(page) = self.page.as_mut() {
            page.fire_load_events_once();
        }
    }

    /// Render the current document into frame messages (empty when there is no
    /// document, or the canvas is too large to send over the pipe).
    pub fn render(&mut self) -> Vec<Message> {
        self.apply_stylesheets();
        let Some(page) = self.page.as_mut() else {
            return Vec::new();
        };
        page.render();
        self.frame_messages()
    }

    /// The messages for the page's current canvas, without re-rendering it.
    ///
    /// Used after a scroll, which has already re-rasterized from the cached
    /// display list.
    pub fn frame_messages(&mut self) -> Vec<Message> {
        let Some(page) = self.page.as_mut() else {
            return Vec::new();
        };
        let Some(canvas) = page.canvas() else {
            return Vec::new();
        };
        let width = canvas.width as u32;
        let height = canvas.height as u32;
        // Copied frames are capped by the IPC frame limit; a viewport above
        // that needs shared memory (phase 3b).
        if canvas.pixels.len() > swiftforge_ipc::MAX_FRAME_BYTES / 2 {
            return vec![Message::LimitExceeded {
                resource: "frame".into(),
                limit: (swiftforge_ipc::MAX_FRAME_BYTES / 2) as u64,
            }];
        }
        let text_runs: Vec<swiftforge_ipc::TextRun> = page
            .text_runs()
            .iter()
            .map(|run| swiftforge_ipc::TextRun {
                x: run.x,
                baseline_y: run.baseline_y,
                font_size: run.font_size,
                family: run.font.family.clone(),
                weight: run.font.weight,
                italic: run.font.italic,
                color: [run.color.0, run.color.1, run.color.2],
                text: run.text.clone(),
                rotation: run.rotation.map(|r| (r.angle, r.cx, r.cy)),
            })
            .collect();
        let state = Message::FrameState {
            scroll_y: page.scroll_y(),
            content_height: page.content_height(),
            has_animations: page.has_animations(),
            node_count: page.node_count() as u32,
            display_items: page.display_items() as u32,
        };
        let damage = {
            let current = page.display_list();
            let damage = list_damage(self.painted.as_ref(), current, width, height);
            if let Some(list) = current {
                self.painted = Some(list.clone());
            }
            damage
        };
        // The boxes of frames this page did not render, reported before the
        // frame they belong to so the browser can composite the children over
        // it. Sent every frame: at most a few boxes, and the browser only
        // spawns a child when the box's URL or size actually changed.
        let boxes: Vec<swiftforge_ipc::FrameBox> = page
            .isolated_frames()
            .iter()
            .map(|frame| swiftforge_ipc::FrameBox {
                node: frame.node.0,
                url: frame.url.clone(),
                x: frame.x.round() as i32,
                // The page reports document coordinates; the canvas is scrolled.
                y: (frame.y - page.scroll_y()).round() as i32,
                width: frame.width.max(1.0).round() as u32,
                height: frame.height.max(1.0).round() as u32,
            })
            .collect();
        let mut out = vec![state];
        if self.isolate_frames {
            out.push(Message::FrameBoxes { boxes });
        }
        let mut shared = None;
        if self.shared_frames {
            shared = shared_frame_messages(
                &mut self.shared,
                &mut self.shared_counter,
                self.target,
                self.token.as_deref(),
                &canvas.pixels,
                width,
                height,
                damage,
                text_runs.clone(),
            );
        }
        match shared {
            Some(mut messages) => out.append(&mut messages),
            None => {
                // Sharing is off or unavailable: a full frame over the pipe.
                self.shared_frames = false;
                out.push(Message::FrameReady {
                    width,
                    height,
                    damage: vec![Rect {
                        x: 0,
                        y: 0,
                        width,
                        height,
                    }],
                });
                out.push(Message::Frame {
                    width,
                    height,
                    rgba: canvas.pixels.clone(),
                    text_runs,
                });
            }
        }
        out
    }


    pub fn url(&self) -> &str {
        &self.url
    }
}

/// How the renderer should behave when serving a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServeOptions {
    /// Frames through shared memory; `false` forces copies over the pipe.
    pub shared_frames: bool,
}

impl Default for ServeOptions {
    fn default() -> Self {
        ServeOptions {
            shared_frames: true,
        }
    }
}

/// Write `pixels` into the shared buffer and describe what changed.
///
/// Only the rows and columns that differ from the buffer's previous contents
/// are copied, so a static page repaint writes nothing at all. Returns `None`
/// when the caller should send a copied frame instead.
#[cfg(unix)]
fn shared_frame_messages(
    slot: &mut Option<SharedFrame>,
    counter: &mut u64,
    target: u64,
    token: Option<&str>,
    pixels: &[u8],
    width: u32,
    height: u32,
    damage: Damage,
    text_runs: Vec<swiftforge_ipc::TextRun>,
) -> Option<Vec<Message>> {
    let mut out = Vec::new();
    let needs_buffer = slot.as_ref().map_or(true, |shared| {
        shared.width != width || shared.height != height || shared.region.len() < pixels.len()
    });
    if needs_buffer {
        // A buffer nobody can attribute to this session is not worth creating:
        // the browser would have to guess whether the name is ours.
        // POSIX shm names are capped at 31 characters on Darwin, which is why
        // the token is 16 hex digits rather than a full 128-bit one.
        let token = token?;
        *counter += 1;
        // The target keeps two documents of one site (one process) from
        // announcing the same object name.
        let name = format!("/sf-{token}-{target}-{counter}");
        match swiftforge_ipc::shm::SharedRegion::create(&name, pixels.len()) {
            Ok(region) => {
                out.push(Message::FrameBufferReady {
                    name,
                    width,
                    height,
                });
                *slot = Some(SharedFrame {
                    region,
                    width,
                    height,
                });
            }
            Err(err) => {
                eprintln!("swiftforge-renderer: shared frames unavailable: {err}");
                return None;
            }
        }
    }
    let shared = slot.as_mut()?;
    let len = pixels.len();
    // A fresh buffer holds nothing, so everything is damaged.
    // A fresh buffer holds nothing, so everything is damaged and nothing can
    // be shifted.
    let damage = if needs_buffer {
        Damage::everything(width, height)
    } else {
        damage
    };
    {
        let region = shared.region.as_mut_slice();
        for rect in &damage.rects {
            copy_rect(&mut region[..len], pixels, width, *rect);
        }
    }
    out.push(Message::FrameReady {
        width,
        height,
        damage: damage.rects.clone(),
    });
    out.push(Message::FrameShared {
        width,
        height,
        damage: damage.rects,
        shift: damage.shift,
        text_runs,
    });
    Some(out)
}

#[cfg(not(unix))]
fn shared_frame_messages(
    _slot: &mut (),
    _counter: &mut u64,
    _target: u64,
    _token: Option<&str>,
    _pixels: &[u8],
    _width: u32,
    _height: u32,
    _damage: Damage,
    _text_runs: Vec<swiftforge_ipc::TextRun>,
) -> Option<Vec<Message>> {
    None
}

/// What a new frame changes about the last one: rects to restamp, and a scroll
/// the reader should apply to its own pixels first.
#[derive(Debug, Clone, PartialEq)]
struct Damage {
    rects: Vec<Rect>,
    shift: i32,
}

impl Damage {
    fn everything(width: u32, height: u32) -> Self {
        Damage {
            rects: full_rect(width, height),
            shift: 0,
        }
    }
}

/// The whole canvas.
fn full_rect(width: u32, height: u32) -> Vec<Rect> {
    vec![Rect {
        x: 0,
        y: 0,
        width,
        height,
    }]
}

/// The pixels a display-list diff says changed.
///
/// Two identical lists rasterize to identical pixels, so the diff is the
/// damage: unchanged pixels are never copied, and a change in one box does not
/// ship the rest of the frame.
fn list_damage(
    previous: Option<&DisplayList>,
    current: Option<&DisplayList>,
    width: u32,
    height: u32,
) -> Damage {
    let none = Damage {
        rects: Vec::new(),
        shift: 0,
    };
    let Some(current) = current else {
        return none;
    };
    let Some(previous) = previous else {
        return Damage::everything(width, height);
    };
    // A scroll translates the whole list: the reader can shift its own pixels
    // and restamp only the band that scrolled into view.
    if let Some((rects, shift)) = translated_damage(previous, current, width, height) {
        return Damage { rects, shift };
    }
    // Trim unchanged head and tail so an inserted or removed item damages
    // itself instead of everything after it.
    let (old_count, new_count) = (previous.items.len(), current.items.len());
    let mut prefix = 0;
    while prefix < old_count
        && prefix < new_count
        && previous.items[prefix] == current.items[prefix]
    {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < old_count.saturating_sub(prefix)
        && suffix < new_count.saturating_sub(prefix)
        && previous.items[old_count - 1 - suffix] == current.items[new_count - 1 - suffix]
    {
        suffix += 1;
    }
    if prefix == old_count && prefix == new_count {
        return none;
    }
    let changed_old = &previous.items[prefix..old_count - suffix];
    let changed_new = &current.items[prefix..new_count - suffix];
    let mut rects: Vec<Rect> = Vec::new();
    for item in changed_old.iter().chain(changed_new.iter()) {
        if let Some(rect) = paint_bounds(&item.paint, width, height) {
            rects.push(rect);
        }
    }
    if rects.is_empty() {
        return none;
    }
    let merged = merge_rects(rects);
    // Many scattered changes are cheaper to ship as one frame than as dozens of
    // rects; the same goes for damage covering most of the canvas.
    let covered: u64 = merged
        .iter()
        .map(|r| u64::from(r.width) * u64::from(r.height))
        .sum();
    let area = u64::from(width) * u64::from(height);
    if merged.len() > 32 || covered * 10 >= area * 6 {
        return Damage::everything(width, height);
    }
    Damage {
        rects: merged,
        shift: 0,
    }
}

/// The band exposed by a pure vertical translation of the list, or `None` when
/// the two lists are not the same list moved.
fn translated_damage(
    previous: &DisplayList,
    current: &DisplayList,
    width: u32,
    height: u32,
) -> Option<(Vec<Rect>, i32)> {
    if previous.items.is_empty() || previous.items.len() != current.items.len() {
        return None;
    }
    let mut shift: Option<f32> = None;
    for (old, new) in previous.items.iter().zip(current.items.iter()) {
        if old.node != new.node {
            return None;
        }
        let dy = paint_shift(&old.paint, &new.paint)?;
        match shift {
            None => shift = Some(dy),
            Some(existing) if (existing - dy).abs() <= 0.01 => {}
            Some(_) => return None,
        }
    }
    let dy = shift?;
    let band = dy.abs().ceil();
    if band < 0.5 {
        // Identical position: the head/tail trim handles it.
        return None;
    }
    let band = band.min(height as f32) as u32;
    if band == 0 {
        return None;
    }
    let y = if dy < 0.0 { height - band } else { 0 };
    Some((
        vec![Rect {
            x: 0,
            y: y as i32,
            width,
            height: band,
        }],
        dy.round() as i32,
    ))
}

/// The vertical offset between two paint ops, when they differ by nothing else.
fn paint_shift(old: &Paint, new: &Paint) -> Option<f32> {
    match (old, new) {
        (
            Paint::FillRect {
                rect: a,
                color: c1,
                border_radius: r1,
                opacity: o1,
            },
            Paint::FillRect {
                rect: b,
                color: c2,
                border_radius: r2,
                opacity: o2,
            },
        ) if c1 == c2
            && r1 == r2
            && o1 == o2
            && a.x == b.x
            && a.width == b.width
            && a.height == b.height =>
        {
            Some(b.y - a.y)
        }
        (
            Paint::Gradient {
                rect: a,
                gradient: g1,
                border_radius: r1,
                opacity: o1,
            },
            Paint::Gradient {
                rect: b,
                gradient: g2,
                border_radius: r2,
                opacity: o2,
            },
        ) if g1 == g2
            && r1 == r2
            && o1 == o2
            && a.x == b.x
            && a.width == b.width
            && a.height == b.height =>
        {
            Some(b.y - a.y)
        }
        (
            Paint::BorderRect {
                rect: a,
                colors: c1,
                border_radius: r1,
                top: t1,
                right: ri1,
                bottom: b1,
                left: le1,
                opacity: o1,
                styles: s1,
            },
            Paint::BorderRect {
                rect: b,
                colors: c2,
                border_radius: r2,
                top: t2,
                right: ri2,
                bottom: b2,
                left: le2,
                opacity: o2,
                styles: s2,
            },
        ) if c1 == c2
            && r1 == r2
            && s1 == s2
            && t1 == t2
            && ri1 == ri2
            && b1 == b2
            && le1 == le2
            && o1 == o2
            && a.x == b.x
            && a.width == b.width
            && a.height == b.height =>
        {
            Some(b.y - a.y)
        }
        (
            Paint::BoxShadow {
                rect: a,
                inset: in1,
                border_radius: r1,
                dx: dx1,
                dy: dy1,
                blur: bl1,
                spread: sp1,
                color: c1,
                opacity: o1,
            },
            Paint::BoxShadow {
                rect: b,
                inset: in2,
                border_radius: r2,
                dx: dx2,
                dy: dy2,
                blur: bl2,
                spread: sp2,
                color: c2,
                opacity: o2,
            },
        ) if c1 == c2
            && in1 == in2
            && r1 == r2
            && dx1 == dx2
            && dy1 == dy2
            && bl1 == bl2
            && sp1 == sp2
            && o1 == o2
            && a.x == b.x
            && a.width == b.width
            && a.height == b.height =>
        {
            Some(b.y - a.y)
        }
        (
            Paint::Image {
                rect: a,
                pixels: p1,
                img_width: w1,
                img_height: h1,
            },
            Paint::Image {
                rect: b,
                pixels: p2,
                img_width: w2,
                img_height: h2,
            },
        ) if w1 == w2
            && h1 == h2
            && p1.len() == p2.len()
            && a.x == b.x
            && a.width == b.width
            && a.height == b.height =>
        {
            Some(b.y - a.y)
        }
        (
            Paint::TextRun {
                x: x1,
                baseline_y: y1,
                font_size: f1,
                font: face1,
                color: c1,
                text: t1,
                ..
            },
            Paint::TextRun {
                x: x2,
                baseline_y: y2,
                font_size: f2,
                font: face2,
                color: c2,
                text: t2,
                ..
            },
        ) if x1 == x2 && f1 == f2 && face1 == face2 && c1 == c2 && t1 == t2 => Some(y2 - y1),
        _ => None,
    }
}

/// The device-pixel box a paint op covers, clamped to the canvas. Text runs are
/// excluded: glyphs are shaped by the host from [`swiftforge_ipc::Message`]'s
/// text runs, and `render_without_text` paints no pixels for them.
fn paint_bounds(paint: &Paint, width: u32, height: u32) -> Option<Rect> {
    let (x, y, w, h) = match paint {
        Paint::FillRect { rect, .. }
        | Paint::Gradient { rect, .. }
        | Paint::BorderRect { rect, .. }
        | Paint::Image { rect, .. } => (rect.x, rect.y, rect.width, rect.height),
        // An outer shadow reaches past the box by its offset, spread and blur;
        // an inset one is contained by the padding box it is handed.
        Paint::BoxShadow { rect, dx, dy, blur, spread, inset: false, .. } => {
            let reach = blur.max(0.0) / 2.0 + 1.0;
            let grow = spread + reach;
            (
                rect.x + dx - grow,
                rect.y + dy - grow,
                rect.width + grow * 2.0,
                rect.height + grow * 2.0,
            )
        }
        Paint::BoxShadow { rect, inset: true, .. } => (rect.x, rect.y, rect.width, rect.height),
        Paint::TextRun { .. } => return None,
    };
    let (max_w, max_h) = (width as f32, height as f32);
    let x0 = x.floor().max(0.0).min(max_w);
    let y0 = y.floor().max(0.0).min(max_h);
    let x1 = (x + w).ceil().max(0.0).min(max_w);
    let y1 = (y + h).ceil().max(0.0).min(max_h);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(Rect {
        x: x0 as i32,
        y: y0 as i32,
        width: (x1 - x0) as u32,
        height: (y1 - y0) as u32,
    })
}

/// Merge overlapping or touching rects so a band of changes ships as one.
fn merge_rects(mut rects: Vec<Rect>) -> Vec<Rect> {
    loop {
        let mut merged = Vec::with_capacity(rects.len());
        let mut absorbed = false;
        for rect in rects.drain(..) {
            match merged.iter_mut().find(|existing| touches(existing, &rect)) {
                Some(existing) => {
                    *existing = union(existing, &rect);
                    absorbed = true;
                }
                None => merged.push(rect),
            }
        }
        rects = merged;
        if !absorbed {
            return rects;
        }
    }
}

fn touches(a: &Rect, b: &Rect) -> bool {
    let (ax1, ay1) = (a.x + a.width as i32, a.y + a.height as i32);
    let (bx1, by1) = (b.x + b.width as i32, b.y + b.height as i32);
    const SLACK: i32 = 2;
    a.x <= bx1 + SLACK
        && b.x <= ax1 + SLACK
        && a.y <= by1 + SLACK
        && b.y <= ay1 + SLACK
}

fn union(a: &Rect, b: &Rect) -> Rect {
    let x0 = a.x.min(b.x);
    let y0 = a.y.min(b.y);
    let x1 = (a.x + a.width as i32).max(b.x + b.width as i32);
    let y1 = (a.y + a.height as i32).max(b.y + b.height as i32);
    Rect {
        x: x0,
        y: y0,
        width: (x1 - x0) as u32,
        height: (y1 - y0) as u32,
    }
}

/// Copy the pixels inside `rect` from `src` into `dst` (both full frames).
#[cfg(unix)]
fn copy_rect(dst: &mut [u8], src: &[u8], width: u32, rect: Rect) {
    let stride = width as usize * 4;
    if stride == 0 {
        return;
    }
    let rows = src.len() / stride;
    let x0 = rect.x.max(0) as usize * 4;
    let span = rect.width.max(0) as usize * 4;
    let y0 = rect.y.max(0) as usize;
    let y1 = ((rect.y + rect.height as i32).max(0) as usize).min(rows);
    for y in y0..y1 {
        let row = y * stride;
        let from = row + x0;
        let to = (from + span).min(row + stride);
        if to > from && to <= dst.len() && to <= src.len() {
            dst[from..to].copy_from_slice(&src[from..to]);
        }
    }
}

/// Serve one browser connection until the pipe closes or `Shutdown` arrives.
pub fn serve<R: Read + 'static, W: Write + 'static>(reader: R, writer: W) -> Result<(), IpcError> {
    serve_with(reader, writer, ServeOptions::default())
}

/// Serve with explicit options (tests use this to force copied frames).
pub fn serve_with<R: Read + 'static, W: Write + 'static>(
    reader: R,
    writer: W,
    options: ServeOptions,
) -> Result<(), IpcError> {
    let link = Link::new(reader, writer);
    let mut documents = Documents::new(link, options);
    while let Some(msg) = documents.link.next()? {
        match msg {
            Message::Shutdown => break,
            Message::Attach { token } => documents.attach(token),
            Message::CloseTarget { target } => documents.close(target),
            Message::ToTarget { target, inner } => {
                // An envelope may not smuggle the other side's verbs past the
                // direction check, and envelopes do not nest.
                if inner.direction() != swiftforge_ipc::Direction::BrowserToRenderer
                    || inner.target().is_some()
                {
                    documents.protocol_error(
                        target,
                        format!("malformed envelope around {}", inner.name()),
                    )?;
                    continue;
                }
                documents.handle(target, *inner)?;
            }
            other => {
                if other.direction() != swiftforge_ipc::Direction::BrowserToRenderer {
                    documents.protocol_error(
                        0,
                        format!("renderer received a message it may not send: {}", other.name()),
                    )?;
                    continue;
                }
                // An unscoped message addresses the single document at 0, which
                // is what a one-document client speaks.
                documents.handle(0, other)?;
            }
        }
    }
    Ok(())
}

/// The documents one renderer process hosts, keyed by the browser's target id.
///
/// Process-per-site (ADR 0010, D2) means one sandboxed process serves every tab
/// of a site. Each tab is a target here: it has its own `Renderer` — page, DOM,
/// counters and frame buffer — and shares only the process, the pipe and the
/// sandbox. Killing one tab's document drops its buffer; the process lives on.
struct Documents {
    link: Link,
    token: Option<String>,
    shared_frames: bool,
    targets: HashMap<u64, Renderer>,
}

impl Documents {
    fn new(link: Link, options: ServeOptions) -> Self {
        Documents {
            link,
            token: None,
            shared_frames: options.shared_frames,
            targets: HashMap::new(),
        }
    }

    fn attach(&mut self, token: String) {
        for renderer in self.targets.values_mut() {
            renderer.handle(&Message::Attach {
                token: token.clone(),
            });
        }
        self.token = Some(token);
    }

    fn close(&mut self, target: u64) {
        // Dropping the renderer drops its shared buffer, and the creator
        // unlinks it, so a closed tab leaves no object behind.
        self.targets.remove(&target);
    }

    /// Send `msg` on behalf of `target`. Everything but target 0 is scoped, so
    /// the browser can tell whose frame it just received.
    fn send(&self, target: u64, msg: Message) -> Result<(), IpcError> {
        if target == 0 {
            return self.link.send(&msg);
        }
        self.link.send(&Message::FromTarget {
            target,
            inner: Box::new(msg),
        })
    }

    fn protocol_error(&self, target: u64, text: String) -> Result<(), IpcError> {
        self.send(
            target,
            Message::Console {
                level: swiftforge_ipc::ConsoleLevel::Error,
                text,
            },
        )
    }

    fn renderer(&mut self, target: u64) -> Renderer {
        let mut renderer = Renderer::new();
        renderer.set_link(self.link.clone());
        renderer.set_shared_frames(self.shared_frames);
        renderer.set_target(target);
        if let Some(token) = &self.token {
            renderer.handle(&Message::Attach {
                token: token.clone(),
            });
        }
        renderer
    }

    /// Handle one message for one document, replying on its behalf.
    fn handle(&mut self, target: u64, msg: Message) -> Result<(), IpcError> {
        // Taken out of the map for the duration of the call so the renderer and
        // the link can be borrowed at the same time; it goes back in below.
        let mut renderer = match self.targets.remove(&target) {
            Some(renderer) => renderer,
            None => self.renderer(target),
        };
        if let Message::Query { request_id, kind } = &msg {
            let (result, repaint) = renderer.answer(kind);
            let reply = match result {
                Ok(value) => Message::QueryResult {
                    request_id: *request_id,
                    value,
                },
                Err(reason) => Message::QueryFailed {
                    request_id: *request_id,
                    reason,
                },
            };
            self.send(target, reply)?;
            let mut frames = if repaint {
                renderer.render()
            } else if renderer.take_scroll_repaint() {
                renderer.frame_messages()
            } else {
                Vec::new()
            };
            for frame in frames.drain(..) {
                self.send(target, frame)?;
            }
            if let Some(navigation) = renderer.take_navigation() {
                self.send(target, navigation)?;
            }
            self.targets.insert(target, renderer);
            return Ok(());
        }
        let scheme_changed = matches!(&msg, Message::SetColorScheme { .. });
        let mut out = renderer.handle(&msg);
        // The commit goes out before the subresources it governs: the browser
        // applies the document's referrer policy to them, and a script's `fetch`
        // runs below, before the first frame exists.
        for reply in out.drain(..) {
            self.send(target, reply)?;
        }
        if renderer.needs_render(&msg) {
            // Ask the browser for the document's subresources, then apply the
            // answers before painting.
            for request in renderer.request_resources() {
                self.send(target, request)?;
            }
            self.collect_resources(target, &mut renderer)?;
            for console in renderer.run_scripts() {
                out.push(console);
            }
            for console in renderer.run_module_scripts() {
                out.push(console);
            }
            // The document's scripts are done, so its deferred work can start:
            // `DOMContentLoaded` reaches a page that bootstraps from it.
            renderer.fire_load_events();
            out.extend(renderer.render());
            // A script may have asked to navigate: the browser loads it.
            if let Some(navigation) = renderer.take_navigation() {
                out.push(navigation);
            }
        } else if scheme_changed {
            // A scheme change styles an already-running document: no script
            // runs again, only the cascade and the pixels.
            out.extend(renderer.render());
        }
        for reply in out {
            self.send(target, reply)?;
        }
        self.targets.insert(target, renderer);
        Ok(())
    }

    /// Read answers until every request is settled. Anything else that arrives
    /// in the meantime (a resize, a stop, another tab's message) is handled or
    /// deferred, never dropped.
    fn collect_resources(
        &mut self,
        target: u64,
        renderer: &mut Renderer,
    ) -> Result<(), IpcError> {
        // A malformed peer must not spin here forever.
        let mut budget = 256usize;
        while renderer.has_pending_resources() {
            if budget == 0 {
                return Ok(());
            }
            budget -= 1;
            match self.link.next_raw()? {
                None => return Ok(()),
                Some(Message::ResourceReady {
                    request_id,
                    content_type,
                    body,
                    ..
                }) => {
                    if let Some(console) =
                        renderer.apply_resource(request_id, &content_type, &body)
                    {
                        self.send(target, console)?;
                    }
                }
                Some(Message::ResourceFailed { request_id, reason }) => {
                    let console = renderer.fail_resource(request_id, &reason);
                    self.send(target, console)?;
                }
                Some(Message::Shutdown) => {
                    self.link.defer(Message::Shutdown);
                    return Ok(());
                }
                Some(Message::ToTarget {
                    target: t,
                    inner,
                }) if t == target => match *inner {
                    Message::Resize { width, height } => {
                        renderer.width = width;
                        renderer.height = height;
                    }
                    Message::Shutdown => {
                        self.link.defer(Message::Shutdown);
                        return Ok(());
                    }
                    other => self.link.defer(Message::ToTarget {
                        target: t,
                        inner: Box::new(other),
                    }),
                },
                Some(other) => self.link.defer(other),
            }
        }
        Ok(())
    }
}

/// Entry point used by the binary: serve stdio with the default options.
pub fn serve_stdio() -> io::Result<()> {
    serve_stdio_with(&[])
}

/// Serve stdio, reading options from the process arguments. The binary passes
/// its own `args` here so tests can spawn it with different behaviour.
pub fn serve_stdio_with(args: &[String]) -> io::Result<()> {
    // `--sandbox-check` confines this process and reports what the profile
    // actually permits, so the confinement can be asserted from outside.
    if args.iter().any(|a| a == "--sandbox-check") {
        // Baseline before confinement: proves the service we probe is really
        // there, so "denied" later is the sandbox and not a missing service.
        println!(
            "mach-lookup-before={}",
            if sandbox::mach_lookup(sandbox::MACH_PROBE_SERVICE) {
                "found"
            } else {
                "absent"
            }
        );
        if let Err(err) = sandbox::apply() {
            println!("sandbox-apply=error:{err}");
            return Ok(());
        }
        for probe in sandbox::probe() {
            println!(
                "{}={}",
                probe.name,
                if probe.allowed { "allowed" } else { "denied" }
            );
        }
        return io::stdout().flush();
    }
    let options = ServeOptions {
        shared_frames: !args.iter().any(|a| a == "--no-shared-frames"),
    };
    // Confine before the first message is read, and refuse to serve when that
    // is impossible: a renderer that quietly runs unsandboxed would still be
    // handed hostile documents (ADR 0010, D6). `--no-sandbox` is the explicit
    // escape hatch; there is no silent one, including on platforms that have no
    // sandbox implementation yet.
    if let Err(err) = sandbox::confine(args) {
        return Err(io::Error::other(format!(
            "cannot confine this renderer ({err}); pass --no-sandbox to run without a sandbox"
        )));
    }
    let stdout = io::stdout();
    let writer = io::BufWriter::new(stdout);
    serve_with(io::stdin(), writer, options).map_err(io::Error::other)
}

#[cfg(all(test, unix))]
mod damage_tests {
    use super::*;
    use swiftforge_display::{DisplayItem, Rect as Box};

    fn boxed(x: f32, y: f32, width: f32, height: f32) -> Box {
        Box {
            x,
            y,
            width,
            height,
        }
    }

    fn fill(node: u32, rect: Box, colour: (u8, u8, u8)) -> DisplayItem {
        DisplayItem {
            node,
            clip: None,
            paint: Paint::FillRect {
                rect,
                color: colour,
                border_radius: 0.0,
                opacity: 1.0,
            },
        }
    }

    fn list(items: Vec<DisplayItem>) -> DisplayList {
        DisplayList::from_items(items)
    }

    #[test]
    fn identical_lists_damage_nothing() {
        let page = list(vec![
            fill(1, boxed(0.0, 0.0, 200.0, 150.0), (255, 255, 255)),
            fill(2, boxed(10.0, 10.0, 40.0, 20.0), (255, 0, 0)),
        ]);
        let damage = list_damage(Some(&page), Some(&page), 200, 150);
        assert!(damage.rects.is_empty());
        assert_eq!(damage.shift, 0);
    }

    #[test]
    fn a_changed_box_is_reported_tightly() {
        let before = list(vec![
            fill(1, boxed(0.0, 0.0, 200.0, 150.0), (255, 255, 255)),
            fill(2, boxed(10.0, 10.0, 40.0, 20.0), (255, 0, 0)),
        ]);
        let after = list(vec![
            fill(1, boxed(0.0, 0.0, 200.0, 150.0), (255, 255, 255)),
            fill(2, boxed(10.0, 10.0, 40.0, 20.0), (0, 0, 255)),
        ]);
        let damage = list_damage(Some(&before), Some(&after), 200, 150);
        assert_eq!(
            damage.rects,
            vec![Rect {
                x: 10,
                y: 10,
                width: 40,
                height: 20
            }]
        );
    }

    #[test]
    fn far_apart_changes_stay_separate() {
        let before = list(vec![
            fill(1, boxed(0.0, 0.0, 20.0, 20.0), (255, 0, 0)),
            fill(2, boxed(0.0, 120.0, 20.0, 20.0), (255, 0, 0)),
        ]);
        let after = list(vec![
            fill(1, boxed(0.0, 0.0, 20.0, 20.0), (0, 255, 0)),
            fill(2, boxed(0.0, 120.0, 20.0, 20.0), (0, 0, 255)),
        ]);
        let damage = list_damage(Some(&before), Some(&after), 200, 150);
        assert_eq!(damage.rects.len(), 2, "{damage:?}");
        assert!(damage.rects.iter().all(|r| r.width == 20 && r.height == 20));
    }

    #[test]
    fn a_translated_list_damages_the_exposed_band() {
        let before = list(vec![
            fill(1, boxed(0.0, 0.0, 200.0, 2000.0), (255, 255, 255)),
            fill(2, boxed(0.0, 10.0, 40.0, 40.0), (255, 0, 0)),
        ]);
        let after = list(vec![
            fill(1, boxed(0.0, -40.0, 200.0, 2000.0), (255, 255, 255)),
            fill(2, boxed(0.0, -30.0, 40.0, 40.0), (255, 0, 0)),
        ]);
        // Content moved up 40 px: the reader shifts its own pixels and only
        // the bottom 40 rows are new.
        let damage = list_damage(Some(&before), Some(&after), 200, 150);
        assert_eq!(
            damage.rects,
            vec![Rect {
                x: 0,
                y: 110,
                width: 200,
                height: 40
            }]
        );
        assert_eq!(damage.shift, -40);
    }

    #[test]
    fn an_inserted_item_only_damages_itself() {
        let before = list(vec![
            fill(1, boxed(0.0, 0.0, 20.0, 20.0), (255, 0, 0)),
            fill(2, boxed(0.0, 20.0, 20.0, 20.0), (0, 255, 0)),
            fill(3, boxed(0.0, 40.0, 20.0, 20.0), (0, 0, 255)),
        ]);
        let after = list(vec![
            fill(1, boxed(0.0, 0.0, 20.0, 20.0), (255, 0, 0)),
            fill(9, boxed(100.0, 60.0, 10.0, 10.0), (0, 0, 0)),
            fill(2, boxed(0.0, 20.0, 20.0, 20.0), (0, 255, 0)),
            fill(3, boxed(0.0, 40.0, 20.0, 20.0), (0, 0, 255)),
        ]);
        assert_eq!(
            list_damage(Some(&before), Some(&after), 200, 150).rects,
            vec![Rect {
                x: 100,
                y: 60,
                width: 10,
                height: 10
            }]
        );
    }

    #[test]
    fn a_new_list_damages_everything() {
        let page = list(vec![fill(1, boxed(0.0, 0.0, 20.0, 20.0), (255, 0, 0))]);
        assert_eq!(
            list_damage(None, Some(&page), 200, 150).rects,
            full_rect(200, 150)
        );
    }

    #[test]
    fn text_changes_paint_nothing() {
        let before = list(vec![DisplayItem {
            node: 1,
            clip: None,
            paint: Paint::TextRun {
                x: 0.0,
                baseline_y: 20.0,
                font_size: 16.0,
                font: Default::default(),
                color: (0, 0, 0),
                text: "hello".into(),
                letter_spacing: 0.0,
                word_spacing: 0.0,
            },
        }]);
        let after = list(vec![DisplayItem {
            node: 1,
            clip: None,
            paint: Paint::TextRun {
                x: 0.0,
                baseline_y: 20.0,
                font_size: 16.0,
                font: Default::default(),
                color: (0, 0, 0),
                text: "world".into(),
                letter_spacing: 0.0,
                word_spacing: 0.0,
            },
        }]);
        assert!(list_damage(Some(&before), Some(&after), 200, 150)
            .rects
            .is_empty());
    }

    #[test]
    fn shared_buffer_copies_the_rects_it_advertises() {
        let pixels = [0u8, 128, 0, 255].repeat(8 * 6);
        let mut slot = None;
        let mut counter = 0;
        let rect = Rect {
            x: 2,
            y: 1,
            width: 3,
            height: 2,
        };
        let messages = shared_frame_messages(
            &mut slot,
            &mut counter,
            0,
            Some("unit-test"),
            &pixels,
            8,
            6,
            Damage {
                rects: vec![rect],
                shift: 0,
            },
            Vec::new(),
        )
        .expect("frame");
        // The buffer was created, so the whole frame is copied and reported.
        let damage = messages
            .iter()
            .find_map(|m| match m {
                Message::FrameShared { damage, .. } => Some(damage.clone()),
                _ => None,
            })
            .expect("FrameShared");
        assert_eq!(damage, full_rect(8, 6));
        let shared = slot.as_ref().expect("buffer");
        let region = shared.region.as_slice();
        // Row 1, pixels 2..5.
        let from = ((1 * 8 + 2) * 4) as usize;
        assert_eq!(&region[from..from + 4], &[0, 128, 0, 255]);
    }
}

#[cfg(all(test, unix))]
mod envelope_tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::net::UnixStream;
    use swiftforge_ipc::{encode_frame, FrameReader};

    #[test]
    fn a_renderer_rejects_an_envelope_it_may_not_receive() {
        let (mut browser, renderer) = UnixStream::pair().expect("socketpair");
        let writer = renderer.try_clone().expect("clone");
        let serve = std::thread::spawn(move || serve_with(renderer, writer, ServeOptions::default()));

        // A renderer may only send `FromTarget`; wrapping one in `ToTarget` is
        // an attempt to smuggle the other side's verbs past the direction
        // check. It must be refused, not handled.
        let smuggled = Message::ToTarget {
            target: 4,
            inner: Box::new(Message::FromTarget {
                target: 4,
                inner: Box::new(Message::Shutdown),
            }),
        };
        browser
            .write_all(&encode_frame(&smuggled).expect("encode"))
            .expect("write");
        browser
            .write_all(&encode_frame(&Message::Shutdown).expect("encode"))
            .expect("write");
        serve.join().expect("serve thread").expect("serve");

        let mut reader = FrameReader::new(browser);
        let reply = reader.read_frame().expect("read").expect("a reply");
        match reply {
            Message::FromTarget { target, inner } => {
                assert_eq!(target, 4, "the refusal must go to the tab that sent it");
                assert!(
                    matches!(*inner, Message::Console { .. }),
                    "expected a console error, got {}",
                    inner.name()
                );
            }
            other => panic!("expected a scoped console error, got {}", other.name()),
        }
    }
}

#[cfg(all(test, unix))]
mod token_tests {
    use super::*;

    fn load(renderer: &mut Renderer) {
        let html = b"<html><body style='margin:0'><div style='width:100px;height:80px;background:#ff0000'></div></body></html>";
        renderer.handle(&Message::Resize {
            width: 100,
            height: 80,
        });
        renderer.handle(&Message::LoadDocument {
            request_id: 1,
            url: "https://site.test/".into(),
            body: html.to_vec(),
            content_type: "text/html".into(),
            headers: Vec::new(),
        });
    }

    #[test]
    fn frames_are_copied_without_a_session_token() {
        let mut renderer = Renderer::new();
        load(&mut renderer);
        let messages = renderer.render();
        let names: Vec<&str> = messages.iter().map(|m| m.name()).collect();
        assert!(
            messages
                .iter()
                .all(|m| !matches!(m, Message::FrameBufferReady { .. })),
            "shared memory was offered without a token: {names:?}"
        );
        assert!(
            messages
                .iter()
                .any(|m| matches!(m, Message::Frame { .. })),
            "no frame at all: {names:?}"
        );
    }

    #[test]
    fn shared_buffers_are_named_with_the_attached_token() {
        let mut renderer = Renderer::new();
        // A 16-hex-digit token, as the browser issues: POSIX shm names are
        // capped at 31 characters on Darwin.
        renderer.handle(&Message::Attach {
            token: "0123456789abcdef".into(),
        });
        load(&mut renderer);
        let messages = renderer.render();
        let name = messages
            .iter()
            .find_map(|m| match m {
                Message::FrameBufferReady { name, .. } => Some(name.clone()),
                _ => None,
            })
            .expect("shared buffer");
        assert_eq!(name, "/sf-0123456789abcdef-0-1");
        assert!(name.len() <= 31, "{name} is longer than a POSIX shm name");
    }
}

#[cfg(test)]
mod color_scheme_tests {
    use super::*;

    /// The browser's theme must reach the document's cascade: a renderer told
    /// the host went dark repaints its page with the dark variant.
    #[test]
    fn a_dark_color_scheme_repaints_the_document() {
        let mut renderer = Renderer::new();
        renderer.handle(&Message::LoadDocument {
            request_id: 1,
            url: "https://site.test/".into(),
            body: b"<html><head><style>div{width:100px;height:80px;background:#ffffff}\n@media (prefers-color-scheme: dark){div{background:#101010}}</style></head><body style='margin:0'><div></div></body></html>".to_vec(),
            content_type: "text/html".into(),
            headers: Vec::new(),
        });
        renderer.handle(&Message::SetColorScheme { dark: true });
        let messages = renderer.render();
        let pixel = messages
            .iter()
            .find_map(|m| match m {
                Message::Frame { rgba, .. } => Some([rgba[0], rgba[1], rgba[2], rgba[3]]),
                _ => None,
            })
            .expect("frame");
        assert_eq!(pixel, [16, 16, 16, 255]);
    }
}
