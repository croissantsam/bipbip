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
    },
    /// Start a new document at `url`; the renderer answers with
    /// `RequestResource { kind: Document }`.
    Navigate { request_id: RequestId, url: String },
    /// The renderer's new document is now the one displayed.
    Commit { url: String },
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
    /// Cancel in-flight work; the frame keeps rendering its current document.
    Stop,
    /// Report the last frames and hang up.
    Shutdown,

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
    /// `document.cookie` write, or another origin-scoped change the browser
    /// must arbitrate.
    SetCookie { url: String, header: String },
    /// A feature needs a permission decision (camera, clipboard, …).
    NeedPermission { origin: String, feature: String },
    Console { level: ConsoleLevel, text: String },
    /// The renderer committed a new document at `url`.
    DidCommit { url: String, origin: String },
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
    },
    /// The renderer hit a resource limit (memory, nodes, script time).
    LimitExceeded { resource: String, limit: u64 },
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
            | Message::Stop
            | Message::Shutdown => Direction::BrowserToRenderer,

            Message::RequestResource { .. }
            | Message::SetCookie { .. }
            | Message::NeedPermission { .. }
            | Message::Console { .. }
            | Message::DidCommit { .. }
            | Message::FrameReady { .. }
            | Message::Frame { .. }
            | Message::LimitExceeded { .. } => Direction::RendererToBrowser,
        }
    }

    /// Short name for logs and diagnostics.
    pub fn name(&self) -> &'static str {
        match self {
            Message::LoadDocument { .. } => "LoadDocument",
            Message::Navigate { .. } => "Navigate",
            Message::Commit { .. } => "Commit",
            Message::Resize { .. } => "Resize",
            Message::Input(_) => "Input",
            Message::ResourceReady { .. } => "ResourceReady",
            Message::ResourceFailed { .. } => "ResourceFailed",
            Message::Stop => "Stop",
            Message::Shutdown => "Shutdown",
            Message::RequestResource { .. } => "RequestResource",
            Message::SetCookie { .. } => "SetCookie",
            Message::NeedPermission { .. } => "NeedPermission",
            Message::Console { .. } => "Console",
            Message::DidCommit { .. } => "DidCommit",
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
        },
        Message::Navigate {
            request_id: 8,
            url: "https://b.example/next".into(),
        },
        Message::Commit {
            url: "https://a.example/".into(),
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
        Message::Stop,
        Message::Shutdown,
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
            origin: "https://a.example".into(),
            feature: "clipboard-read".into(),
        },
        Message::Console {
            level: ConsoleLevel::Warn,
            text: "deprecated".into(),
        },
        Message::DidCommit {
            url: "https://a.example/".into(),
            origin: "https://a.example".into(),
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
        },
        Message::LimitExceeded {
            resource: "js.heap".into(),
            limit: 64 * 1024 * 1024,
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
                | "ResourceFailed" | "Stop" | "Shutdown" => Direction::BrowserToRenderer,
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
