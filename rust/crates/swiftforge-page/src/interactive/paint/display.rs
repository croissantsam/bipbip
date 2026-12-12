//! The display stage: publish the frame's geometry to the page, lay out the
//! nested documents, and build the display list the raster reads.

use swiftforge_display::build_display_list_with;

use super::super::damage::image_key;
use super::super::images::add_canvas_paints;
use super::super::images::add_image_paints;
use super::super::media::add_video_paints;
use super::super::*;

impl InteractivePage {
    /// Build this frame's display list and the pixel key of each op.
    ///
    /// `root` is the unscrolled tree the nested documents are laid out for;
    /// `painted` is the tree the list is built from (the scrolled copy when a
    /// scroll container moved its content).
    pub(super) fn display_frame(
        &mut self,
        root: &LayoutBox,
        painted: &LayoutBox,
    ) -> (DisplayList, Vec<u64>) {
        // Observers take their geometry from this frame and no other: publish
        // its boxes here, instead of letting the web API lay the document out a
        // second time (which would miss this cascade's CSP `style-src` policy,
        // external sheets and `matchMedia` decisions, and report rectangles no
        // one painted).
        self.layout_revision += 1;
        self.publish_layout_snapshot(self.layout_revision);
        // Nested documents first: they are laid out at their box size, and the
        // display list composites their pixels in tree order below.
        self.sync_frames(root);
        let mut list = build_display_list_with(painted, &self.frame_paints());
        let mut keys = vec![0u64; list.items.len()];
        // Emit images from <img> elements backed by cached decoded RGBA.
        add_image_paints(painted, &mut list, &mut keys);
        // Canvas pixels come from the document's own contexts, so each op is
        // keyed by the version of the drawing state it was painted from.
        let canvases = self.ctx.canvas_snapshots();
        add_canvas_paints(painted, &mut list, &mut keys, &canvases);
        // A video paints the picture its playhead is on, decoded by the media
        // layer and keyed by the version of that picture.
        // A page that hands its videos to the shell's player decodes nothing:
        // the box is a hole the native layer paints (ADR 0066).
        let videos = if self.video_paint {
            self.ctx.video_snapshots()
        } else {
            // A stream element has no URL for the shell's player to open, so
            // the page paints it from the stream's own picture. A file's
            // picture stays the shell's (ADR 0066).
            self.ctx.stream_video_snapshots()
        };
        add_video_paints(painted, &mut list, &mut keys, &videos);
        self.key_frame_images(&list, &mut keys);
        // The caret, the selected range and the keyboard focus ring are not the
        // document's paint: they are layered on the list here, so an edit costs
        // their own small rects and not a re-layout of the page.
        self.paint_editing(painted, &mut list, &mut keys);
        debug_assert_eq!(
            keys.len(),
            list.items.len(),
            "every op needs its key: the diff reads them by index"
        );
        (list, keys)
    }

    /// Key every frame's image op by the version of the frame it was painted
    /// from.
    ///
    /// A frame's pixels are an image op like any other, and the diff compares
    /// image ops by key. Without one, a repaint inside a frame would compare
    /// equal to the previous frame and the page would keep the old pixels.
    fn key_frame_images(&self, list: &DisplayList, keys: &mut [u64]) {
        for (i, item) in list.items.iter().enumerate() {
            if let swiftforge_display::Paint::Image {
                img_width,
                img_height,
                pixels,
                ..
            } = &item.paint
            {
                if let Some(frame) = self.frames.get(&NodeId(item.node)) {
                    keys[i] = image_key(
                        &format!("__frame_{}:{}", item.node, frame.version),
                        *img_width,
                        *img_height,
                        pixels.len(),
                    );
                }
            }
        }
    }
}
