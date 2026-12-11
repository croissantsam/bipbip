//! Images and canvas in the display list: source decoding, paint ops and keys.

use std::collections::HashMap;
use swiftforge_dom::Document;
use swiftforge_dom::NodeId;
use super::damage::image_key;

/// The colour the canvas is painted with: the root element's background, or the
/// body's when the root has none. CSS propagates either over the whole viewport,
/// so a box shorter than the window does not leave white beneath it.
pub(super) fn canvas_background_color(
    doc: &Document,
    styles: &HashMap<NodeId, swiftforge_css::ComputedStyle>,
) -> Option<[u8; 4]> {
    let (mut root, mut body) = (None, None);
    for id in doc.descendants(doc.root()) {
        match doc.node(id).tag() {
            Some("html") if root.is_none() => root = Some(id),
            Some("body") if body.is_none() => body = Some(id),
            _ => {}
        }
    }
    for id in [root, body].into_iter().flatten() {
        let Some((r, g, b, a)) = styles.get(&id).and_then(swiftforge_layout::background_color) else {
            continue;
        };
        if a <= 0.0 {
            continue;
        }
        // The canvas under the page is opaque white, so a translucent root
        // background is composited over white, as a browser shows it.
        let over = |c: u8| (c as f32 * a + 255.0 * (1.0 - a)).round().clamp(0.0, 255.0) as u8;
        return Some([over(r), over(g), over(b), 255]);
    }
    None
}

/// Cache key for an inline `<svg>`, derived from its serialized markup so it is
/// stable across renders and identical markup reuses the same decoded pixels.
pub(super) fn inline_svg_key(xml: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    xml.hash(&mut h);
    format!("__inline_svg_{:016x}", h.finish())
}

/// Point the box for `id` at `key`, so its paint comes from the image cached
/// for this render rather than from a key that another document may reuse.
pub(super) fn retarget_image_src(b: &mut swiftforge_layout::LayoutBox, id: swiftforge_dom::NodeId, key: &str) {
    if b.node == id {
        b.image_src = key.to_string();
        return;
    }
    for c in &mut b.children {
        retarget_image_src(c, id, key);
    }
}

/// Decode a source a canvas `drawImage` named, without fetching: pixels the
/// engine already decoded, or the bytes a `data:` URL carries.
pub(super) fn decode_canvas_source(src: &str) -> Option<(u32, u32, Vec<u8>)> {
    if let Ok(cache) = swiftforge_render::image_cache().lock() {
        if let Some((w, h, px)) = cache.get(src) {
            return Some((*w, *h, px.clone()));
        }
    }
    let bytes = crate::navigation::decode_data_url(src)?;
    swiftforge_render::decode_image(&bytes)
}

/// Emit one image op per canvas that has a surface: the element's own backing
/// store, painted inside its box and clipped to it (`overflow: hidden` is the
/// canvas default). `visible-size` scaling happens in the rasteriser, so a
/// canvas whose CSS box is larger than its pixel grid is scaled, not stretched
/// by layout.
pub(super) fn add_canvas_paints(
    root: &swiftforge_layout::LayoutBox,
    list: &mut swiftforge_display::DisplayList,
    keys: &mut Vec<u64>,
    canvases: &[(swiftforge_dom::NodeId, u32, u32, u64, Vec<u8>)],
) {
    let mut stack = vec![root];
    while let Some(b) = stack.pop() {
        if b.kind == swiftforge_layout::BoxKind::Canvas && !b.hidden {
            if let Some((_, w, h, version, px)) = canvases.iter().find(|c| c.0 == b.node) {
                if *w > 0 && *h > 0 && !px.is_empty() {
                    let rect = swiftforge_display::Rect {
                        x: b.rect.x,
                        y: b.rect.y,
                        width: b.rect.width,
                        height: b.rect.height,
                    };
                    keys.push(image_key(
                        &format!("__canvas_{}:{}", b.node.0, version),
                        *w,
                        *h,
                        px.len(),
                    ));
                    list.items.push(swiftforge_display::DisplayItem {
                        node: b.node.0,
                        clip: Some(swiftforge_display::Clip { rect, radius: 0.0 }),
                        paint: swiftforge_display::Paint::Image {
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

pub(super) fn add_image_paints(
    root: &swiftforge_layout::LayoutBox,
    list: &mut swiftforge_display::DisplayList,
    keys: &mut Vec<u64>,
) {
    let mut stack = vec![root];
    while let Some(b) = stack.pop() {
        if b.kind == swiftforge_layout::BoxKind::Image && !b.image_src.is_empty() {
            if let Ok(cache) = swiftforge_render::image_cache().lock() {
                if let Some((w, h, px)) = cache.get(&b.image_src) {
                    // Skip fully-black decoded images (e.g. icons whose currentColor
                    // resolved to black): painting them yields ugly black squares.
                    if px.chunks(4).all(|p| p[0] == 0 && p[1] == 0 && p[2] == 0) {
                        continue;
                    }
                    keys.push(image_key(&b.image_src, *w, *h, px.len()));
                    list.items.push(swiftforge_display::DisplayItem {
                        node: b.node.0,
                        clip: None,
                        paint: swiftforge_display::Paint::Image {
                            rect: swiftforge_display::Rect {
                                x: b.rect.x,
                                y: b.rect.y,
                                width: b.rect.width,
                                height: b.rect.height,
                            },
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
