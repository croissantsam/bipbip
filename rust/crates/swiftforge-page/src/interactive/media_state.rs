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
    /// The `object-fit` the cascade gave the box: `fill`, `contain`, `cover`,
    /// `none` or `scale-down`. The shell's player scales the picture with it.
    pub object_fit: &'static str,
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
    /// The page asked for the element's picture, so the host that paints it
    /// must lend it (ADR 0077).
    pub needs_picture: bool,
    /// The page asked for picture-in-picture: the shell shows its window on
    /// this element (ADR 0068).
    pub picture_in_picture: bool,
}

impl InteractivePage {
    /// Every media element of the document, in document order.
    pub fn media_elements(&self) -> Vec<PlacedMedia> {
        let boxes = self.media_boxes();
        self.ctx
            .media_elements()
            .into_iter()
            .map(|m| {
                let (rect, fit) = boxes.get(&m.node.0).copied().unwrap_or((
                    Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 0.0,
                        height: 0.0,
                    },
                    0,
                ));
                PlacedMedia {
                node: m.node.0,
                tag: m.tag,
                url: m.url,
                rect,
                object_fit: fit_name(fit),
                paused: m.paused,
                muted: m.muted,
                volume: m.volume,
                time: m.time,
                duration: m.duration,
                width: m.width,
                height: m.height,
                ready: m.ready,
                needs_picture: m.needs_picture,
                picture_in_picture: m.picture_in_picture,
                }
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

    /// Hand one element the picture its host paints (ADR 0077): the page's own
    /// `captureStream()` and canvas reads answer what is on screen.
    pub fn set_media_picture(&mut self, node: u32, width: u32, height: u32, rgba: Vec<u8>) {
        self.ctx
            .set_media_picture(swiftforge_dom::NodeId(node), width, height, rgba);
    }

    /// The media elements whose page read a picture since the last call, as
    /// node ids: the host lends one at the moment of the read (ADR 0077).
    pub fn take_picture_demands(&mut self) -> Vec<u32> {
        self.ctx
            .take_picture_demands()
            .into_iter()
            .map(|node| node.0)
            .collect()
    }

    /// Drive one element's transport. `false` when the node is not a media
    /// element or the command is not `play`, `pause` or `seek`.
    pub fn media_command(&self, node: u32, command: &str, value: f64) -> bool {
        self.ctx
            .media_command(swiftforge_dom::NodeId(node), command, value)
    }

    /// The box of every video node, with the `object-fit` the cascade gave it:
    /// the tree the page last painted, or the one it laid out, as hit testing
    /// reads them.
    fn media_boxes(&self) -> HashMap<u32, (Rect, u8)> {
        let mut boxes = HashMap::new();
        let Some(root) = self.painted_layout.as_ref().or(self.layout.as_ref()) else {
            return boxes;
        };
        let mut stack: Vec<&LayoutBox> = vec![root];
        while let Some(b) = stack.pop() {
            if b.kind == BoxKind::Video {
                boxes.insert(
                    b.node.0,
                    (
                        Rect {
                            x: b.rect.x,
                            y: b.rect.y,
                            width: b.rect.width,
                            height: b.rect.height,
                        },
                        b.object_fit,
                    ),
                );
            }
            for c in &b.children {
                stack.push(c);
            }
        }
        boxes
    }
}

/// The `object-fit` keyword for the layout's code, so the shell names the same
/// value the page wrote.
fn fit_name(fit: u8) -> &'static str {
    match fit {
        1 => "contain",
        2 => "cover",
        3 => "none",
        4 => "scale-down",
        _ => "fill",
    }
}

impl PlacedMedia {
    fn to_json(&self) -> String {
        format!(
            "{{\"node\":{},\"tag\":\"{}\",\"url\":\"{}\",\
             \"rect\":{{\"x\":{},\"y\":{},\"width\":{},\"height\":{}}},\
             \"objectFit\":\"{}\",\"paused\":{},\"muted\":{},\"volume\":{},\
             \"time\":{},\"duration\":{},\
             \"width\":{},\"height\":{},\"ready\":{},\"pictureInPicture\":{},\
             \"needsPicture\":{}}}",
            self.node,
            self.tag,
            escape(&self.url),
            num(f64::from(self.rect.x)),
            num(f64::from(self.rect.y)),
            num(f64::from(self.rect.width)),
            num(f64::from(self.rect.height)),
            self.object_fit,
            self.paused,
            self.muted,
            num(self.volume),
            num(self.time),
            num(self.duration),
            self.width,
            self.height,
            self.ready,
            self.picture_in_picture,
            self.needs_picture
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
