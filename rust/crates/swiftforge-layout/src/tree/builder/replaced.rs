//! The boxes whose content is not their children: `<iframe>`, `<img>`/`<svg>`
//! and `<canvas>` size themselves from their attributes and their style.

use super::*;

impl<'a> Builder<'a> {
    /// A replaced box takes its size from its attributes and CSS, and never lays
    /// out the content the DOM nests inside it.
    pub(super) fn apply_replaced(&mut self, id: NodeId, ctx: &BoxCtx, layout: &mut LayoutBox) {
        match self.doc.node(id).tag() {
            Some("iframe") => self.frame_box(id, layout),
            Some("img") | Some("svg") => self.image_box(id, layout),
            Some("canvas") => self.canvas_box(id, ctx, layout),
            Some("video") => self.video_box(id, ctx, layout),
            _ => {}
        }
    }

    /// An `<iframe>` is a replaced box whose content is another document. It
    /// gets the HTML default 300x150 unless width/height say otherwise; CSS
    /// width/height below override both, as they do for images.
    fn frame_box(&self, id: NodeId, layout: &mut LayoutBox) {
        let node = self.doc.node(id);
        layout.kind = BoxKind::Frame;
        layout.frame_src = node
            .attributes()
            .get("src")
            .map(|s| s.to_string())
            .unwrap_or_default();
        let attr_w = node.attributes().get("width").and_then(|w| w.parse::<f32>().ok());
        let attr_h = node.attributes().get("height").and_then(|h| h.parse::<f32>().ok());
        layout.rect.width = attr_w.filter(|w| *w > 0.0).unwrap_or(300.0);
        layout.rect.height = attr_h.filter(|h| *h > 0.0).unwrap_or(150.0);
        layout.children.clear();
    }

    /// An `<img>` or an inline `<svg>`.
    fn image_box(&self, id: NodeId, layout: &mut LayoutBox) {
        let node = self.doc.node(id);
        layout.kind = BoxKind::Image;
        let attr_w = node.attributes().get("width").and_then(|w| w.parse::<f32>().ok());
        let attr_h = node.attributes().get("height").and_then(|h| h.parse::<f32>().ok());
        // Fall back to a sane default when neither an attribute nor a
        // positive containing width is available (e.g. a flex item with an
        // intrinsic width of 0), otherwise the icon collapses to 0x0.
        layout.rect.width = attr_w
            .filter(|w| *w > 0.0)
            .or(Some(layout.rect.width).filter(|w| *w > 0.0))
            .unwrap_or(16.0);
        layout.rect.height = attr_h
            .filter(|h| *h > 0.0)
            .or(Some(layout.rect.height).filter(|h| *h > 0.0))
            .unwrap_or(16.0);
        layout.children.clear();
    }

    /// A `<canvas>` is a replaced box. Its backing store is the `width`/`height`
    /// attribute pair (300x150 by default), and a CSS size wins over that pair,
    /// as in a browser. Fallback content is never laid out: the engine always
    /// gives a canvas a context.
    fn canvas_box(&self, id: NodeId, ctx: &BoxCtx, layout: &mut LayoutBox) {
        let node = self.doc.node(id);
        layout.kind = BoxKind::Canvas;
        let attr = |name: &str| {
            node.attributes()
                .get(name)
                .and_then(|v| v.parse::<f32>().ok())
                .filter(|v| *v > 0.0)
        };
        let css_w = ctx.style.get("width").is_some() && layout.rect.width > 0.0;
        let css_h = ctx.style.get("height").is_some() && layout.rect.height > 0.0;
        layout.rect.width = if css_w {
            layout.rect.width
        } else {
            attr("width").unwrap_or(300.0)
        };
        layout.rect.height = if css_h {
            layout.rect.height
        } else {
            attr("height").unwrap_or(150.0)
        };
        layout.image_src.clear();
        layout.children.clear();
    }

    /// A `<video>` is a replaced box: the `width`/`height` attribute pair, or
    /// 300x150 as the HTML default, unless CSS sets a size. Its fallback content
    /// is not laid out, because the engine always paints the decoded picture.
    fn video_box(&self, id: NodeId, ctx: &BoxCtx, layout: &mut LayoutBox) {
        let node = self.doc.node(id);
        layout.kind = BoxKind::Video;
        let attr = |name: &str| {
            node.attributes()
                .get(name)
                .and_then(|v| v.parse::<f32>().ok())
                .filter(|v| *v > 0.0)
        };
        let css_w = ctx.style.get("width").is_some() && layout.rect.width > 0.0;
        let css_h = ctx.style.get("height").is_some() && layout.rect.height > 0.0;
        layout.rect.width = if css_w {
            layout.rect.width
        } else {
            attr("width").unwrap_or(300.0)
        };
        layout.rect.height = if css_h {
            layout.rect.height
        } else {
            attr("height").unwrap_or(150.0)
        };
        layout.image_src.clear();
        layout.children.clear();
    }
}
