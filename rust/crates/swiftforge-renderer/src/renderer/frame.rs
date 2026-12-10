//! The frame path: rasterized pixels to IPC messages, in a shared-memory buffer
//! when one has been negotiated and as a copy over the pipe when it has not.

use swiftforge_ipc::{Message, Rect};

use crate::damage::{copy_rect, list_damage, Damage};
use crate::{Renderer, SharedFrame};

impl Renderer {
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

/// Write `pixels` into the shared buffer and describe what changed.
///
/// Only the rows and columns that differ from the buffer's previous contents
/// are copied, so a static page repaint writes nothing at all. Returns `None`
/// when the caller should send a copied frame instead.
#[cfg(unix)]
pub(crate) fn shared_frame_messages(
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
pub(crate) fn shared_frame_messages(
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
