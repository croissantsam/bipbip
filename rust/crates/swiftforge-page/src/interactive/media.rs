//! Video frames as pictures: the display list gets one image op per `<video>`
//! box that has a picture.
//!
//! The picture is the one the element's playhead is on, decoded by
//! `swiftforge-media` (`frame_at`) and handed to the page as straight RGBA. The
//! page calls this once per frame while a video is on screen; decoding happens
//! only when the playhead has moved to another sample, so a paused video costs
//! nothing and a playing one decodes one frame at a time.

use swiftforge_display::{Clip, DisplayItem, DisplayList, Paint, Rect};

use super::damage::image_key;

/// Emit one image op per video that has a decoded picture, inside its box and
/// clipped to it.
pub(super) fn add_video_paints(
    root: &swiftforge_layout::LayoutBox,
    list: &mut DisplayList,
    keys: &mut Vec<u64>,
    videos: &[(swiftforge_dom::NodeId, u32, u32, u64, Vec<u8>)],
) {
    let mut stack = vec![root];
    while let Some(b) = stack.pop() {
        if b.kind == swiftforge_layout::BoxKind::Video && !b.hidden {
            if let Some((_, w, h, version, px)) = videos.iter().find(|v| v.0 == b.node) {
                if *w > 0 && *h > 0 && !px.is_empty() {
                    let rect = Rect {
                        x: b.rect.x,
                        y: b.rect.y,
                        width: b.rect.width,
                        height: b.rect.height,
                    };
                    // The key carries the picture's version, so a new frame is a
                    // repaint and the same frame is not.
                    keys.push(image_key(
                        &format!("__video_{}:{}", b.node.0, version),
                        *w,
                        *h,
                        px.len(),
                    ));
                    list.items.push(DisplayItem {
                        node: b.node.0,
                        clip: Some(Clip {
                            rect,
                            corners: Default::default(),
                        }),
                        paint: Paint::Image {
                            rect,
                            pixels: px.clone(),
                            img_width: *w,
                            img_height: *h,
                        },
                    });
                }
            }
        }
        for c in &b.children {
            stack.push(c);
        }
    }
}
