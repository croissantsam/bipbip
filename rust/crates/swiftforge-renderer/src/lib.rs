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
mod cache;
mod damage;
mod link;
mod renderer;
mod resources;
mod service_worker;
pub mod sandbox;

use std::collections::HashMap;

use swiftforge_display::DisplayList;
use swiftforge_ipc::Message;
use swiftforge_page::InteractivePage;

pub use link::Link;

// The behaviour lives in `renderer/`, one file per step of a message's life:
// the session, the document's subresources, the frame path and the serve loop.
// The types stay here because the binary and the tests name `Renderer` here.
pub use renderer::{serve, serve_stdio, serve_stdio_with, serve_with, ServeOptions};

/// What a request was for, so its answer can be applied.
enum Pending {
    Style,
    Script { url: String },
    Image { raw: String, url: String },
}

/// The prompt path of a renderer page: the document asks, the browser shows.
///
/// The host answers `None` and never a decision: showing a prompt takes a user,
/// and no device is reachable from this process. The id the page gave the
/// request travels to the browser and comes back in `PermissionAnswer`.
struct LinkPermissionHost {
    link: Link,
    origin: String,
}

impl swiftforge_page::permissions::PermissionHost for LinkPermissionHost {
    fn ask(
        &self,
        request: &swiftforge_page::permissions::PermissionRequest,
    ) -> Option<swiftforge_page::permissions::PermissionDecision> {
        let _ = self.link.send(&Message::NeedPermission {
            request_id: request.id,
            origin: self.origin.clone(),
            feature: request.kind.as_str().to_string(),
            detail: request.detail.clone(),
        });
        None
    }

    /// A granted notification goes to the browser, which owns the notification
    /// centre: the renderer has no device and no window to show it in.
    fn deliver_notification(&self, title: &str, body: &str) {
        let _ = self.link.send(&Message::NotificationShown {
            title: title.to_string(),
            body: body.to_string(),
            origin: self.origin.clone(),
        });
    }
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
    /// Answers this document's fetch workers get, routed by the message loop
    /// (ADR 0056, step 2).
    fetch_router: std::sync::Arc<crate::brokered::FetchRouter>,
    /// The live bodies page script reads (an event stream): the loop feeds
    /// each one from the browser's `StreamChunk`s.
    stream_router: std::sync::Arc<crate::brokered::StreamRouter>,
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
    /// The URLs the tab's session visited, so `:visited` rules match them. A
    /// document created after the message was received inherits the list.
    history: Vec<String>,
}

impl Default for Renderer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(all(test, unix))]
mod damage_tests {
    use super::*;
    use crate::damage::{full_rect, list_damage, Damage};
    use crate::renderer::frame::shared_frame_messages;
    use swiftforge_display::{DisplayItem, Paint, Rect as Box};
    use swiftforge_ipc::Rect;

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
                corners: Default::default(),
                blur: 0.0,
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
