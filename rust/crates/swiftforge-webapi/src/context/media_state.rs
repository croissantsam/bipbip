//! What a page's media elements hold, for the shell's own player.
//!
//! Phase 1 of ADR 0066: the shell will hand a `<video>`'s URL to the platform
//! player, so it needs the element's own facts from where the document is: the
//! URL resolved against the page, the playhead, the duration and the picture
//! size. Nothing here lays out: the page adds each element's box.
//!
//! The element state is the one `swiftforge-media` already keeps
//! (`element_property`), read through the same accessors the DOM handle uses, so
//! the shell and a script never disagree about what is playing.

use swiftforge_dom::{Document, NodeId};
use swiftforge_js::Value;

use crate::context::{resolve_against, WebContext};

/// One media element's state at this instant.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaElement {
    /// The node the document holds it by, which is what a command names.
    pub node: NodeId,
    /// `video` or `audio`.
    pub tag: &'static str,
    /// The `src` resolved against the document URL, or empty when it has none.
    pub url: String,
    pub paused: bool,
    /// Whether the element is silent. A shell player must honour it: the page's
    /// `<video muted>` is the page's decision about sound.
    pub muted: bool,
    /// The element's gain, 0 to 1.
    pub volume: f64,
    /// The playhead, in seconds.
    pub time: f64,
    /// The source's length, in seconds; 0 while nothing is loaded.
    pub duration: f64,
    /// The picture size the container names, 0 until it is read.
    pub width: u32,
    pub height: u32,
    /// Whether a source decoded (`readyState >= HAVE_METADATA`), so a shell
    /// player has something to play.
    pub ready: bool,
    /// Whether the page asked for the element's picture (a capture, a canvas
    /// read): the host that paints it must lend it (ADR 0077).
    pub needs_picture: bool,
    /// Whether the page asked for picture-in-picture and no one left it yet.
    /// The shell opens its window on it (ADR 0068).
    pub picture_in_picture: bool,
}

impl WebContext {
    /// Every `<video>` and `<audio>` of the main document, in document order.
    pub fn media_elements(&self) -> Vec<MediaElement> {
        let dom = self.state.dom.clone();
        let page_url = self.state.page_url.borrow().clone();
        let nodes = media_nodes(&dom.borrow());
        nodes
            .into_iter()
            .filter_map(|node| {
                let tag = media_tag(dom.borrow().node(node).tag())?;
                let src = attribute(&dom, node, "src");
                let url = if src.is_empty() {
                    String::new()
                } else {
                    resolve_against(&page_url, &src)
                };
                let duration = number(&dom, node, "duration");
                Some(MediaElement {
                    node,
                    tag,
                    url,
                    paused: matches!(property(&dom, node, "paused"), Some(Value::Bool(true))),
                    muted: matches!(property(&dom, node, "muted"), Some(Value::Bool(true))),
                    volume: number(&dom, node, "volume").clamp(0.0, 1.0),
                    time: number(&dom, node, "currentTime"),
                    // A source that names no duration answers NaN, which JSON
                    // cannot carry: 0 says "no length yet", as a browser does.
                    duration: if duration.is_finite() { duration } else { 0.0 },
                    width: number(&dom, node, "videoWidth") as u32,
                    height: number(&dom, node, "videoHeight") as u32,
                    ready: number(&dom, node, "readyState") >= 1.0,
                    needs_picture: swiftforge_media::picture_requested(&dom, node),
                    picture_in_picture: matches!(
                        property(&dom, node, "pictureInPicture"),
                        Some(Value::Bool(true))
                    ),
                })
            })
            .collect()
    }

    /// Start every media element's source load, as a browser's resource
    /// selection does when its document is ready.
    ///
    /// The element otherwise loads on the first property read. A page that
    /// never reads one (`videoWidth`, the shell's snapshot) leaves it unloaded:
    /// no `loadedmetadata`, and a shell player with no URL to play.
    pub fn start_media_loads(&self) {
        let dom = self.state.dom.clone();
        let nodes = media_nodes(&dom.borrow());
        for node in nodes {
            swiftforge_media::start_load(&dom, node);
        }
    }

    /// Hand one element the picture its host paints, for the element's own
    /// reads: `captureStream()`, `drawImage(video)`, a frame callback (ADR
    /// 0074). A picture whose size does not match its bytes is dropped, so a
    /// page never reads pixels that were never painted.
    pub fn set_media_picture(&self, node: NodeId, width: u32, height: u32, rgba: Vec<u8>) {
        let dom = self.state.dom.clone();
        swiftforge_media::set_picture(&dom, node, width, height, rgba);
    }

    /// The media elements whose page read a picture since the last call.
    ///
    /// The renderer reports them at once, so the shell lends a picture at the
    /// moment of the read instead of at the next painted frame (ADR 0077).
    pub fn take_picture_demands(&self) -> Vec<NodeId> {
        swiftforge_media::take_demands()
    }

    /// Run one transport command on the element at `node`: `play`, `pause`, or
    /// `seek` to `value` seconds. `false` when the node is not a media element
    /// or the command is not one of the three.
    pub fn media_command(&self, node: NodeId, command: &str, value: f64) -> bool {
        let dom = self.state.dom.clone();
        swiftforge_media::transport(&dom, node, command, value) == Some(true)
    }
}

/// The document's `<video>` and `<audio>` elements, in document order.
pub(crate) fn media_nodes(doc: &Document) -> Vec<NodeId> {
    doc.descendants(doc.root())
        .into_iter()
        .filter(|id| media_tag(doc.node(*id).tag()).is_some())
        .collect()
}

fn media_tag(tag: Option<&str>) -> Option<&'static str> {
    match tag {
        Some("video") => Some("video"),
        Some("audio") => Some("audio"),
        _ => None,
    }
}

fn attribute(dom: &swiftforge_media::SharedDom, node: NodeId, name: &str) -> String {
    dom.borrow()
        .node(node)
        .attributes()
        .get(name)
        .map(|v| v.to_string())
        .unwrap_or_default()
}

fn property(dom: &swiftforge_media::SharedDom, node: NodeId, key: &str) -> Option<Value> {
    swiftforge_media::element_property(dom, node, key)
}

fn number(dom: &swiftforge_media::SharedDom, node: NodeId, key: &str) -> f64 {
    match property(dom, node, key) {
        Some(Value::Number(n)) => n,
        _ => 0.0,
    }
}
