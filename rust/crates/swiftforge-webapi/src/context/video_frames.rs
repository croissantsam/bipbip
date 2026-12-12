//! What a page's `<video>` elements show, for the host that paints them.
//!
//! The picture comes from `swiftforge-media` (`frame_at`), which decodes the
//! sample the playhead is on through the platform decoder. Nothing here lays
//! out: the page paints each picture inside the element's own box.

use swiftforge_dom::Document;
use swiftforge_dom::NodeId;

use crate::context::WebContext;

impl WebContext {
    /// The picture of every `<video>` in the main document that has one:
    /// the node, the picture's size, the version of the picture and its RGBA.
    ///
    /// The version changes when the decoded picture changes, so a host that
    /// diffs frames sees a new picture and not the same one twice.
    pub fn video_snapshots(&self) -> Vec<(NodeId, u32, u32, u64, Vec<u8>)> {
        let nodes = video_nodes(&self.state.dom.borrow());
        self.pictures(nodes)
    }

    /// The picture of every `<video>` that plays a live stream (`srcObject`).
    ///
    /// A renderer that hands a file's picture to the shell's player paints none
    /// of it (ADR 0066), but a stream has no URL for that player to open: the
    /// page is the only thing that can show it, so it paints these itself.
    pub fn stream_video_snapshots(&self) -> Vec<(NodeId, u32, u32, u64, Vec<u8>)> {
        let dom = self.state.dom.clone();
        let nodes: Vec<NodeId> = video_nodes(&dom.borrow())
            .into_iter()
            .filter(|node| {
                matches!(
                    swiftforge_media::element_property(&dom, *node, "srcObject"),
                    Some(swiftforge_js::Value::Object(_))
                )
            })
            .collect();
        self.pictures(nodes)
    }

    /// The picture of each of `nodes` that has one now.
    fn pictures(&self, nodes: Vec<NodeId>) -> Vec<(NodeId, u32, u32, u64, Vec<u8>)> {
        let dom = self.state.dom.clone();
        let now = self.state.timers.borrow().now();
        nodes
            .into_iter()
            .filter_map(|node| {
                let frame = swiftforge_media::frame_at(&dom, node, now)?;
                Some((node, frame.width, frame.height, frame.version, frame.rgba))
            })
            .collect()
    }
}

/// The document's `<video>` elements, in document order.
fn video_nodes(doc: &Document) -> Vec<NodeId> {
    doc.descendants(doc.root())
        .into_iter()
        .filter(|id| doc.node(*id).tag() == Some("video"))
        .collect()
}
