//! The renderer process (ADR 0010, phase 3a).
//!
//! It owns the engine — HTML, CSS, layout, raster — and nothing else. Documents
//! arrive from the browser process already fetched, and pixels leave as
//! [`Message::Frame`]. When this process dies, only this process dies.
//!
//! Not yet true in this phase, and not claimed: page scripts do not run here
//! yet, no fetcher is installed, and OS-level socket denial arrives with the
//! sandbox (phase 4). Brokered subresource requests are phase 3c.
//!
//! Phase 3a renders the document itself: subresource requests
//! ([`Message::RequestResource`]) are answered in phase 3c, when navigation
//! becomes a browser-side state machine.

use std::io::{self, Read, Write};

use swiftforge_ipc::{FrameReader, FrameWriter, IpcError, Message, Rect};
use swiftforge_origin::Origin;
use swiftforge_page::{InteractivePage, Viewport};

/// What the renderer knows between messages.
pub struct Renderer {
    page: Option<InteractivePage>,
    /// The document source, kept so a resize can rebuild the page.
    html: Option<String>,
    url: String,
    origin: String,
    width: u32,
    height: u32,
}

impl Default for Renderer {
    fn default() -> Self {
        Self::new()
    }
}

impl Renderer {
    pub fn new() -> Self {
        Renderer {
            page: None,
            html: None,
            url: String::new(),
            origin: "null".into(),
            width: 800,
            height: 600,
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
            Message::LoadDocument { url, body, .. } => {
                let html = String::from_utf8_lossy(body).into_owned();
                self.url = url.clone();
                self.origin = Origin::from_page_url(url).header_value();
                self.page = Some(InteractivePage::new(&html, self.viewport()));
                self.html = Some(html);
                vec![Message::DidCommit {
                    url: url.clone(),
                    origin: self.origin.clone(),
                }]
            }
            Message::Resize { width, height } => {
                self.width = *width;
                self.height = *height;
                // The page's viewport is fixed at construction, so rebuild it
                // from the source we kept.
                if let Some(html) = &self.html {
                    self.page = Some(InteractivePage::new(html, self.viewport()));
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

    /// Render the current document into frame messages (empty when there is no
    /// document, or the canvas is too large to send over the pipe).
    pub fn render(&mut self) -> Vec<Message> {
        let Some(page) = self.page.as_mut() else {
            return Vec::new();
        };
        page.render();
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
        vec![
            Message::FrameReady {
                width,
                height,
                damage: vec![Rect {
                    x: 0,
                    y: 0,
                    width,
                    height,
                }],
            },
            Message::Frame {
                width,
                height,
                rgba: canvas.pixels.clone(),
            },
        ]
    }

    pub fn url(&self) -> &str {
        &self.url
    }
}

/// Serve one browser connection until the pipe closes or `Shutdown` arrives.
pub fn serve<R: Read, W: Write>(reader: R, writer: W) -> Result<(), IpcError> {
    let mut frames_in = FrameReader::new(reader);
    let mut frames_out = FrameWriter::new(writer);
    let mut renderer = Renderer::new();
    while let Some(msg) = frames_in.read_frame()? {
        let shutdown = matches!(msg, Message::Shutdown);
        let mut out = renderer.handle(&msg);
        if renderer.needs_render(&msg) {
            out.extend(renderer.render());
        }
        for reply in out {
            frames_out.write_frame(&reply)?;
        }
        // Frames are buffered; the browser waits on them.
        frames_out.flush()?;
        if shutdown {
            break;
        }
    }
    Ok(())
}

/// Entry point used by the binary: serve stdio.
pub fn serve_stdio() -> io::Result<()> {
    let stdout = io::stdout();
    let writer = io::BufWriter::new(stdout);
    serve(io::stdin(), writer).map_err(io::Error::other)
}
