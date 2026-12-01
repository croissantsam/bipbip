//! Build a flat display list by walking the layout tree in paint order.

use swiftforge_layout::{BoxKind, LayoutBox};

/// A rectangle in device-independent pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// A paint operation.
#[derive(Debug, Clone, PartialEq)]
pub enum Paint {
    /// Fill a rectangle with an RGB color.
    FillRect {
        rect: Rect,
        color: (u8, u8, u8),
        border_radius: f32,
        opacity: f32,
    },
    /// Draw an RGBA image scaled into rect.
    Image {
        rect: Rect,
        pixels: Vec<u8>,
        img_width: u32,
        img_height: u32,
    },
    /// Draw a run of text at a baseline position.
    TextRun {
        x: f32,
        baseline_y: f32,
        font_size: f32,
        color: (u8, u8, u8),
        text: String,
    },
}

/// A display item: a node id (for hit testing / debugging) plus a paint op.
#[derive(Debug, Clone, PartialEq)]
pub struct DisplayItem {
    pub node: u32,
    pub paint: Paint,
}

/// An ordered display list.
#[derive(Debug, Clone, Default)]
pub struct DisplayList {
    pub items: Vec<DisplayItem>,
}

/// Walk `root` and emit paint commands in back-to-front order.
pub fn build_display_list(root: &LayoutBox) -> DisplayList {
    let mut list = DisplayList::default();
    collect(root, &mut list);
    list
}

fn collect(b: &LayoutBox, list: &mut DisplayList) {
    // Background first (if any).
    if let Some(bg) = b.background.filter(|_| !b.hidden) {
        let br = b.border_rect();
        list.items.push(DisplayItem {
            node: b.node.0,
            paint: Paint::FillRect {
                rect: Rect {
                    x: br.x,
                    y: br.y,
                    width: br.width,
                    height: br.height,
                },
                color: bg,
                border_radius: b.border_radius,
                opacity: b.opacity,
            },
        });
    }

    // Text lines.
    if (b.kind == BoxKind::Text || !b.lines.is_empty()) && !b.hidden {
        let line_height = if b.line_height > 0.0 { b.line_height } else { b.font_size * 1.2 };
        for line in &b.lines {
            let baseline = b.rect.y + line.y + b.font_size * 0.8;
            let x = match b.text_align {
                1 => b.rect.x + (b.rect.width - line.width).max(0.0) / 2.0,
                2 => b.rect.x + (b.rect.width - line.width).max(0.0),
                _ => b.rect.x,
            };
            list.items.push(DisplayItem {
                node: b.node.0,
                paint: Paint::TextRun {
                    x,
                    baseline_y: baseline,
                    font_size: b.font_size,
                    color: b.color,
                    text: b.text.clone(),
                },
            });
            if b.text_decoration {
                let uw = line.width.max(b.font_size * 0.5);
                list.items.push(DisplayItem {
                    node: b.node.0,
                    paint: Paint::FillRect {
                        rect: Rect { x, y: baseline + 1.0, width: uw, height: 1.0 },
                        color: b.color,
                        border_radius: 0.0,
                        opacity: b.opacity,
                    },
                });
            }
            let _ = line_height;
        }
    }

    // Children.
    for child in &b.children {
        collect(child, list);
    }
}