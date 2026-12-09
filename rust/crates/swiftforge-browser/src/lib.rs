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
    state: SessionState,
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

impl Session {
    /// Spawn a renderer process and give it this document.
    pub fn spawn(command: RendererCommand) -> Result<Self, SessionError> {
        let host = Host::spawn(&command)?;
        let target = host
            .borrow_mut()
            .attach_target(command.width, command.height)?;
        Ok(Session {
            command,
            host,
            target,
            last_document: None,
            next_query: 1,
            frame: None,
            base: None,
            children: HashMap::new(),
            focused_child: None,
            state: SessionState::Idle,
            console: Vec::new(),
            info: None,
            #[cfg(unix)]
            shared: None,
            shared_frames: false,
            damage: Vec::new(),
            frames: 0,
            site: None,
            crash_page: false,
            crashed_url: None,
            crash_reason: None,
            committed: None,
            referrer_policy: None,
            resource_handler: None,
            frame_loader: None,
            color_scheme: None,
            frame_depth: 0,
            ancestors: Vec::new(),
        })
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
    pub fn clear_frame_loader(&mut self) {
        self.frame_loader = None;
    }

    /// Tell the renderer which colour scheme the host uses, so
    /// `prefers-color-scheme` and `matchMedia` answer for the system theme. The
    /// preference is kept and sent with every later document, because a target
    /// may move to a renderer process that has not heard it.
    pub fn set_color_scheme(&mut self, dark: bool) -> Result<(), SessionError> {
        self.color_scheme = Some(dark);
        self.send(Message::SetColorScheme { dark })
    }

    /// The processes rendering this document's isolated frames, so a test (or a
    /// task manager) can tell them apart from this document's process.
    pub fn child_pids(&self) -> Vec<u32> {
        self.children.values().map(|child| child.session.pid()).collect()
    }

    /// How many isolated frames are composited over this document.
    pub fn child_frame_count(&self) -> usize {
        self.children.len()
    }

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
    pub fn load(&mut self, url: &str, body: &[u8]) -> Result<(), SessionError> {
        self.load_with_headers(url, body, Vec::new())
    }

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
        self.last_document = Some((url.to_string(), body.to_vec(), headers.clone()));
        self.drop_children();
        self.focused_child = None;
        self.base = None;
        self.frame = None;
        self.info = None;
        self.damage.clear();
        self.committed = None;
        self.referrer_policy = None;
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
    fn attach_to_site(&mut self, site: &str) -> Result<(), SessionError> {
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
    fn release_target(&mut self) {
        self.host.borrow_mut().close_target(self.target);
    }

    /// Forget everything that belonged to the last document.
    fn reset_document_state(&mut self) {
        self.drop_children();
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
    fn start_renderer(&mut self) -> Result<(), SessionError> {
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
    fn renderer_died(&mut self, reason: String) {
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

    /// Whether the frame on screen is the crash page.
    pub fn is_crash_page(&self) -> bool {
        self.crash_page
    }

    /// The URL the crash page stands in for, while it is showing.
    pub fn crashed_url(&self) -> Option<&str> {
        self.crashed_url.as_deref()
    }

    /// Why the renderer was killed, while the crash page is showing: a limit
    /// the browser enforced, a crash or a hang. `None` once a new document is
    /// handed over.
    pub fn crash_reason(&self) -> Option<&str> {
        self.crash_reason.as_deref()
    }


    /// The site whose renderer process this document lives in, if it has
    /// loaded anything yet.
    pub fn site(&self) -> Option<&str> {
        self.site.as_deref()
    }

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
    pub fn poll_idle(&mut self) -> Result<bool, SessionError> {
        let before = self.state.clone();
        self.pump(Duration::ZERO)?;
        Ok(self.state != before)
    }

    /// The next message that belongs to this tab. A message another tab of the
    /// same process was supposed to read is queued for it rather than handled
    /// here: frames must never cross tabs.
    fn next_message(&mut self) -> Result<Option<Message>, SessionError> {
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

    fn send(&mut self, msg: Message) -> Result<(), SessionError> {
        let target = self.target;
        self.host.borrow_mut().send(target, msg)
    }

    fn handle(&mut self, msg: Message) -> Result<(), SessionError> {
        match msg {
            Message::Frame {
                width,
                height,
                rgba,
                text_runs,
            } => {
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
                self.committed = Some(url);
                // Every subresource request this document makes is answered
                // under the policy it committed with.
                self.referrer_policy = referrer_policy;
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
                let answer = match &self.resource_handler {
                    Some(handler) => (handler.borrow_mut())(&request),
                    None => Err("no resource handler".to_string()),
                };
                match answer {
                    Ok(reply) => self.send(Message::ResourceReady {
                        request_id,
                        status: 200,
                        content_type: reply.content_type,
                        body: reply.body,
                    })?,
                    Err(reason) => self.send(Message::ResourceFailed { request_id, reason })?,
                }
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

    /// Rebuild [`Self::frame`]: this document's own pixels, with every child
    /// frame composited over them at its box. Bumps the frame counter when
    /// `changed`, which is what tells [`Self::pump`] there is something new for
    /// the shell.
    fn recomposite(&mut self, changed: bool) {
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

    /// Give every child frame its slice of time; a child that produced a frame
    /// changes the composited result.
    fn pump_children(&mut self) {
        let mut changed = false;
        let mut errors = Vec::new();
        let mut console = Vec::new();
        for child in self.children.values_mut() {
            match child.session.pump(Duration::from_millis(0)) {
                Ok(Some(_)) => changed = true,
                Ok(None) => {}
                Err(err) => errors.push((child.node, err.to_string())),
            }
            // A frame's console is the tab's console: a policy refusal or a
            // script error inside a frame must be visible from the tab. Only
            // the lines the frame logged since the last pump are forwarded.
            let lines = child.session.console();
            for (level, text) in lines.iter().skip(child.forwarded) {
                console.push((level.clone(), text.clone()));
            }
            child.forwarded = lines.len();
        }
        self.console.extend(console);
        for (node, reason) in errors {
            self.console
                .push(("error".into(), format!("frame {node}: {reason}")));
        }
        if changed {
            self.recomposite(true);
        }
    }

    /// Match the child renderers to the boxes the parent renderer reported: a
    /// new URL or size gets a new child, a moved box is just a new offset, and a
    /// box that disappeared takes its process with it.
    fn sync_children(&mut self, boxes: &[swiftforge_ipc::FrameBox]) {
        let mut changed = false;
        let mut keep = HashSet::new();
        for frame_box in boxes.iter().take(MAX_FRAME_CHILDREN) {
            keep.insert(frame_box.node);
            let width = frame_box.width.max(1);
            let height = frame_box.height.max(1);
            let needs_new = match self.children.get(&frame_box.node) {
                Some(child) => {
                    child.src != frame_box.url || child.width != width || child.height != height
                }
                None => true,
            };
            if needs_new {
                if let Some(mut old) = self.children.remove(&frame_box.node) {
                    old.session.close();
                }
                if let Some(child) = self.spawn_child(frame_box, width, height) {
                    self.children.insert(frame_box.node, child);
                    changed = true;
                }
                continue;
            }
            if let Some(child) = self.children.get_mut(&frame_box.node) {
                if child.x != frame_box.x || child.y != frame_box.y {
                    child.x = frame_box.x;
                    child.y = frame_box.y;
                    changed = true;
                }
            }
        }
        let stale: Vec<u32> = self
            .children
            .keys()
            .copied()
            .filter(|node| !keep.contains(node))
            .collect();
        for node in stale {
            if let Some(mut child) = self.children.remove(&node) {
                child.session.close();
            }
            changed = true;
        }
        if changed {
            self.recomposite(true);
        }
    }

    /// Start a renderer for one isolated frame and hand it its document.
    fn spawn_child(
        &mut self,
        frame_box: &swiftforge_ipc::FrameBox,
        width: u32,
        height: u32,
    ) -> Option<ChildFrame> {
        let loader = self.frame_loader.clone()?;
        let loaded = (loader.borrow_mut())(&FrameRequest::get(frame_box.url.clone()));
        let (url, reply) = match loaded {
            Ok(loaded) => loaded,
            Err(reason) => {
                self.console.push((
                    "error".into(),
                    format!("frame {}: {reason}", frame_box.url),
                ));
                return None;
            }
        };
        // `frame-ancestors`: a document may refuse to be embedded by this page —
        // or by anything framing the page above it.
        let ancestors = self.ancestor_chain();
        let chain: Vec<&str> = ancestors.iter().map(|url| url.as_str()).collect();
        if let Some(policy) = swiftforge_net::csp::framing_refused(&reply.headers, &chain, &url) {
            self.console.push((
                "error".into(),
                format!("frame {url}: refused to be framed (Content-Security-Policy: {policy})"),
            ));
            return None;
        }
        let command = self.command.clone().with_viewport(width, height);
        let mut session = match Session::spawn(command) {
            Ok(session) => session,
            Err(err) => {
                self.console
                    .push(("error".into(), format!("frame {url}: {err}")));
                return None;
            }
        };
        session.resource_handler = self.resource_handler.clone();
        session.frame_loader = self.frame_loader.clone();
        session.color_scheme = self.color_scheme;
        session.frame_depth = self.frame_depth + 1;
        session.ancestors = ancestors.clone();
        if let Err(err) = session.load_with_headers(&url, &reply.body, reply.headers.clone()) {
            self.console
                .push(("error".into(), format!("frame {url}: {err}")));
            return None;
        }
        Some(ChildFrame {
            forwarded: 0,
            node: frame_box.node,
            src: frame_box.url.clone(),
            url,
            width,
            height,
            x: frame_box.x,
            y: frame_box.y,
            session,
        })
    }

    /// This document and everything framing it, outermost first.
    fn ancestor_chain(&self) -> Vec<String> {
        let mut chain = self.ancestors.clone();
        if let Some(url) = self.committed_url() {
            chain.push(url.to_string());
        }
        chain
    }

    /// The isolated frame whose box contains a viewport point. The boxes are
    /// the ones the renderer last reported, already adjusted for the parent's
    /// scroll; when two overlap, the later one is on top.
    fn child_at(&self, x: f32, y: f32) -> Option<u32> {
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
    fn click_child(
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
    fn navigate_self(&mut self, request: FrameRequest) {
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
    fn navigate_child(&mut self, node: u32, request: FrameRequest) {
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
    fn drop_children(&mut self) {
        for (_, mut child) in self.children.drain() {
            child.session.close();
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

    /// Install the broker that answers subresource requests. Until then the
    /// renderer gets `ResourceFailed` and renders without them.
    pub fn set_resource_handler(
        &mut self,
        handler: Box<dyn FnMut(&ResourceRequest) -> Result<ResourceReply, String>>,
    ) {
        self.resource_handler = Some(Rc::new(RefCell::new(handler)));
    }

    /// Kill the renderer when a limit the browser owns has been crossed;
    /// `true` when a kill happened (the pump's state is no longer this process).
    fn enforce_limits(&mut self) -> bool {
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
    fn check_backlog(&mut self) -> bool {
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
    fn watchdog_expired(&self) -> bool {
        let host = self.host.borrow();
        host.last_activity.elapsed() >= host.limits.hang_timeout
    }

    /// A document the renderer was given is still loading and nothing has come
    /// back: silence while an answer is owed means the process is stuck. An
    /// idle tab owes nothing, so it is never killed for being quiet.
    fn check_watchdog(&mut self) -> bool {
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
    fn limit_hit(&mut self, reason: String) {
        self.console.push(("error".into(), reason.clone()));
        let _ = self.host.borrow_mut().kill();
        self.renderer_died(reason);
    }

    /// The renderer is gone, unless this session already knows: the first reason
    /// is the one the user sees, so a limit kill is not relabelled "pipe closed"
    /// by the next read of the dead process.
    fn renderer_gone(&mut self, reason: String) {
        if matches!(self.state, SessionState::Crashed(_)) {
            return;
        }
        self.renderer_died(reason);
    }

    pub fn state(&self) -> &SessionState {
        &self.state
    }

    pub fn frame(&self) -> Option<&Frame> {
        self.frame.as_ref()
    }

    /// Rects the last shared frame reported as changed; empty means the pixels
    /// were identical to the previous frame.
    pub fn last_damage(&self) -> &[Rect] {
        &self.damage
    }

    /// Whether the last frame arrived through shared memory rather than being
    /// copied over the pipe.
    pub fn shared_frames(&self) -> bool {
        self.shared_frames
    }

    /// The latest per-frame state, as reported with the last frame.
    pub fn cached_state(&self) -> Option<FrameInfo> {
        self.info
    }

    /// Scroll offset from the last frame (no round-trip).
    pub fn scroll_y(&self) -> f32 {
        self.info.map_or(0.0, |i| i.scroll_y)
    }

    /// Content height from the last frame (no round-trip).
    pub fn content_height(&self) -> f32 {
        self.info.map_or(0.0, |i| i.content_height)
    }

    /// Whether the last frame had a running animation (no round-trip).
    pub fn has_animations(&self) -> bool {
        self.info.is_some_and(|i| i.has_animations)
    }

    /// DOM node count from the last frame (no round-trip).
    pub fn node_count(&self) -> usize {
        self.info.map_or(0, |i| i.node_count as usize)
    }

    /// Display-item count from the last frame (no round-trip).
    pub fn display_items(&self) -> usize {
        self.info.map_or(0, |i| i.display_items as usize)
    }

    /// Console output forwarded by the renderer, as `(level, text)`.
    pub fn console(&self) -> &[(String, String)] {
        &self.console
    }

    /// URL of the document the renderer committed, once it has.
    pub fn committed_url(&self) -> Option<&str> {
        self.committed.as_deref()
    }

    /// The renderer process this document lives in. Two tabs of one site report
    /// the same pid; that is what sharing a process means.
    pub fn pid(&self) -> u32 {
        self.host.borrow().child.id()
    }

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
    pub fn kill(&mut self) -> Result<(), SessionError> {
        self.drop_children();
        self.host.borrow_mut().kill()?;
        self.state = SessionState::Crashed("renderer killed".into());
        Ok(())
    }

    /// Let go of this document without disturbing other tabs of the site; the
    /// process exits when this was its last document.
    pub fn close(&mut self) {
        if matches!(self.state, SessionState::Crashed(_)) {
            return;
        }
        self.drop_children();
        self.release_target();
    }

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
    pub fn shutdown(&mut self) -> Result<(), SessionError> {
        self.release_target();
        Ok(())
    }
}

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
