//! The browser-side half of the process split (ADR 0010, phase 3a/4).
//!
//! [`Session`] is one tab: it hands documents the browser has fetched to a
//! renderer, collects frames and console output, and notices when the renderer
//! dies. It knows nothing about DOM, layout, or HTTP — the privileged side keeps
//! authority, the renderer keeps the engine.
//!
//! A session does not necessarily own a process. Process-per-site (ADR 0010,
//! D2) means every tab of one site shares one sandboxed process: the first tab
//! of a site spawns it and later tabs of the same site join it as a *target*
//! (a document inside that process). A cross-site navigation leaves the target
//! behind and joins — or starts — the process for the new site. Messages about
//! a target travel inside [`Message::ToTarget`] / [`Message::FromTarget`], so
//! frames, queries and resource answers cannot be handed to the wrong tab.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use swiftforge_ipc::{
    Credentials, Direction, IpcError, LinkInfo, Message, PipeTransport, QueryKind, QueryValue,
    Rect, ResourceKind, TextRun, Transport,
};
use swiftforge_origin::Site;

pub use swiftforge_ipc::TextRun as FrameTextRun;
pub use swiftforge_ipc::{QueryKind as SessionQuery, QueryValue as SessionValue};

/// What one renderer process may use (ADR 0010, D1 criterion 3).
///
/// The browser enforces these, so a renderer cannot relax them: node counts
/// arrive in its own `FrameState`, its resident memory and CPU are measured by
/// the OS on the child, and a quiet document that is still loading means it is
/// stuck. Crossing a limit kills the process, exactly like a crash, and the
/// reason travels to the crash page and the shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RendererLimits {
    /// DOM nodes in one document. The renderer's own cap stays below this, so
    /// the browser's copy is the one that governs.
    pub max_nodes: u32,
    /// Resident set size of the renderer process.
    pub max_memory_bytes: u64,
    /// CPU time the renderer may spend on one document, measured by the OS from
    /// the moment the document is handed over. Bounds a page that spins without
    /// tripping the script budgets, without penalising a tab that has been open
    /// all afternoon for work it already did. Tabs sharing a process share the
    /// measurement, so a load by any of them restarts it.
    pub max_cpu_time: Duration,
    /// How long a loading document may produce nothing before the renderer is
    /// treated as stuck. An idle tab owes nothing, so it is never killed.
    ///
    /// Enforcement happens while the browser pumps the process. That is enough
    /// here because a renderer only works when spoken to (its loop blocks on the
    /// pipe): a tab nobody pumps cannot build nodes, run scripts or hang, and a
    /// limit it already crossed is acted on at its next pump — or at the next
    /// pump of any tab sharing its process.
    pub hang_timeout: Duration,
    /// How much may wait in the outbox for a renderer that is not reading it.
    ///
    /// A write the pipe has not taken is a delay; a backlog is a reader that has
    /// stopped, and waiting longer only costs memory. Past this the process takes
    /// the crash path, so the outbox is bounded whatever the tab is doing — unlike
    /// the hang timeout, which only applies to a document it owes. The budget
    /// covers what queues behind the frame being written; one frame is bounded by
    /// its own size and is never refused for it.
    pub max_backlog_bytes: usize,
}

impl Default for RendererLimits {
    fn default() -> Self {
        RendererLimits {
            // Above the engine's own 100_000-node cap: a document the renderer
            // accepted is never killed by the browser for the same nodes.
            max_nodes: 200_000,
            max_memory_bytes: 1024 * 1024 * 1024,
            max_cpu_time: Duration::from_secs(300),
            hang_timeout: Duration::from_secs(20),
            // Far above any document a page queues in one go, far below what it
            // would take to matter: a renderer that left this much unread is not
            // coming back to it.
            max_backlog_bytes: 8 * 1024 * 1024,
        }
    }
}

/// How often the browser samples the child's memory and CPU while it pumps.
const USAGE_SAMPLE_EVERY: Duration = Duration::from_millis(200);

/// How to start a renderer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RendererCommand {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub width: u32,
    pub height: u32,
    /// Enforced by the browser once the process runs.
    pub limits: RendererLimits,
}

impl RendererCommand {
    /// A renderer at `program`, 800×600 until told otherwise.
    pub fn new(program: impl Into<PathBuf>) -> Self {
        RendererCommand {
            program: program.into(),
            args: Vec::new(),
            width: 800,
            height: 600,
            limits: RendererLimits::default(),
        }
    }

    /// Use these limits for the process. A second tab of the same site joins
    /// the process already running, with the limits it was started with.
    pub fn with_limits(mut self, limits: RendererLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Set the initial viewport, in CSS pixels.
    pub fn with_viewport(mut self, width: u32, height: u32) -> Self {
        self.width = width;
        self.height = height;
        self
    }

    pub fn with_args(mut self, args: impl IntoIterator<Item = String>) -> Self {
        self.args = args.into_iter().collect();
        self
    }
}

/// A shared-memory frame buffer the renderer writes into (phase 3b).
#[cfg(unix)]
struct SharedFrame {
    region: swiftforge_ipc::shm::SharedRegion,
    width: u32,
    height: u32,
}

/// How many child renderers one document may have composited over it.
const MAX_FRAME_CHILDREN: usize = 8;
/// How many levels of isolated frames a document tree may have, so a page that
/// embeds itself cross-site cannot grow processes without bound.
const MAX_ISOLATED_DEPTH: usize = 3;

/// The broker that answers a renderer's subresource requests, shared with the
/// child renderers of its frames.
type SharedResourceHandler =
    Rc<RefCell<Box<dyn FnMut(&ResourceRequest) -> Result<ResourceReply, String>>>>;

/// The browser's own document loader for frame documents: given the frame URL,
/// return the final URL and the bytes. Frames have no tab to load them; without
/// this, cross-site frames are not isolated at all.
type SharedFrameLoader =
    Rc<RefCell<Box<dyn FnMut(&FrameRequest) -> Result<(String, ResourceReply), String>>>>;

/// A document the browser has to fetch for a frame: a link, a script navigation
/// or a form submission.
#[derive(Debug, Clone)]
pub struct FrameRequest {
    pub url: String,
    pub method: swiftforge_ipc::NavMethod,
    /// Encoded body of a form submission (`post` only).
    pub body: Option<String>,
}

impl FrameRequest {
    pub fn get(url: impl Into<String>) -> Self {
        FrameRequest {
            url: url.into(),
            method: swiftforge_ipc::NavMethod::Get,
            body: None,
        }
    }
}

/// A frame document the parent did not render, drawn at its box by its own
/// renderer process and composited over the parent's pixels here.
struct ChildFrame {
    node: u32,
    /// The URL the parent's `<iframe src>` asks for. A frame that followed a
    /// link has moved on from it without being a different frame.
    src: String,
    /// The frame's current document.
    url: String,
    width: u32,
    height: u32,
    /// Top-left corner in the parent's viewport pixels.
    x: i32,
    y: i32,
    /// How many of the frame's console lines were already forwarded to the tab.
    forwarded: usize,
    session: Session,
}

/// This document's own pixels, before child frames are composited over them.
struct BaseFrame {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    text_runs: Vec<TextRun>,
}

/// Copy `src` (a `sw`x`sh` frame) over `dst` at `(x, y)`, clipped to both.
#[allow(clippy::too_many_arguments)]
fn blit(src: &[u8], sw: u32, sh: u32, dst: &mut [u8], dw: u32, dh: u32, x: i32, y: i32) {
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 {
        return;
    }
    let src_stride = sw as usize * 4;
    let dst_stride = dw as usize * 4;
    for row in 0..sh as i32 {
        let dy = y + row;
        if dy < 0 || dy >= dh as i32 {
            continue;
        }
        let row_start = row as usize * src_stride;
        for col in 0..sw as i32 {
            let dx = x + col;
            if dx < 0 || dx >= dw as i32 {
                continue;
            }
            let s = row_start + col as usize * 4;
            let d = dy as usize * dst_stride + dx as usize * 4;
            if s + 4 <= src.len() && d + 4 <= dst.len() {
                dst[d..d + 4].copy_from_slice(&src[s..s + 4]);
            }
        }
    }
}

/// Per-frame state the renderer reports alongside each frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameInfo {
    pub scroll_y: f32,
    pub content_height: f32,
    pub has_animations: bool,
    pub node_count: u32,
    pub display_items: u32,
}

/// A rendered frame: RGBA8 pixels plus the glyph runs painted over them.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Text to rasterize over the pixels. Empty when the page has no text.
    pub text_runs: Vec<TextRun>,
}

impl Frame {
    /// The pixel at `(x, y)` as `[r, g, b, a]`, if inside the frame.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let idx = ((y * self.width + x) * 4) as usize;
        let px = self.rgba.get(idx..idx + 4)?;
        Some([px[0], px[1], px[2], px[3]])
    }
}

/// The stand-in document shown when a renderer dies. It names the browser's own
/// reason (a limit, a crash, a hang) so the page tells the user which one.
fn crash_page_html(url: &str, reason: &str) -> String {
    let escaped = escape_html(url);
    let reason = escape_html(reason);
    format!(
        "<!doctype html><html><head><title>Renderer stopped</title></head>\
         <body style=\"margin:0;background:#ffffff\">\
         <div style=\"width:100%;height:80px;background:#b00020\"></div>\
         <h1 style=\"color:#b00020;font-family:sans-serif;margin:16px\">This page stopped responding</h1>\
         <p style=\"font-family:sans-serif;margin:16px\">The renderer process for {escaped} exited: {reason}. Reload to try again.</p>\
         </body></html>"
    )
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// A random session token: 64 bits from the OS entropy behind `RandomState`.
///
/// It has to be short: POSIX shared-memory names are limited to 31 characters on
/// Darwin (`PSHMNAMLEN`), and the whole name is `/sf-<token>-<target>-<counter>`.
fn new_token() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u64(std::process::id() as u64);
    format!("{:016x}", hasher.finish())
}

/// Whether `name` is a buffer the renderer announced for this session's token,
/// and for which target: exactly `/sf-<token>-<target>-<counter>`.
fn buffer_owner(token: &str, name: &str) -> Option<(u64, u64)> {
    let rest = name.strip_prefix("/sf-")?;
    let rest = rest.strip_prefix(token)?;
    let rest = rest.strip_prefix('-')?;
    let (target, counter) = rest.split_once('-')?;
    if target.is_empty() || counter.is_empty() {
        return None;
    }
    if !target.bytes().all(|b| b.is_ascii_digit()) || !counter.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((target.parse().ok()?, counter.parse().ok()?))
}

/// Move every row of a frame by `shift` pixels (negative moves content up).
#[cfg(unix)]
fn shift_rows(rgba: &mut [u8], width: u32, height: u32, shift: i32) {
    let stride = width as usize * 4;
    let rows = (height as usize).min(rgba.len() / stride.max(1));
    let shift = shift as i64;
    let move_by = shift.unsigned_abs() as usize;
    if stride == 0 || move_by >= rows {
        return;
    }
    if shift < 0 {
        // Content moved up: row n becomes row n - move_by.
        rgba.copy_within(move_by * stride..rows * stride, 0);
    } else {
        // Content moved down: row n becomes row n + move_by.
        rgba.copy_within(0..(rows - move_by) * stride, move_by * stride);
    }
}

/// Copy the pixels inside `rect` from `src` into `dst` (both full frames).
#[cfg(unix)]
fn copy_rect(dst: &[u8], target: &mut [u8], width: u32, rect: Rect) {
    let stride = width as usize * 4;
    if stride == 0 {
        return;
    }
    let rows = dst.len() / stride;
    let x0 = rect.x.max(0) as usize * 4;
    let span = rect.width.max(0) as usize * 4;
    let y0 = rect.y.max(0) as usize;
    let y1 = ((rect.y + rect.height as i32).max(0) as usize).min(rows);
    for y in y0..y1 {
        let row = y * stride;
        let from = row + x0;
        let to = (from + span).min(row + stride);
        if to > from && to <= dst.len() && to <= target.len() {
            target[from..to].copy_from_slice(&dst[from..to]);
        }
    }
}

/// A subresource the renderer asked the browser for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceRequest {
    pub url: String,
    pub kind: ResourceKind,
    pub credentials: Credentials,
    pub referrer: Option<String>,
    /// The document's `Referrer-Policy`, as its wire token, reported by the
    /// renderer (which is the only side that reads the document, and so the
    /// only side that can see a `<meta name="referrer">`). The handler applies
    /// it; the value it produces stays the broker's business.
    pub referrer_policy: Option<String>,
}

/// What the browser answers with. The handler (a broker in the real browser)
/// owns the network, the cookie jar, and the policy; the renderer only ever
/// sees these bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceReply {
    pub content_type: String,
    pub body: Vec<u8>,
    /// Response headers, so the browser can enforce a document's own policy
    /// (`frame-ancestors`) on a frame it is about to create.
    pub headers: Vec<(String, String)>,
}

impl ResourceReply {
    pub fn new(content_type: impl Into<String>, body: impl Into<Vec<u8>>) -> Self {
        ResourceReply {
            content_type: content_type.into(),
            body: body.into(),
            headers: Vec::new(),
        }
    }

    /// Attach the response's headers.
    pub fn with_headers(mut self, headers: Vec<(String, String)>) -> Self {
        self.headers = headers;
        self
    }
}

/// Where a session is in its document lifecycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionState {
    /// A document was handed to the renderer; no frame yet.
    Loading,
    /// The last document has been rendered.
    Idle,
    /// The renderer is gone. The message says why, for the crash page.
    Crashed(String),
    /// The load was stopped (ADR 0054). The document handed to the renderer was
    /// dropped, so no frame will arrive for it, and the tab keeps the pixels and
    /// the address it already had. A new load leaves this state at once.
    Cancelled,
}

/// What can go wrong talking to a renderer.
#[derive(Debug)]
pub enum SessionError {
    Io(io::Error),
    Ipc(IpcError),
    /// The renderer did not answer a query in time.
    Timeout,
    /// The renderer answered with an error (script error, no document).
    QueryFailed(String),
}

impl std::fmt::Display for SessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SessionError::Io(e) => write!(f, "renderer io error: {e}"),
            SessionError::Ipc(e) => write!(f, "renderer ipc error: {e}"),
            SessionError::Timeout => f.write_str("renderer did not answer in time"),
            SessionError::QueryFailed(reason) => write!(f, "renderer query failed: {reason}"),
        }
    }
}

impl std::error::Error for SessionError {}

impl From<io::Error> for SessionError {
    fn from(e: io::Error) -> Self {
        SessionError::Io(e)
    }
}

impl From<IpcError> for SessionError {
    fn from(e: IpcError) -> Self {
        SessionError::Ipc(e)
    }
}

thread_local! {
    /// Live renderer processes by site, so the next tab of a site joins the
    /// process instead of starting another. Weak: the sessions own the process
    /// and the registry never keeps a dead one alive.
    static SITE_HOSTS: RefCell<HashMap<String, Weak<RefCell<Host>>>> =
        RefCell::new(HashMap::new());
}

/// One renderer process: its pipe, its sandbox, and the documents (targets) it
/// hosts. Sessions share it; when the last one lets go, the process goes too.
struct Host {
    child: Child,
    transport: PipeTransport,
    /// The token this process puts in its shared-memory names.
    token: String,
    next_target: u64,
    /// Targets the browser still has a tab for.
    live: HashSet<u64>,
    /// Messages read off the pipe for a target whose session was not the one
    /// reading. Handed over when that session next pumps.
    inbox: HashMap<u64, VecDeque<Message>>,
    /// No more targets may join: the process is shutting down.
    closed: bool,
    /// What this process may use; set when it was spawned.
    limits: RendererLimits,
    /// When it last said anything, or was last spoken to.
    last_activity: Instant,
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
    fn spawn(command: &RendererCommand) -> Result<Rc<RefCell<Host>>, SessionError> {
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
    fn attach_target(&mut self, width: u32, height: u32) -> Result<u64, SessionError> {
        let target = self.next_target;
        self.next_target += 1;
        self.live.insert(target);
        self.send(target, Message::Resize { width, height })?;
        Ok(target)
    }

    /// Send a message about `target`. Target 0 stays unscoped, which is the
    /// single-document shape the renderer also speaks on its own.
    fn send(&mut self, target: u64, msg: Message) -> Result<(), SessionError> {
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

    fn queue(&mut self, target: u64, msg: Message) {
        self.inbox.entry(target).or_default().push_back(msg);
    }

    fn take(&mut self, target: u64) -> Option<Message> {
        let queue = self.inbox.get_mut(&target)?;
        let msg = queue.pop_front();
        if queue.is_empty() {
            self.inbox.remove(&target);
        }
        msg
    }

    /// Let go of one document. The process keeps serving its other documents;
    /// when this was the last one it is asked to exit.
    fn close_target(&mut self, target: u64) {
        if !self.live.remove(&target) {
            return;
        }
        let _ = self.transport.send(Message::CloseTarget { target });
        if self.live.is_empty() {
            self.closed = true;
            let _ = self.transport.send(Message::Shutdown);
        }
    }

    fn is_dead(&self) -> bool {
        self.closed
    }

    /// Every message proves the renderer is alive; `FrameState` also carries
    /// the node count the browser enforces. The first crossed limit is kept, so
    /// the kill names the limit that was actually hit.
    fn observe(&mut self, msg: &Message) {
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
    fn note_document(&mut self) {
        self.cpu_at_load = process_usage(self.child.id()).map(|usage| usage.cpu);
    }

    /// The first limit this process has crossed, if any. Memory and CPU are
    /// sampled at most every [`USAGE_SAMPLE_EVERY`]: the syscall is cheap, but
    /// not free at frame rate.
    fn limit_breach(&mut self) -> Option<String> {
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
    fn mark_dead(&mut self) {
        self.closed = true;
    }

    fn kill(&mut self) -> io::Result<()> {
        self.closed = true;
        self.child.kill()?;
        let _ = self.child.wait();
        Ok(())
    }

    fn exited(&mut self) -> io::Result<Option<std::process::ExitStatus>> {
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

/// One tab: a document inside a renderer process, plus everything the shell
/// reads back from it.
/// One prompt a renderer's page raised, waiting for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionPrompt {
    /// The id the page gave the request; the answer names it.
    pub request_id: u64,
    /// The origin that asked.
    pub origin: String,
    /// The feature's own name (`geolocation`, `clipboard-read`, …).
    pub feature: String,
    /// What a prompt must show: a notification's text, the text a clipboard
    /// write wants to store. Empty for the rest.
    pub detail: String,
}

/// The registrations a browser owns, one store per browser: a tab hands it to
/// its `Session` with [`Session::set_service_worker_store`], so a registration
/// outlives the tab that made it (ADR 0058, D5).
pub use swiftforge_origin::service_worker::ServiceWorkerStore;

/// The registry's verbs and the interception of a controlled request live in
/// their own module (ADR 0058, D5 and D6).
pub mod service_workers;

pub struct Session {
    command: RendererCommand,
    /// The process this document lives in. Several sessions may share it.
    host: Rc<RefCell<Host>>,
    /// This document's id inside `host`.
    target: u64,
    /// The document last sent, so a crash can be recovered by reloading it.
    /// The browser holds these bytes: the renderer never fetches.
    last_document: Option<(String, Vec<u8>, Vec<(String, String)>)>,
    next_query: u64,
    /// Prompts this document raised and nobody has answered yet. A new document
    /// clears them: an answer for the old one must not settle a prompt the new
    /// one raised (the ids restart per page).
    permissions: Vec<PermissionPrompt>,
    /// How many of those the embedder has already been shown, so a prompt is
    /// shown once and is still answerable after it has been.
    permissions_shown: usize,
    state: SessionState,
    /// Set by [`Session::stop`]: this document was stopped, so whatever it was
    /// building must not reach the tab. A frame that was already on the pipe
    /// when the stop was sent is dropped here, not shown (ADR 0054).
    stopped: bool,
    console: Vec<(String, String)>,
    /// Latest per-frame state, so polling it costs no round-trip.
    info: Option<FrameInfo>,
    /// The frame the shell reads: this document's pixels with child frames
    /// composited over them.
    frame: Option<Frame>,
    /// This document's own pixels, before children are composited.
    base: Option<BaseFrame>,
    /// Frames from other sites, rendered by their own processes.
    children: HashMap<u32, ChildFrame>,
    /// The isolated frame the last click went into, if any: keys go there until
    /// a click lands outside it.
    focused_child: Option<u32>,
    /// The renderer's shared frame buffer, once negotiated.
    #[cfg(unix)]
    shared: Option<SharedFrame>,
    /// Whether the last frame arrived through shared memory.
    shared_frames: bool,
    /// Rects the last shared frame reported as changed (empty means identical).
    damage: Vec<Rect>,
    /// How far the last frame scrolled, in device pixels: the host must move
    /// the pixels it already shows by this much before it patches `damage`.
    damage_shift: i32,
    /// How many frames this session has received, so `pump` can tell a new
    /// frame from the one it already handed out.
    frames: u64,
    /// The site (`eTLD+1`) whose process this document lives in.
    site: Option<String>,
    /// Whether the frame on screen is the crash page rather than the document.
    crash_page: bool,
    /// The URL the crash page stands in for, so the tab can be reloaded.
    crashed_url: Option<String>,
    /// Why the renderer was killed, while the crash page is showing.
    crash_reason: Option<String>,
    committed: Option<String>,
    /// The committed document's `Referrer-Policy`, as reported by its renderer.
    referrer_policy: Option<String>,
    /// Answers `RequestResource`. Without one, requests fail and the page
    /// renders without its external resources.
    resource_handler: Option<SharedResourceHandler>,
    /// Loads frame documents for isolated frames. Its presence is what makes
    /// the renderer isolate cross-site frames at all.
    frame_loader: Option<SharedFrameLoader>,
    /// The host's colour scheme, once it named one. Sent before every document
    /// so a renderer recreated for a target still answers `prefers-color-scheme`.
    color_scheme: Option<bool>,
    /// How many levels of isolated frames this document is nested in.
    frame_depth: usize,
    /// The documents embedding this one, outermost first (empty for a tab).
    ancestors: Vec<String>,
    /// The service worker registrations this browser owns, and the worker host
    /// that answers a controlled request (ADR 0058, D5 and D6). Its logic lives
    /// in `service_workers.rs`.
    service_workers: service_workers::ServiceWorkers,
}

/// Whether a link target opens a tab in the embedder: `_blank` or a name (the
/// shell keeps no named browsing contexts), while `_self`, `_parent` and
/// `_top` stay in the document that was clicked.
fn opens_in_new_tab(target: Option<&str>) -> bool {
    let Some(target) = target.filter(|target| !target.is_empty()) else {
        return false;
    };
    !matches!(
        target.to_ascii_lowercase().as_str(),
        "_self" | "_parent" | "_top"
    )
}

mod frames;
mod input;
mod lifecycle;
mod limits;
mod load;
mod pump;


impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}

fn spawn_child(command: &RendererCommand) -> Result<(Child, PipeTransport), SessionError> {
    let mut cmd = Command::new(&command.program);
    cmd.args(&command.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        // Diagnostics go to the browser's own stderr; stdout carries frames.
        .stderr(Stdio::inherit());
    let mut child = cmd.spawn()?;
    let stdin = child.stdin.take().ok_or_else(|| {
        SessionError::Io(io::Error::new(io::ErrorKind::Other, "no stdin pipe"))
    })?;
    let stdout = child.stdout.take().ok_or_else(|| {
        SessionError::Io(io::Error::new(io::ErrorKind::Other, "no stdout pipe"))
    })?;
    let transport = PipeTransport::new(stdout, stdin, Direction::BrowserToRenderer);
    Ok((child, transport))
}

/// A full-viewport damage rect, used by renderers that redraw everything.
pub fn full_damage(width: u32, height: u32) -> Rect {
    Rect {
        x: 0,
        y: 0,
        width,
        height,
    }
}

/// What the OS says a child process has used.
struct ProcessUsage {
    /// Resident set size, in bytes.
    resident: u64,
    /// User + system CPU time since the process started.
    cpu: Duration,
}

/// Memory and CPU of a child process, as the OS reports them.
///
/// macOS only: `proc_pid_rusage` is the same accounting Activity Monitor shows.
/// Elsewhere these limits cannot be enforced (nodes and hangs still are), and
/// `None` says so rather than guessing.
#[cfg(target_os = "macos")]
fn process_usage(pid: u32) -> Option<ProcessUsage> {
    use std::ffi::c_void;

    /// `struct rusage_info_v0` from `<libproc.h>`, flavour `RUSAGE_INFO_V0`.
    #[repr(C)]
    struct RusageInfoV0 {
        ri_uuid: [u8; 16],
        ri_user_time: u64,
        ri_system_time: u64,
        ri_pkg_idle_wkups: u64,
        ri_interrupt_wkups: u64,
        ri_pageins: u64,
        ri_wired_size: u64,
        ri_resident_size: u64,
        ri_phys_footprint: u64,
        ri_proc_start_abstime: u64,
        ri_proc_exit_abstime: u64,
    }

    extern "C" {
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut c_void) -> i32;
    }

    const RUSAGE_INFO_V0: i32 = 0;

    let mut info = RusageInfoV0 {
        ri_uuid: [0; 16],
        ri_user_time: 0,
        ri_system_time: 0,
        ri_pkg_idle_wkups: 0,
        ri_interrupt_wkups: 0,
        ri_pageins: 0,
        ri_wired_size: 0,
        ri_resident_size: 0,
        ri_phys_footprint: 0,
        ri_proc_start_abstime: 0,
        ri_proc_exit_abstime: 0,
    };
    let status = unsafe {
        proc_pid_rusage(pid as i32, RUSAGE_INFO_V0, &mut info as *mut _ as *mut c_void)
    };
    (status == 0).then(|| ProcessUsage {
        resident: info.ri_resident_size,
        cpu: ticks_to_duration(info.ri_user_time.saturating_add(info.ri_system_time)),
    })
}

/// `proc_pid_rusage` reports CPU time in mach absolute ticks, not nanoseconds;
/// the timebase converts. A wrong unit here would be off by ~24 million.
#[cfg(target_os = "macos")]
fn ticks_to_duration(ticks: u64) -> Duration {
    #[repr(C)]
    struct MachTimebaseInfo {
        numer: u32,
        denom: u32,
    }

    extern "C" {
        fn mach_timebase_info(info: *mut MachTimebaseInfo) -> u32;
    }

    let mut info = MachTimebaseInfo {
        numer: 0,
        denom: 0,
    };
    // SAFETY: the kernel fills the struct it is handed; no pointers outlive it.
    unsafe { mach_timebase_info(&mut info) };
    if info.denom == 0 {
        return Duration::from_nanos(ticks);
    }
    let nanos = (u128::from(ticks) * u128::from(info.numer) / u128::from(info.denom)) as u64;
    Duration::from_nanos(nanos)
}

#[cfg(not(target_os = "macos"))]
fn process_usage(_pid: u32) -> Option<ProcessUsage> {
    None
}

#[cfg(test)]
mod tests {
    use super::{buffer_owner, opens_in_new_tab};

    #[test]
    fn only_targets_that_open_a_tab_do() {
        assert!(!opens_in_new_tab(None));
        assert!(!opens_in_new_tab(Some("")));
        assert!(!opens_in_new_tab(Some("_self")));
        assert!(!opens_in_new_tab(Some("_PARENT")));
        assert!(!opens_in_new_tab(Some("_top")));
        assert!(opens_in_new_tab(Some("_blank")));
        assert!(opens_in_new_tab(Some("_BLANK")));
        assert!(opens_in_new_tab(Some("results")));
    }

    #[test]
    fn the_crash_page_names_the_reason() {
        let html = super::crash_page_html(
            "https://e.test/?a=1&b=<x>",
            "renderer exceeded its node limit (40 nodes, limit 15)",
        );
        assert!(html.contains("renderer exceeded its node limit"), "{html}");
        assert!(html.contains("&amp;b=&lt;x&gt;"), "{html}");
        assert!(!html.contains("<x>"), "{html}");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn process_usage_matches_a_busy_loop() {
        // The struct layout and the CPU unit both matter: a wrong layout or a
        // microsecond reading would be off by 1000x from the wall time.
        use std::time::Instant;

        let before = super::process_usage(std::process::id())
            .expect("proc_pid_rusage")
            .cpu;
        let started = Instant::now();
        let mut x = 0u64;
        while started.elapsed() < std::time::Duration::from_millis(150) {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
        }
        std::hint::black_box(x);
        let elapsed = started.elapsed();
        let usage = super::process_usage(std::process::id()).expect("proc_pid_rusage");

        assert!(usage.resident > 1 << 20, "{} bytes", usage.resident);
        assert!(usage.resident < 64 << 30, "{} bytes", usage.resident);
        let used = usage.cpu.saturating_sub(before);
        assert!(used >= elapsed / 2, "cpu {used:?} vs wall {elapsed:?}");
        assert!(used <= elapsed * 2, "cpu {used:?} vs wall {elapsed:?}");
    }

    #[test]
    fn only_this_sessions_buffers_are_accepted() {
        assert_eq!(buffer_owner("abc123", "/sf-abc123-0-1"), Some((0, 1)));
        assert_eq!(buffer_owner("abc123", "/sf-abc123-7-42"), Some((7, 42)));
        // Another session's token, a foreign name, a different shape.
        assert_eq!(buffer_owner("abc123", "/sf-def456-0-1"), None);
        assert_eq!(buffer_owner("abc123", "/swiftforge-1234-frame-1"), None);
        assert_eq!(buffer_owner("abc123", "/sf-abc123--1"), None);
        assert_eq!(buffer_owner("abc123", "/sf-abc123-0-"), None);
        assert_eq!(buffer_owner("abc123", "/sf-abc123-x-1"), None);
        assert_eq!(buffer_owner("abc123", "/sf-abc1234-0-1"), None);
        assert_eq!(buffer_owner("abc123", "/sf-abc123-0-1x"), None);
    }
}
