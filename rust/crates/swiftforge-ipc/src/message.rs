//! The wire protocol between the browser process and a renderer.
//!
//! Every message declares which side may send it; transports enforce that with
//! [`Message::direction`] so neither side can be driven with the other's verbs.

use serde::{Deserialize, Serialize};

/// Correlates a renderer's request with the browser's answer.
pub type RequestId = u64;

/// Which end of the pipe a message travels from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Direction {
    BrowserToRenderer,
    RendererToBrowser,
}

/// A damaged rectangle, in device pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// An `<iframe>` whose document is rendered by another process.
///
/// The parent renderer paints nothing inside this box — it must not even see
/// the frame's document — and reports the box so the browser can composite the
/// child renderer's pixels over it (out-of-process iframes, ADR 0010).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FrameBox {
    /// The iframe's DOM node id in the parent document.
    pub node: u32,
    /// The absolute URL of the frame document.
    pub url: String,
    /// Box in the parent's viewport coordinates, which are the canvas's.
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// A run of text the host rasterizes with its own text stack.
///
/// The engine's software canvas deliberately paints no glyphs
/// (`render_without_text`); text leaves the renderer as runs, exactly what the
/// AppKit shell already consumes from `sf_page_text_runs_json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextRun {
    /// Left edge, in device pixels.
    pub x: f32,
    /// Baseline, in device pixels.
    pub baseline_y: f32,
    /// Font size, in device pixels.
    pub font_size: f32,
    /// The family the run is set in, already resolved from the CSS list (empty
    /// means the system UI font).
    pub family: String,
    /// CSS `font-weight`, 1..=1000 (400 is normal).
    pub weight: u16,
    /// `font-style: italic`/`oblique`.
    pub italic: bool,
    /// Fill colour.
    pub color: [u8; 3],
    pub text: String,
    /// `transform: rotate()` on the run or an ancestor: the angle in radians
    /// (clockwise) and the pivot, in device pixels. `None` = upright.
    #[serde(default)]
    pub rotation: Option<(f32, f32, f32)>,
}

/// One service worker registration, as the browser reports it (ADR 0058, D5).
///
/// The registry lives in the browser process: the renderer asks, and this is
/// what comes back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerRegistration {
    /// The worker script, absolute.
    pub script_url: String,
    /// The scope URL whose path the worker answers for.
    pub scope: String,
    /// The lifecycle state's token: `installing`, `installed`, `activating`,
    /// `activated` or `redundant`.
    pub state: String,
}

/// A question for the renderer, answered with `QueryResult`.
///
/// These used to be synchronous FFI calls into the engine; out of process they
/// are round-trips, so the shell's blocking API survives the split unchanged.
/// Method of a navigation a renderer asked for. A form can send a body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NavMethod {
    Get,
    Post,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum QueryKind {
    /// Run a script; the value is `Null` (the FFI status only).
    Eval(String),
    /// Run a script and return its numeric result.
    EvalNumber(String),
    /// Run a script and return its string result.
    EvalString(String),
    /// Hit-test a viewport point and follow links; the value is a `Click` with
    /// everything the embedder needs, or `Null`.
    Click { x: f32, y: f32 },
    /// Hit-test a viewport point for a click that opens a new tab: the link is
    /// returned as a `Click` without being followed, including inside an
    /// isolated frame, so the embedding browser keeps the frame's document.
    ClickInNewTab { x: f32, y: f32 },
    /// The pointer moved to a viewport point: whether the page changed (a
    /// `:hover` rule started or stopped matching) and the link now under the
    /// pointer. One round-trip per move.
    Pointer { x: f32, y: f32 },
    /// Scroll (fast path: re-rasterize the cached layout).
    SetScroll(f32),
    /// Re-run style, layout and raster (animation ticks).
    Render,
    ScrollY,
    ContentHeight,
    HasAnimations,
    NodeCount,
    DisplayItems,
    /// Dispatch an event to a node, then repaint.
    DispatchEvent { node: u32, event: String },
    /// Deliver one key to the focused element (a printable character, or a named
    /// key such as `Backspace`/`Enter`). The value says whether a text control
    /// took it.
    Key { key: String },
    /// Write one IME composition update into the focused control or
    /// `contenteditable` host: `text` replaces the marked text written before,
    /// and `commit` ends the composition with `compositionend`. The value says
    /// whether an editable element took it.
    Composition { text: String, commit: bool },
    /// Start or extend a text selection by dragging from one viewport point to
    /// another: `(x0, y0)` is the anchor and `(x1, y1)` the focus. The value is
    /// whether an editable element took it.
    Select { x0: f32, y0: f32, x1: f32, y1: f32 },
    /// Extend the current selection to a viewport point, as a Shift+click does:
    /// the anchor stays and the focus moves. The value is whether an editable
    /// element held a selection to extend.
    ExtendSelection { x: f32, y: f32 },
    /// The caret's box in viewport CSS pixels, where an input method points its
    /// candidate window, answered as `Rect` (or `Null` when no editable element
    /// holds the caret).
    CaretRect,
    /// The accessibility tree as JSON, in the shape `swiftforge-page`'s
    /// `AccessibilityTree::to_json` writes, answered as `Text`.
    ///
    /// The tree is built where the document is: roles, states and frames come
    /// from the layout the renderer measured, so the shell must not rebuild it
    /// from a DOM snapshot.
    AccessibilityJson,
    /// Every match of a query in the painted text, as JSON (the shape
    /// `swiftforge-page`'s `Find::to_json` writes), answered as `Text`.
    FindJson(String),
    /// The document a service worker controls, for a navigation (ADR 0058,
    /// D6). The renderer answers with the worker's bytes when the worker it
    /// hosts has them, or an error: the browser then loads from the network.
    ServiceWorkerDocument(String),
    /// The page's media elements, as JSON (the shape `swiftforge-page`'s
    /// `InteractivePage::media_json` writes), answered as `Text`.
    ///
    /// Built where the document and its layout are: the resolved URL comes from
    /// the page and the rect from the frame it painted (ADR 0066, phase 1).
    MediaJson,
    /// Drive one media element's transport: `play`, `pause`, or `seek` to
    /// `value` seconds. The value says whether the element took it.
    MediaCommand { node: u32, command: String, value: f64 },
    /// One picture the host paints for a media element, as straight RGBA: the
    /// confined renderer decodes nothing (ADR 0066), so the page's own
    /// `captureStream()` and canvas reads answer this picture (ADR 0077).
    MediaPicture {
        node: u32,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
}

/// One Cache Storage operation, as the browser runs it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CacheOp {
    Open { name: String },
    Names,
    DeleteCache { name: String },
    Put {
        name: String,
        method: String,
        url: String,
        status: u16,
        content_type: String,
        body: Vec<u8>,
    },
    Match { name: String, method: String, url: String },
    MatchAll { method: String, url: String },
    Delete { name: String, method: String, url: String },
    Keys { name: String },
}

/// One stored response, as it crosses the pipe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheEntry {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
}

/// What the browser answered a [`CacheOp`] with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CacheResult {
    Unit,
    Bool(bool),
    Names(Vec<String>),
    Keys(Vec<(String, String)>),
    Entry(Option<CacheEntry>),
    /// The operation was refused, with the message the page should see.
    Error(String),
}

/// The answer to a [`QueryKind`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum QueryValue {
    Null,
    Number(f64),
    /// A box in viewport CSS pixels.
    Rect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
    Text(String),
    Bool(bool),
    /// Where a followed link points and what it named alongside it.
    Click(LinkInfo),
    /// What a pointer move changed and what it landed on.
    Pointer { changed: bool, link: Option<LinkInfo> },
    /// A document a service worker answered: its bytes and content type.
    Document { content_type: String, body: Vec<u8> },
}

/// A link's destination and the policy and target it named.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkInfo {
    pub url: String,
    pub referrer_policy: Option<String>,
    pub target: Option<String>,
}

impl LinkInfo {
    /// The wire form of a page hit test's link, naming its policy as the
    /// header value the loader takes.
    pub fn new(url: String, no_referrer: bool, target: Option<String>) -> Self {
        Self {
            url,
            referrer_policy: no_referrer.then(|| "no-referrer".to_string()),
            target,
        }
    }
}

/// Input delivered to the renderer by the browser process.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum InputEvent {
    Key { code: u32, pressed: bool },
    Text { ch: char },
    Scroll { dx: f32, dy: f32 },
    PointerDown { button: u8, x: i32, y: i32 },
    PointerUp { button: u8, x: i32, y: i32 },
    PointerMove { x: i32, y: i32 },
}

/// What a subresource is for. Mirrors `swiftforge_net::ResourceKind`; kept here
/// so the wire format does not depend on engine crates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResourceKind {
    Document,
    Style,
    Script,
    Module,
    Image,
    Font,
    Other,
}

/// Whether a request may carry and store cookies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Credentials {
    Include,
    Omit,
    SameOrigin,
}

/// Console severity, as the renderer reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConsoleLevel {
    Log,
    Warn,
    Error,
}

/// What a worker answers a `fetch` event with, as it travels over the pipe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FetchOutcome {
    /// `respondWith` answered: this status, content type and body.
    Response {
        status: u16,
        content_type: String,
        body: Vec<u8>,
    },
    /// The worker did not answer: the network takes the request.
    Fallback,
    /// `respondWith` threw: the request fails.
    Failed(String),
}

/// A browser ↔ renderer message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Message {
    // ---- browser -> renderer ----
    /// Load this document body (already fetched and vetted by the browser) as
    /// the frame's new document.
    LoadDocument {
        request_id: RequestId,
        url: String,
        body: Vec<u8>,
        content_type: String,
        /// The response headers the document arrived with, so the renderer can
        /// apply the document's own `Content-Security-Policy`.
        headers: Vec<(String, String)>,
    },
    /// Start a new document at `url`; the renderer answers with
    /// `RequestResource { kind: Document }`.
    Navigate { request_id: RequestId, url: String },
    /// The renderer's new document is now the one displayed.
    Commit { url: String },
    /// The document asked to navigate itself (script `location.assign`). A frame
    /// is loaded by the browser in the same session; a top-level page is the
    /// embedder's to navigate.
    NavigationRequested {
        url: String,
        method: NavMethod,
        /// Encoded body of a form submission (`post` only).
        body: Option<String>,
    },
    Resize { width: u32, height: u32 },
    Input(InputEvent),
    /// Body of a resource the renderer asked for.
    ResourceReady {
        request_id: RequestId,
        status: u16,
        content_type: String,
        body: Vec<u8>,
    },
    /// A resource the renderer asked for could not be loaded.
    ResourceFailed { request_id: RequestId, reason: String },
    /// Bytes of a live body (an event stream) the renderer asked for with
    /// `OpenStream`, as they arrive. A body with no end never becomes a
    /// `ResourceReady`: waiting for its last byte would wait forever.
    StreamChunk { request_id: RequestId, bytes: Vec<u8> },
    /// The live body ended: at its end, or with the browser's reason.
    StreamEnd {
        request_id: RequestId,
        reason: Option<String>,
    },
    /// Cancel in-flight work; the frame keeps rendering its current document.
    Stop,
    /// Ask the renderer something about its document.
    Query {
        request_id: RequestId,
        kind: QueryKind,
    },
    /// Whether frames from another site are rendered in their own process and
    /// reported as boxes ([`Message::FrameBoxes`]) instead of in this one.
    /// Off by default: an embedder without a frame loader could not feed a
    /// child renderer, so isolation is opt-in.
    SetFrameIsolation { enabled: bool },
    /// The host's colour scheme, so `prefers-color-scheme` and `matchMedia`
    /// answer for the system theme. The renderer keeps it for documents loaded
    /// after this message and repaints the one it has.
    SetColorScheme { dark: bool },
    /// The URLs this tab's session visited, so `:visited` rules match the links
    /// that point at them. The renderer keeps the list for documents loaded
    /// after this message, and applies it to the one it holds.
    SetHistory { urls: Vec<String> },
    /// The user's answer to [`Message::NeedPermission`]: settle the prompt
    /// `request_id` on the document that raised it. `payload` carries the text
    /// of a granted clipboard read, or `latitude,longitude,accuracy` for a
    /// granted position; it is unused otherwise.
    ///
    /// The renderer resolves the prompt on its own page; the page's callbacks
    /// then run at its next task, as they do for an in-process page.
    PermissionAnswer {
        request_id: u64,
        granted: bool,
        payload: Option<String>,
    },
    /// Answer to `Query`.
    QueryResult {
        request_id: RequestId,
        value: QueryValue,
    },
    /// The query could not be answered (script error, no document).
    QueryFailed {
        request_id: RequestId,
        reason: String,
    },
    /// Report the last frames and hang up.
    Shutdown,
    /// The answer to `RegisterWorker`, `GetRegistration`, `ControllerFor` or
    /// `ActivateWorker`: one registration, or `None` when the origin has none.
    WorkerRegistered {
        request_id: RequestId,
        registration: Option<WorkerRegistration>,
    },
    /// A registration was refused. `kind` is the spec's error name
    /// (`SecurityError` or `TypeError`) and `message` the reason.
    WorkerRefused {
        request_id: RequestId,
        kind: String,
        message: String,
    },
    /// The answer to `UnregisterWorker`.
    WorkerRemoved { request_id: RequestId, removed: bool },
    /// The browser asks the worker that controls `url` for its answer before
    /// the network (ADR 0058, D6). The worker runs in this renderer, so the
    /// event travels here and the browser carries on: the answer comes back in
    /// `ServiceWorkerFetchAnswer`, or the deadline gives the request to the
    /// network. `id` names this event and nothing else.
    ServiceWorkerFetch {
        id: u64,
        url: String,
        method: String,
    },
    /// Run one Cache Storage operation for a page whose store is the browser's
    /// (ADR 0010: storage belongs to the browser). The answer is a
    /// `CacheAnswer` with the same `request_id`.
    CacheRequest {
        request_id: u64,
        origin: String,
        op: CacheOp,
    },
    /// The answer to a `CacheRequest`.
    CacheAnswer {
        request_id: u64,
        result: CacheResult,
    },
    /// This browser answers controlled requests from worker host processes of
    /// its own (ADR 0058, D2), so this renderer must not start a realm: two
    /// realms would load the worker's script twice and hold two copies of its
    /// state. A browser without a host sends nothing, and the renderer keeps
    /// its realm.
    ServiceWorkerHosted {
        hosted: bool,
    },
    /// Address the rest of this message to one document inside a renderer
    /// process that hosts several (process-per-site). This lets one process
    /// serve two tabs of the same site without teaching every message a target
    /// id. The bounced verb must still be one the browser may send; the
    /// renderer rejects an envelope that hides the other side's messages.
    ToTarget { target: u64, inner: Box<Message> },
    /// The browser is done with `target`: the renderer drops that document and
    /// its frame buffer and keeps serving the others. The browser also sends
    /// this when it moves the tab to another site's process.
    CloseTarget { target: u64 },

    // ---- renderer -> browser ----
    /// The renderer wants a resource. The browser decides identity headers,
    /// cookies, and the actual fetch; the renderer never talks to the network.
    RequestResource {
        request_id: RequestId,
        url: String,
        kind: ResourceKind,
        credentials: Credentials,
        referrer: Option<String>,
    },
    /// The renderer wants a live body: a response whose bytes arrive over time
    /// and may never end (an event stream). The browser answers with
    /// `StreamChunk`s and one `StreamEnd`, so the page reads it as it arrives
    /// instead of waiting for a body that has no last byte.
    OpenStream {
        request_id: RequestId,
        url: String,
        kind: ResourceKind,
        credentials: Credentials,
        referrer: Option<String>,
    },
    /// The answer to `ServiceWorkerFetch`: what the worker said about a request
    /// the browser offered it before the network.
    ServiceWorkerFetchAnswer { id: u64, outcome: FetchOutcome },
    /// `document.cookie` write, or another origin-scoped change the browser
    /// must arbitrate.
    SetCookie { url: String, header: String },
    /// A feature needs a permission decision (camera, clipboard, …).
    ///
    /// `request_id` is the id the page's own permission table gave the request,
    /// so the answer settles exactly that one and nothing else. `detail` is the
    /// part a prompt must show (a notification's text, the text a clipboard
    /// write wants to store); it is empty for the rest.
    NeedPermission {
        request_id: u64,
        origin: String,
        feature: String,
        detail: String,
    },
    /// A page read a media element's picture and the host has not lent one yet.
    ///
    /// The demand travels at the moment of the read, not with the next painted
    /// frame: a page whose script waits for its first captured picture would
    /// otherwise wait for a repaint it does not cause (ADR 0077).
    MediaPictureWanted { node: u32 },
    /// A granted notification the page showed, for the browser's notification
    /// centre. The renderer cannot show an OS notification itself, so the text
    /// it was granted to show travels here once.
    NotificationShown {
        title: String,
        body: String,
        /// The document that showed it, as its origin key.
        origin: String,
    },
    Console { level: ConsoleLevel, text: String },
    /// The page registered a worker. The browser owns the registry (ADR 0058,
    /// D5), so the renderer asks instead of keeping one that would die with its
    /// document.
    RegisterWorker {
        request_id: RequestId,
        /// The document's origin, as its own load named it.
        origin: String,
        script_url: String,
        /// Absolute scope; `None` means the script's own directory.
        scope: Option<String>,
    },
    /// The origin's registration, whatever its state.
    GetRegistration { request_id: RequestId, origin: String },
    /// The worker that controls `url`, when one does.
    ControllerFor {
        request_id: RequestId,
        origin: String,
        url: String,
    },
    /// Move the origin's registration to activated.
    ActivateWorker { request_id: RequestId, origin: String },
    /// Drop the origin's registration.
    UnregisterWorker { request_id: RequestId, origin: String },
    /// The renderer committed a new document at `url`.
    DidCommit {
        url: String,
        origin: String,
        /// The document's effective `Referrer-Policy`, as its wire token, when
        /// it named one (response header, or `<meta name="referrer">` when the
        /// header did not). Only the renderer reads the document, so it is the
        /// only side that knows a `<meta>`; the browser applies the policy to
        /// the subresources it fetches, and still composes the value itself.
        referrer_policy: Option<String>,
    },
    /// The cross-site frames of the current canvas, which this renderer did not
    /// render. Sent before the frame they belong to; the browser composites the
    /// child processes' pixels into those boxes.
    FrameBoxes { boxes: Vec<FrameBox> },
    /// Per-frame state the browser caches for its host, so polling these at
    /// 60 Hz costs no round-trip each. Sent before the frame it describes, so a
    /// frame delivered to the host already has its state.
    FrameState {
        scroll_y: f32,
        content_height: f32,
        has_animations: bool,
        node_count: u32,
        display_items: u32,
    },
    /// The browser opens the session with the token the renderer must use when
    /// naming shared-memory objects. A buffer whose name does not carry this
    /// token is not this session's and must not be mapped.
    Attach {
        token: String,
    },
    /// The renderer created (or re-created) its frame buffer in shared memory.
    /// Pixels are written there; only this notice and the glyph runs travel
    /// the pipe (phase 3b).
    FrameBufferReady {
        name: String,
        width: u32,
        height: u32,
    },
    /// The shared buffer announced by `FrameBufferReady` holds a new frame.
    ///
    /// `shift` is the vertical scroll the reader should apply to its own copy
    /// before patching `damage` (negative moves pixels up). `damage` lists the
    /// only rectangles that then need new pixels; an empty list with a zero
    /// shift means the frame is identical to the last one.
    FrameShared {
        width: u32,
        height: u32,
        damage: Vec<Rect>,
        shift: i32,
        text_runs: Vec<TextRun>,
    },
    /// A frame was produced and is ready to composite.
    FrameReady {
        width: u32,
        height: u32,
        damage: Vec<Rect>,
    },
    /// The pixels of the frame announced by `FrameReady` (RGBA8, row-major).
    /// Copied over the pipe in phase 3a; shared memory replaces this later.
    Frame {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
        /// Glyph runs, painted by the host over `rgba`. A frame without these
        /// renders a page with no text.
        text_runs: Vec<TextRun>,
    },
    /// The renderer hit a resource limit (memory, nodes, script time).
    LimitExceeded { resource: String, limit: u64 },
    /// Replies about one document inside a process that hosts several. Every
    /// answer the renderer gives for a scoped request comes back in one of
    /// these, so the browser can hand it to the right tab.
    FromTarget { target: u64, inner: Box<Message> },
}

impl Message {
    /// Which side is allowed to send this message.
    pub fn direction(&self) -> Direction {
        match self {
            Message::LoadDocument { .. }
            | Message::Navigate { .. }
            | Message::Commit { .. }
            | Message::Resize { .. }
            | Message::Input(_)
            | Message::ResourceReady { .. }
            | Message::ResourceFailed { .. }
            | Message::StreamChunk { .. }
            | Message::StreamEnd { .. }
            | Message::Attach { .. }
            | Message::Query { .. }
            | Message::SetFrameIsolation { .. }
            |             Message::SetColorScheme { .. }
            | Message::SetHistory { .. }
            | Message::PermissionAnswer { .. }
            | Message::ToTarget { .. }
            | Message::CloseTarget { .. }
            | Message::WorkerRegistered { .. }
            | Message::WorkerRefused { .. }
            | Message::WorkerRemoved { .. }
            | Message::ServiceWorkerFetch { .. }
            | Message::ServiceWorkerHosted { .. }
            | Message::CacheAnswer { .. }
            | Message::Stop
            | Message::Shutdown => Direction::BrowserToRenderer,

            Message::RequestResource { .. }
            | Message::OpenStream { .. }
            | Message::CacheRequest { .. }
            | Message::ServiceWorkerFetchAnswer { .. }
            | Message::SetCookie { .. }
            | Message::NeedPermission { .. }
            | Message::MediaPictureWanted { .. }
            | Message::RegisterWorker { .. }
            | Message::GetRegistration { .. }
            | Message::ControllerFor { .. }
            | Message::ActivateWorker { .. }
            | Message::UnregisterWorker { .. }
            | Message::NotificationShown { .. }
            | Message::Console { .. }
            | Message::DidCommit { .. }
            | Message::NavigationRequested { .. }
            | Message::FrameBoxes { .. }
            | Message::FrameReady { .. }
            | Message::FrameState { .. }
            | Message::FrameBufferReady { .. }
            | Message::FrameShared { .. }
            | Message::Frame { .. }
            | Message::QueryResult { .. }
            | Message::QueryFailed { .. }
            | Message::LimitExceeded { .. }
            | Message::FromTarget { .. } => Direction::RendererToBrowser,
        }
    }

    /// The target this message is scoped to, if it is scoped.
    pub fn target(&self) -> Option<u64> {
        match self {
            Message::ToTarget { target, .. }
            | Message::FromTarget { target, .. }
            | Message::CloseTarget { target } => Some(*target),
            _ => None,
        }
    }

    /// Short name for logs and diagnostics.
    pub fn name(&self) -> &'static str {
        match self {
            Message::LoadDocument { .. } => "LoadDocument",
            Message::Navigate { .. } => "Navigate",
            Message::Commit { .. } => "Commit",
            Message::NavigationRequested { .. } => "NavigationRequested",
            Message::Resize { .. } => "Resize",
            Message::Input(_) => "Input",
            Message::ResourceReady { .. } => "ResourceReady",
            Message::ResourceFailed { .. } => "ResourceFailed",
            Message::StreamChunk { .. } => "StreamChunk",
            Message::StreamEnd { .. } => "StreamEnd",
            Message::Query { .. } => "Query",
            Message::QueryResult { .. } => "QueryResult",
            Message::QueryFailed { .. } => "QueryFailed",
            Message::SetFrameIsolation { .. } => "SetFrameIsolation",
            Message::SetColorScheme { .. } => "SetColorScheme",
            Message::SetHistory { .. } => "SetHistory",
            Message::FrameBoxes { .. } => "FrameBoxes",
            Message::Stop => "Stop",
            Message::Shutdown => "Shutdown",
            Message::ToTarget { .. } => "ToTarget",
            Message::FromTarget { .. } => "FromTarget",
            Message::CloseTarget { .. } => "CloseTarget",
            Message::WorkerRegistered { .. } => "WorkerRegistered",
            Message::WorkerRefused { .. } => "WorkerRefused",
            Message::WorkerRemoved { .. } => "WorkerRemoved",
            Message::ServiceWorkerFetch { .. } => "ServiceWorkerFetch",
            Message::ServiceWorkerHosted { .. } => "ServiceWorkerHosted",
            Message::CacheRequest { .. } => "CacheRequest",
            Message::CacheAnswer { .. } => "CacheAnswer",
            Message::ServiceWorkerFetchAnswer { .. } => "ServiceWorkerFetchAnswer",
            Message::RegisterWorker { .. } => "RegisterWorker",
            Message::GetRegistration { .. } => "GetRegistration",
            Message::ControllerFor { .. } => "ControllerFor",
            Message::ActivateWorker { .. } => "ActivateWorker",
            Message::UnregisterWorker { .. } => "UnregisterWorker",
            Message::RequestResource { .. } => "RequestResource",
            Message::OpenStream { .. } => "OpenStream",
            Message::SetCookie { .. } => "SetCookie",
            Message::Attach { .. } => "Attach",
            Message::NeedPermission { .. } => "NeedPermission",
            Message::MediaPictureWanted { .. } => "MediaPictureWanted",
            Message::NotificationShown { .. } => "NotificationShown",
            Message::PermissionAnswer { .. } => "PermissionAnswer",
            Message::Console { .. } => "Console",
            Message::DidCommit { .. } => "DidCommit",
            Message::FrameState { .. } => "FrameState",
            Message::FrameBufferReady { .. } => "FrameBufferReady",
            Message::FrameShared { .. } => "FrameShared",
            Message::FrameReady { .. } => "FrameReady",
            Message::Frame { .. } => "Frame",
            Message::LimitExceeded { .. } => "LimitExceeded",
        }
    }
}

/// One of each message, used by the codec tests and by hosts that want to
/// round-trip the whole protocol.
pub fn sample_messages() -> Vec<Message> {
    vec![
        Message::LoadDocument {
            request_id: 7,
            url: "https://a.example/".into(),
            body: b"<!doctype html><p>hi</p>".to_vec(),
            content_type: "text/html".into(),
            headers: Vec::new(),
        },
        Message::Navigate {
            request_id: 8,
            url: "https://b.example/next".into(),
        },
        Message::Commit {
            url: "https://a.example/".into(),
        },
        Message::NavigationRequested {
            url: "https://a.example/next".into(),
            method: NavMethod::Post,
            body: Some("q=hi".into()),
        },
        Message::Resize {
            width: 1280,
            height: 720,
        },
        Message::Input(InputEvent::Key {
            code: 65,
            pressed: true,
        }),
        Message::Input(InputEvent::Text { ch: 'é' }),
        Message::Input(InputEvent::Scroll { dx: 0.0, dy: -12.5 }),
        Message::Input(InputEvent::PointerDown {
            button: 0,
            x: 10,
            y: 20,
        }),
        Message::ResourceReady {
            request_id: 9,
            status: 200,
            content_type: "text/css".into(),
            body: b"body{color:red}".to_vec(),
        },
        Message::ResourceFailed {
            request_id: 10,
            reason: "connection reset".into(),
        },
        Message::Query {
            request_id: 20,
            kind: QueryKind::EvalNumber("1+2".into()),
        },
        Message::QueryResult {
            request_id: 20,
            value: QueryValue::Number(3.0),
        },
        Message::QueryFailed {
            request_id: 21,
            reason: "no document loaded".into(),
        },
        Message::SetFrameIsolation { enabled: true },
        Message::SetColorScheme { dark: true },
        Message::FrameBoxes {
            boxes: vec![FrameBox {
                node: 12,
                url: "https://frame.example/doc".into(),
                x: 4,
                y: 8,
                width: 300,
                height: 150,
            }],
        },
        Message::Stop,
        Message::Shutdown,
        Message::ToTarget {
            target: 3,
            inner: Box::new(Message::Resize {
                width: 40,
                height: 30,
            }),
        },
        Message::FromTarget {
            target: 3,
            inner: Box::new(Message::FrameState {
                scroll_y: 1.0,
                content_height: 2.0,
                has_animations: false,
                node_count: 3,
                display_items: 4,
            }),
        },
        Message::CloseTarget { target: 3 },
        Message::RequestResource {
            request_id: 11,
            url: "https://a.example/app.js".into(),
            kind: ResourceKind::Script,
            credentials: Credentials::SameOrigin,
            referrer: Some("https://a.example/".into()),
        },
        Message::SetCookie {
            url: "https://a.example/".into(),
            header: "sid=1; Path=/".into(),
        },
        Message::NeedPermission {
            request_id: 7,
            origin: "https://a.example".into(),
            feature: "clipboard-read".into(),
            detail: String::new(),
        },
        Message::PermissionAnswer {
            request_id: 7,
            granted: false,
            payload: None,
        },
        Message::NotificationShown {
            title: "Build done".into(),
            body: "3 files changed".into(),
            origin: "https://a.example".into(),
        },
        Message::Console {
            level: ConsoleLevel::Warn,
            text: "deprecated".into(),
        },
        Message::DidCommit {
            url: "https://a.example/".into(),
            origin: "https://a.example".into(),
            referrer_policy: Some("no-referrer".into()),
        },
        Message::Attach {
            token: "session-token".into(),
        },
        Message::FrameBufferReady {
            name: "/swiftforge-test-frame".into(),
            width: 800,
            height: 600,
        },
        Message::FrameShared {
            width: 800,
            height: 600,
            damage: vec![Rect {
                x: 0,
                y: 0,
                width: 800,
                height: 600,
            }],
            shift: 0,
            text_runs: Vec::new(),
        },
        Message::FrameState {
            scroll_y: 0.0,
            content_height: 1200.0,
            has_animations: false,
            node_count: 42,
            display_items: 7,
        },
        Message::FrameReady {
            width: 800,
            height: 600,
            damage: vec![
                Rect {
                    x: 0,
                    y: 0,
                    width: 800,
                    height: 40,
                },
                Rect {
                    x: 10,
                    y: 100,
                    width: 0,
                    height: 0,
                },
            ],
        },
        Message::Frame {
            width: 2,
            height: 2,
            rgba: vec![255, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255, 255],
            text_runs: vec![TextRun {
                x: 4.0,
                baseline_y: 18.0,
                font_size: 16.0,
                family: "Menlo".into(),
                weight: 700,
                italic: false,
                color: [0, 0, 0],
                text: "hi".into(),
                rotation: None,
            }],
        },
        Message::LimitExceeded {
            resource: "js.heap".into(),
            limit: 64 * 1024 * 1024,
        },
        Message::RegisterWorker {
            request_id: 30,
            origin: "https://a.example".into(),
            script_url: "https://a.example/sw.js".into(),
            scope: Some("https://a.example/app/".into()),
        },
        Message::GetRegistration {
            request_id: 31,
            origin: "https://a.example".into(),
        },
        Message::ControllerFor {
            request_id: 32,
            origin: "https://a.example".into(),
            url: "https://a.example/app/page.html".into(),
        },
        Message::ActivateWorker {
            request_id: 33,
            origin: "https://a.example".into(),
        },
        Message::UnregisterWorker {
            request_id: 34,
            origin: "https://a.example".into(),
        },
        Message::WorkerRegistered {
            request_id: 30,
            registration: Some(WorkerRegistration {
                script_url: "https://a.example/sw.js".into(),
                scope: "https://a.example/app/".into(),
                state: "activated".into(),
            }),
        },
        Message::WorkerRefused {
            request_id: 35,
            kind: "SecurityError".into(),
            message: "the worker script is cross-origin".into(),
        },
        Message::WorkerRemoved {
            request_id: 34,
            removed: true,
        },
        Message::ServiceWorkerFetch {
            id: 35,
            url: "https://a.example/app.js".into(),
            method: "GET".into(),
        },
        Message::ServiceWorkerFetchAnswer {
            id: 35,
            outcome: FetchOutcome::Response {
                status: 200,
                content_type: "text/javascript".into(),
                body: b"globalThis.x = 1;".to_vec(),
            },
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directions_match_the_sender() {
        for msg in sample_messages() {
            let expected = match msg.name() {
                "LoadDocument" | "Navigate" | "Commit" | "Resize" | "Input" | "ResourceReady"
                | "ResourceFailed" | "Attach" | "Query" | "SetFrameIsolation"
                | "SetColorScheme" | "SetHistory" | "PermissionAnswer" | "Stop" | "Shutdown"
                | "ToTarget"
                | "ServiceWorkerFetch"
                | "CloseTarget" | "WorkerRegistered" | "WorkerRefused" | "WorkerRemoved" => {
                    Direction::BrowserToRenderer
                }
                _ => Direction::RendererToBrowser,
            };
            assert_eq!(msg.direction(), expected, "{}", msg.name());
        }
    }

    #[test]
    fn every_message_has_a_distinct_name() {
        let names: Vec<&str> = sample_messages().iter().map(|m| m.name()).collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        sorted.dedup();
        // Input has several variants sharing one name.
        assert_eq!(sorted.len(), names.len() - 3);
    }
}
