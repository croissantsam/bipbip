//! The browser-side half of the process split (ADR 0010, phase 3a).
//!
//! [`Session`] owns one renderer process: it spawns it, hands it documents it
//! has fetched itself, collects frames and console output, and notices when the
//! renderer dies. It knows nothing about DOM, layout, or HTTP — the privileged
//! side keeps authority, the renderer keeps the engine.
//!
//! Frames are copied over the pipe in this phase (see [`Message::Frame`]);
//! shared memory replaces that in phase 3b without changing this interface.

use std::io;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use swiftforge_ipc::{Direction, IpcError, Message, PipeTransport, Rect, Transport};

/// How to start a renderer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RendererCommand {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub width: u32,
    pub height: u32,
}

impl RendererCommand {
    /// A renderer at `program`, 800×600 until told otherwise.
    pub fn new(program: impl Into<PathBuf>) -> Self {
        RendererCommand {
            program: program.into(),
            args: Vec::new(),
            width: 800,
            height: 600,
        }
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

/// A rendered frame, RGBA8, row-major.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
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
}

impl std::fmt::Display for SessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SessionError::Io(e) => write!(f, "renderer io error: {e}"),
            SessionError::Ipc(e) => write!(f, "renderer ipc error: {e}"),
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

/// One renderer process and the pipe that talks to it.
pub struct Session {
    command: RendererCommand,
    child: Child,
    transport: PipeTransport,
    /// The document last sent, so a crash can be recovered by reloading it.
    /// The browser holds these bytes: the renderer never fetches.
    last_document: Option<(String, Vec<u8>)>,
    frame: Option<Frame>,
    state: SessionState,
    console: Vec<(String, String)>,
    committed: Option<String>,
}

impl Session {
    /// Spawn a renderer and set its viewport.
    pub fn spawn(command: RendererCommand) -> Result<Self, SessionError> {
        let (child, transport) = spawn_child(&command)?;
        let mut session = Session {
            command,
            child,
            transport,
            last_document: None,
            frame: None,
            state: SessionState::Idle,
            console: Vec::new(),
            committed: None,
        };
        session.transport.send(Message::Resize {
            width: session.command.width,
            height: session.command.height,
        })?;
        Ok(session)
    }

    /// Hand a document to the renderer. The caller fetched it; the renderer
    /// only renders it.
    pub fn load(&mut self, url: &str, body: &[u8]) -> Result<(), SessionError> {
        self.last_document = Some((url.to_string(), body.to_vec()));
        self.frame = None;
        self.committed = None;
        self.state = SessionState::Loading;
        self.transport.send(Message::LoadDocument {
            request_id: 1,
            url: url.to_string(),
            body: body.to_vec(),
            content_type: "text/html".into(),
        })?;
        Ok(())
    }

    /// Process incoming messages for up to `timeout`, returning the frame when
    /// the renderer reports one. A dead renderer sets [`Self::state`] to
    /// `Crashed` and returns `Ok(None)`.
    pub fn pump(&mut self, timeout: Duration) -> Result<Option<Frame>, SessionError> {
        let deadline = Instant::now() + timeout;
        loop {
            match self.transport.try_recv() {
                Ok(Some(msg)) => {
                    self.handle(msg)?;
                    if let (SessionState::Idle, Some(frame)) = (&self.state, &self.frame) {
                        return Ok(Some(frame.clone()));
                    }
                }
                Ok(None) => {
                    if let Some(status) = self.child.try_wait()? {
                        self.state = SessionState::Crashed(format!("renderer exited: {status}"));
                        return Ok(None);
                    }
                    if Instant::now() >= deadline {
                        return Ok(None);
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(IpcError::Disconnected) => {
                    self.state = SessionState::Crashed("renderer pipe closed".into());
                    return Ok(None);
                }
                Err(err) => return Err(err.into()),
            }
        }
    }

    fn handle(&mut self, msg: Message) -> Result<(), SessionError> {
        match msg {
            Message::Frame {
                width,
                height,
                rgba,
            } => {
                self.frame = Some(Frame {
                    width,
                    height,
                    rgba,
                });
                self.state = SessionState::Idle;
            }
            Message::DidCommit { url, .. } => self.committed = Some(url),
            Message::Console { level, text } => {
                self.console.push((format!("{level:?}").to_lowercase(), text));
            }
            Message::LimitExceeded { resource, limit } => {
                self.console
                    .push(("error".into(), format!("{resource} limit reached ({limit})")));
            }
            // FrameReady only announces damage; the pixels follow in `Frame`.
            _ => {}
        }
        Ok(())
    }

    pub fn state(&self) -> &SessionState {
        &self.state
    }

    pub fn frame(&self) -> Option<&Frame> {
        self.frame.as_ref()
    }

    /// Console output forwarded by the renderer, as `(level, text)`.
    pub fn console(&self) -> &[(String, String)] {
        &self.console
    }

    /// URL of the document the renderer committed, once it has.
    pub fn committed_url(&self) -> Option<&str> {
        self.committed.as_deref()
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Resize the renderer's viewport. The next frame is drawn at the new size.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), SessionError> {
        self.command.width = width;
        self.command.height = height;
        self.transport.send(Message::Resize { width, height })?;
        Ok(())
    }

    /// Kill the renderer. The next [`Self::pump`] reports it as crashed.
    pub fn kill(&mut self) -> Result<(), SessionError> {
        self.child.kill()?;
        let _ = self.child.wait();
        self.state = SessionState::Crashed("renderer killed".into());
        Ok(())
    }

    /// Replace a crashed renderer and reload the last document. This is what a
    /// crash page's "Reload" does; the browser process is untouched.
    pub fn reload(&mut self) -> Result<(), SessionError> {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let (child, transport) = spawn_child(&self.command)?;
        self.child = child;
        self.transport = transport;
        self.frame = None;
        self.committed = None;
        self.transport.send(Message::Resize {
            width: self.command.width,
            height: self.command.height,
        })?;
        match self.last_document.clone() {
            Some((url, body)) => self.load(&url, &body),
            None => {
                self.state = SessionState::Idle;
                Ok(())
            }
        }
    }

    /// Ask the renderer to shut down cleanly.
    pub fn shutdown(&mut self) -> Result<(), SessionError> {
        let _ = self.transport.send(Message::Shutdown);
        let _ = self.child.wait();
        Ok(())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if matches!(self.state, SessionState::Crashed(_)) {
            return;
        }
        let _ = self.transport.send(Message::Shutdown);
        // Give the renderer a moment to exit before killing it.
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
