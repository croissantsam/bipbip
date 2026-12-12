//! The layout stage: the `<img>` intrinsic sizes, the tree itself, the inline
//! `<svg>` serialization, and the copy a scrolled frame paints.

use swiftforge_layout::layout_document_in_viewport;

use super::super::svg::refresh_inline_svgs;
use super::super::*;
use super::ms_since;

/// What the layout stage reported, for the frame's stage counters.
pub(super) struct LayoutSplit {
    pub(super) images: f64,
    pub(super) tree: f64,
    pub(super) svg: f64,
    pub(super) copy: f64,
}

/// A frame's geometry: the tree the page keeps, and the copy it paints when a
/// scroll container moves its content.
pub(super) struct LaidFrame {
    /// The tree in document coordinates, kept for the extent and the next
    /// scroll.
    pub(super) root: LayoutBox,
    /// `root` with every scroll container's offset applied, when one scrolls.
    pub(super) scrolled: Option<LayoutBox>,
    pub(super) split: LayoutSplit,
}

impl LaidFrame {
    /// The tree the frame paints: the scrolled copy when there is one.
    pub(super) fn painted(&self) -> &LayoutBox {
        self.scrolled.as_ref().unwrap_or(&self.root)
    }

    /// The tree the frame paints, to mark on it what the selection adds before
    /// the display list carries it.
    pub(super) fn painted_mut(&mut self) -> &mut LayoutBox {
        match self.scrolled.as_mut() {
            Some(scrolled) => scrolled,
            None => &mut self.root,
        }
    }
}

impl InteractivePage {
    /// Lay the document out for the current viewport, on the styles the cascade
    /// just computed.
    pub(super) fn layout_frame(&mut self, cache: &swiftforge_css::StyleCache) -> LaidFrame {
        let styles = cache.styles();
        // Give <img> elements their intrinsic decoded size when the author did
        // not specify width/height.
        let layout_images_started = std::time::Instant::now();
        self.apply_intrinsic_image_sizes();
        let layout_images = ms_since(layout_images_started);
        let layout_tree_started = std::time::Instant::now();
        let mut root = {
            let d = self.dom.borrow();
            layout_document_in_viewport(&d, styles, self.viewport.width, self.viewport.height)
        };
        let layout_tree = ms_since(layout_tree_started);
        let layout_svg_started = std::time::Instant::now();
        refresh_inline_svgs(&self.dom.borrow(), &mut root);
        let layout_svg = ms_since(layout_svg_started);
        let layout_copy_started = std::time::Instant::now();
        self.layout = Some(root.clone());
        // A scroll container paints its content at its own offset and clips the
        // rest, which the document-scroll translation cannot express: the frame
        // paints a copy of the tree with those offsets applied. `layout` keeps
        // the unscrolled geometry the extent is measured from. The copy is a
        // local until the frame is built, so painting borrows no field.
        let scrolled = if self.scroll_offsets.is_empty() {
            None
        } else {
            let mut scrolled = root.clone();
            crate::scroll::apply_scroll_offsets(&mut scrolled, &self.scroll_offsets);
            Some(scrolled)
        };
        let layout_copy = ms_since(layout_copy_started);
        LaidFrame {
            root,
            scrolled,
            split: LayoutSplit {
                images: layout_images,
                tree: layout_tree,
                svg: layout_svg,
                copy: layout_copy,
            },
        }
    }

    /// Give `<img>` elements their intrinsic decoded size when the author did
    /// not specify width/height, so a small icon is not stretched to the
    /// container width (which produced a large black square).
    fn apply_intrinsic_image_sizes(&mut self) {
        let cache = swiftforge_render::image_cache();
        let cache = cache.lock().unwrap();
        let mut d = self.dom.borrow_mut();
        let ids: Vec<_> = d.descendants(d.root());
        for id in ids {
            if d.node(id).tag() != Some("img") {
                continue;
            }
            let (src, has_w, has_h) = {
                let n = d.node(id);
                let a = n.attributes();
                (
                    a.get("src").map(|s| s.to_string()),
                    a.contains("width"),
                    a.contains("height"),
                )
            };
            let src = match src {
                Some(s) => s,
                None => continue,
            };
            if has_w && has_h {
                continue;
            }
            if let Some((w, h, _)) = cache.get(&src) {
                let n = d.node_mut(id);
                if !has_w {
                    n.attributes_mut().set("width".to_string(), w.to_string());
                }
                if !has_h {
                    n.attributes_mut().set("height".to_string(), h.to_string());
                }
            }
        }
    }
}
