//! The media elements a page has, with their boxes, as JSON for the shell.
//!
//! Phase 1 of ADR 0066: the shell stops guessing what a `<video>` plays. The
//! element's state comes from `swiftforge-media` through the page's web context
//! (resolved URL, playhead, duration, picture size); the box comes from the
//! layout this page painted, so the shell's own player can sit where the picture
//! goes. The shape is
//! `{"elements":[{"node":…,"tag":…,"url":…,"rect":{x,y,width,height},"paused":…,"time":…,"duration":…,"width":…,"height":…,"ready":…}]}`.
//!
//! The commands go the other way: `play`, `pause` and `seek` reach the same
//! element state a script would drive, so the page's events (`play`, `pause`,
//! `timeupdate`) still fire.

use std::collections::HashMap;

use swiftforge_display::Rect;
use swiftforge_layout::{BoxKind, LayoutBox};

use super::InteractivePage;

/// One element, with the box it paints in.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedMedia {
    /// The document node, which is what `media_command` names.
    pub node: u32,
    /// `video` or `audio`.
    pub tag: &'static str,
    /// The `src`, resolved against the page.
    pub url: String,
    /// The element's own box, in the page's coordinates. Zero when it has none
    /// (an `<audio>` paints no box).
    pub rect: Rect,
    pub paused: bool,
    /// Whether the page made the element silent.
    pub muted: bool,
    /// The element's gain, 0 to 1.
    pub volume: f64,
    pub time: f64,
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub ready: bool,
}

impl InteractivePage {
    /// Every media element of the document, in document order.
    pub fn media_elements(&self) -> Vec<PlacedMedia> {
        let rects = self.media_rects();
        self.ctx
            .media_elements()
            .into_iter()
            .map(|m| PlacedMedia {
                node: m.node.0,
                tag: m.tag,
                url: m.url,
                rect: rects
                    .get(&m.node.0)
                    .copied()
                    .unwrap_or(Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 0.0,
                        height: 0.0,
                    }),
                paused: m.paused,
                muted: m.muted,
                volume: m.volume,
                time: m.time,
                duration: m.duration,
                width: m.width,
                height: m.height,
                ready: m.ready,
            })
            .collect()
    }

    /// The snapshot, as the JSON the shell reads.
    pub fn media_json(&self) -> String {
        let elements: Vec<String> = self
            .media_elements()
            .iter()
            .map(PlacedMedia::to_json)
            .collect();
        format!("{{\"elements\":[{}]}}", elements.join(","))
    }

    /// Whether a frame decodes and paints the `<video>` pictures itself.
    ///
    /// A renderer hosting the page turns it off: the shell's platform player
    /// paints the picture (ADR 0066), and the confined process never asks the
    /// codec service, so a playing video cannot crash it.
    pub fn set_video_paint(&mut self, on: bool) {
        self.video_paint = on;
    }

    /// Drive one element's transport. `false` when the node is not a media
    /// element or the command is not `play`, `pause` or `seek`.
    pub fn media_command(&self, node: u32, command: &str, value: f64) -> bool {
        self.ctx
            .media_command(swiftforge_dom::NodeId(node), command, value)
    }

    /// The box of every video node: the tree the page last painted, or the one
    /// it laid out, as hit testing reads them.
    fn media_rects(&self) -> HashMap<u32, Rect> {
        let mut rects = HashMap::new();
        let Some(root) = self.painted_layout.as_ref().or(self.layout.as_ref()) else {
            return rects;
        };
        let mut stack: Vec<&LayoutBox> = vec![root];
        while let Some(b) = stack.pop() {
            if b.kind == BoxKind::Video {
                rects.insert(
                    b.node.0,
                    Rect {
                        x: b.rect.x,
                        y: b.rect.y,
                        width: b.rect.width,
                        height: b.rect.height,
                    },
                );
            }
            for c in &b.children {
                stack.push(c);
            }
        }
        rects
    }
}

impl PlacedMedia {
    fn to_json(&self) -> String {
        format!(
            "{{\"node\":{},\"tag\":\"{}\",\"url\":\"{}\",\
             \"rect\":{{\"x\":{},\"y\":{},\"width\":{},\"height\":{}}},\
             \"paused\":{},\"muted\":{},\"volume\":{},\
             \"time\":{},\"duration\":{},\
             \"width\":{},\"height\":{},\"ready\":{}}}",
            self.node,
            self.tag,
            escape(&self.url),
            num(f64::from(self.rect.x)),
            num(f64::from(self.rect.y)),
            num(f64::from(self.rect.width)),
            num(f64::from(self.rect.height)),
            self.paused,
            self.muted,
            num(self.volume),
            num(self.time),
            num(self.duration),
            self.width,
            self.height,
            self.ready
        )
    }
}

/// A JSON-safe number: a non-finite value has no JSON spelling.
fn num(v: f64) -> String {
    if v.is_finite() {
        format!("{v}")
    } else {
        "0".to_string()
    }
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}
