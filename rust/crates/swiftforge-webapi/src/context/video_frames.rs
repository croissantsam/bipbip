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
        let dom = self.state.dom.clone();
        let now = self.state.timers.borrow().now();
        let nodes = video_nodes(&dom.borrow());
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
