//! Editing geometry and the Tab order: where the caret sits, the band a
//! selection paints, and which element Tab reaches next.
//!
//! The edit model itself is `swiftforge_webapi::editing` (a control's UTF-16
//! selection, a `contenteditable` caret). This module only reads that state and
//! turns it into a place on the page: the advance of the text before the caret,
//! measured with the same shaper that laid the line out, so a caret lands
//! between two glyphs and nowhere else.

use swiftforge_display::{DisplayItem, DisplayList, Paint, Rect};
use swiftforge_dom::{Document, NodeId, NodeKind};
use swiftforge_layout::LayoutBox;

use super::*;

/// The engine's caret and keyboard focus ring (a visible blue, not the text
/// colour, so a test can tell a caret from a glyph).
const CARET: (u8, u8, u8) = (0x0a, 0x5f, 0xd6);
/// The band a selected text range paints behind its glyphs.
const SELECTION: (u8, u8, u8) = (0xb3, 0xd7, 0xff);
/// A caret is two device pixels wide, as a browser draws one.
const CARET_WIDTH: f32 = 2.0;
/// The ring a keyboard focus paints, in CSS pixels.
const RING_WIDTH: f32 = 2.0;

impl InteractivePage {
    /// Whether `node` takes focus with Tab: a control, a link, an editable host
    /// or anything with a non-negative `tabindex`.
    pub(super) fn is_focusable(&self, d: &Document, node: NodeId) -> bool {
        let n = d.node(node);
        if n.kind() != NodeKind::Element {
            return false;
        }
        let attr = |name: &str| {
            n.attributes()
                .get(name)
                .map(|v| v.trim().to_ascii_lowercase())
        };
        if attr("disabled").is_some() {
            return false;
        }
        if attr("tabindex")
            .and_then(|v| v.parse::<i32>().ok())
            .is_some_and(|v| v < 0)
        {
            return false;
        }
        match n.tag() {
            Some("input") => !attr("type").is_some_and(|ty| ty == "hidden"),
            Some("textarea") | Some("select") | Some("button") => true,
            Some("a") => attr("href").is_some(),
            _ => {
                attr("tabindex").is_some()
                    || swiftforge_webapi::editing::editable_root(d, node).is_some()
            }
        }
    }

    /// Tab / Shift-Tab: move focus to the next (or previous) focusable element,
    /// wrapping at the ends as a browser does. `:focus` follows on the next
    /// frame, and `document.activeElement` answers at once.
    pub(super) fn move_focus(&mut self, forward: bool) -> bool {
        let list: Vec<NodeId> = {
            let d = self.dom.borrow();
            d.descendants(d.root())
                .into_iter()
                .filter(|&id| self.is_focusable(&d, id))
                .collect()
        };
        if list.is_empty() {
            return false;
        }
        let current = self.focus.and_then(|f| list.iter().position(|&n| n == f));
        let next = match (current, forward) {
            (Some(i), true) => (i + 1) % list.len(),
            (Some(i), false) => (i + list.len() - 1) % list.len(),
            (None, true) => 0,
            (None, false) => list.len() - 1,
        };
        let node = list[next];
        self.focus = Some(node);
        self.focus_from_keyboard = true;
        swiftforge_webapi::set_active_element(0, Some(node));
        true
    }

    /// Place the caret where a click lands, in a text control or a
    /// `contenteditable` host. A point outside the element's text leaves the
    /// caret where it was.
    pub(super) fn place_caret_at(&mut self, node: NodeId, x: f32, y: f32) {
        let document_y = y + self.scroll_y;
        let Some(root) = self.painted_layout.as_ref().or(self.layout.as_ref()) else {
            return;
        };
        let d = self.dom.borrow();
        if swiftforge_webapi::editing::is_text_control(&d, node) {
            let value = swiftforge_webapi::editing::control_value(&d, node);
            let Some(b) = find_node_box(root, node) else {
                return;
            };
            let offset = swiftforge_layout::offset_in_run(
                &b.font,
                b.font_size,
                &value,
                b.letter_spacing,
                b.word_spacing,
                x - b.rect.x,
            );
            let len = swiftforge_webapi::editing::utf16_len(&value);
            swiftforge_webapi::editing::set_caret(0, node, offset, len);
            return;
        }
        if let Some(editable) = swiftforge_webapi::editing::editable_root(&d, node) {
            if let Some(b) = text_box_under(root, editable, x, document_y) {
                let text = b.text.clone();
                let offset = swiftforge_layout::offset_in_run(
                    &b.font,
                    b.font_size,
                    &text,
                    b.letter_spacing,
                    b.word_spacing,
                    x - b.rect.x,
                );
                // A text run's box carries node 0, so the caret names the text
                // node the run was laid out from.
                if let Some(node) = first_text_node(&d, editable) {
                    swiftforge_webapi::editing::place_caret(0, editable, node, offset);
                }
            }
        }
    }

    /// Paint the caret, the selected range and the keyboard focus ring on top of
    /// the frame's own list, so a keystroke costs the caret's rect and not the
    /// page.
    pub(super) fn paint_editing(
        &mut self,
        root: &LayoutBox,
        list: &mut DisplayList,
        keys: &mut Vec<u64>,
    ) {
        let Some(focus) = self.focus else {
            return;
        };
        let d = self.dom.borrow();
        let (selection, caret) = self.editing_rects(&d, root, focus);
        // A selected range paints behind the element's text; the caret and the
        // ring paint above everything the box drew.
        if let Some(rect) = selection {
            let at = list
                .items
                .iter()
                .position(|it| it.node == focus.0 && matches!(it.paint, Paint::TextRun { .. }));
            insert_item(list, keys, at, focus, rect, SELECTION);
        }
        if let Some(rect) = caret {
            insert_item(list, keys, None, focus, rect, CARET);
        }
        if self.focus_from_keyboard {
            // The ring is the engine's own feedback, not a second outline: a box
            // that already paints one (`outline` from `:focus`, for example)
            // keeps exactly the ring its page asked for.
            if let Some(b) = find_node_box(root, focus).filter(|b| b.outline_width <= 0.0) {
                let br = b.border_rect();
                let ring = Rect {
                    x: br.x - RING_WIDTH,
                    y: br.y - RING_WIDTH,
                    width: br.width + RING_WIDTH * 2.0,
                    height: br.height + RING_WIDTH * 2.0,
                };
                // Four bands: a ring, not a filled box over the control.
                for band in [
                    Rect { x: ring.x, y: ring.y, width: ring.width, height: RING_WIDTH },
                    Rect {
                        x: ring.x,
                        y: ring.y + ring.height - RING_WIDTH,
                        width: ring.width,
                        height: RING_WIDTH,
                    },
                    Rect { x: ring.x, y: ring.y + RING_WIDTH, width: RING_WIDTH, height: (ring.height - RING_WIDTH * 2.0).max(0.0) },
                    Rect {
                        x: ring.x + ring.width - RING_WIDTH,
                        y: ring.y + RING_WIDTH,
                        width: RING_WIDTH,
                        height: (ring.height - RING_WIDTH * 2.0).max(0.0),
                    },
                ] {
                    insert_item(list, keys, None, focus, band, CARET);
                }
            }
        }
    }

    /// The rects the caret and the selected range occupy, in the list's own
    /// coordinates. `None` when the element paints no text.
    fn editing_rects(
        &self,
        d: &Document,
        root: &LayoutBox,
        focus: NodeId,
    ) -> (Option<Rect>, Option<Rect>) {
        if swiftforge_webapi::editing::is_text_control(d, focus) {
            let value = swiftforge_webapi::editing::control_value(d, focus);
            let len = swiftforge_webapi::editing::utf16_len(&value);
            let (start, end, _) = swiftforge_webapi::editing::control_selection(0, focus, len);
            let Some(b) = find_node_box(root, focus) else {
                return (None, None);
            };
            return self.range_rects(b, &value, start, end);
        }
        let Some(editable) = swiftforge_webapi::editing::editable_root(d, focus) else {
            return (None, None);
        };
        let Some(caret) = swiftforge_webapi::editing::caret_in(d, 0, editable) else {
            return (None, None);
        };
        // A text run's layout box carries node 0, not the text node it came
        // from, so the caret's box is the host's own text box.
        let Some(host) = find_node_box(root, editable) else {
            return (None, None);
        };
        let Some(b) = find_node_box(root, caret.text).or_else(|| first_text_box(host)) else {
            return (None, None);
        };
        let text = b.text.clone();
        self.range_rects(b, &text, caret.offset, caret.offset)
    }

    /// The caret rect at `end`, and the band between `start` and `end`, for the
    /// text `text` laid out in `b`.
    fn range_rects(
        &self,
        b: &LayoutBox,
        text: &str,
        start: usize,
        end: usize,
    ) -> (Option<Rect>, Option<Rect>) {
        let line = b.lines.first();
        let line_y = b.rect.y + line.map(|l| l.y).unwrap_or(0.0);
        let line_h = line.map(|l| l.height).unwrap_or(b.font_size * 1.2);
        let height = (line_h - 4.0).max(b.font_size * 0.8).max(8.0);
        let top = line_y + ((line_h - height) / 2.0).max(0.0);
        let x_at = |offset: usize| {
            b.rect.x
                + swiftforge_layout::measure_run(
                    &b.font,
                    b.font_size,
                    prefix(text, offset),
                    b.letter_spacing,
                    b.word_spacing,
                )
        };
        let caret = Rect {
            x: x_at(end),
            y: top,
            width: CARET_WIDTH,
            height,
        };
        let selection = (start != end).then(|| Rect {
            x: x_at(start),
            y: top,
            width: (x_at(end) - x_at(start)).max(0.0),
            height,
        });
        (selection, Some(caret))
    }
}

/// The part of `text` before UTF-16 offset `offset`.
fn prefix(text: &str, offset: usize) -> &str {
    let mut units = 0;
    for (index, ch) in text.char_indices() {
        if units >= offset {
            return &text[..index];
        }
        units += ch.len_utf16();
    }
    text
}

/// Add one edit op at `at` (or at the end), keeping the key list aligned.
fn insert_item(
    list: &mut DisplayList,
    keys: &mut Vec<u64>,
    at: Option<usize>,
    node: NodeId,
    rect: Rect,
    color: (u8, u8, u8),
) {
    let item = DisplayItem {
        node: node.0,
        paint: Paint::FillRect {
            rect,
            color,
            corners: Default::default(),
            blur: 0.0,
            opacity: 1.0,
        },
        clip: None,
    };
    match at {
        Some(index) => {
            list.items.insert(index, item);
            keys.insert(index, 0);
        }
        None => {
            list.items.push(item);
            keys.push(0);
        }
    }
}

/// The layout box for `node`, if this tree holds it.
fn find_node_box<'a>(b: &'a LayoutBox, node: NodeId) -> Option<&'a LayoutBox> {
    if b.node == node {
        return Some(b);
    }
    for child in &b.children {
        if let Some(found) = find_node_box(child, node) {
            return Some(found);
        }
    }
    None
}

/// The text box under a point inside `editable`'s own layout subtree.
fn text_box_under<'a>(root: &'a LayoutBox, editable: NodeId, x: f32, y: f32) -> Option<&'a LayoutBox> {
    let host = find_node_box(root, editable)?;
    fn walk<'a>(b: &'a LayoutBox, x: f32, y: f32) -> Option<&'a LayoutBox> {
        if b.kind == swiftforge_layout::BoxKind::Text {
            let r = b.border_rect();
            if x >= r.x && x <= r.x + r.width && y >= r.y && y <= r.y + r.height {
                return Some(b);
            }
        }
        for child in &b.children {
            if let Some(found) = walk(child, x, y) {
                return Some(found);
            }
        }
        None
    }
    walk(host, x, y)
}

/// The first text node inside `root`, which is where an edit writes.
fn first_text_node(d: &Document, root: NodeId) -> Option<NodeId> {
    d.descendants(root)
        .into_iter()
        .find(|&id| d.node(id).kind() == NodeKind::Text)
}

/// The first text box inside `b`'s subtree: where an editable host's text was
/// laid out.
fn first_text_box(b: &LayoutBox) -> Option<&LayoutBox> {
    if b.kind == swiftforge_layout::BoxKind::Text {
        return Some(b);
    }
    for child in &b.children {
        if let Some(found) = first_text_box(child) {
            return Some(found);
        }
    }
    None
}
