//! Editing geometry and the Tab order: where the caret sits, the bands a
//! selection paints, and which element Tab reaches next.
//!
//! The edit model itself is `swiftforge_editing` (a control's UTF-16
//! selection, a `contenteditable` anchor and focus). This module only reads
//! that state and turns it into places on the page: the advance of the text
//! before the caret, measured with the same shaper that laid the line out, so a
//! caret lands between two glyphs and nowhere else.

use swiftforge_display::{DisplayItem, DisplayList, Paint, Rect};
use swiftforge_dom::{Document, NodeId, NodeKind};
use swiftforge_layout::LayoutBox;
use swiftforge_editing as editing;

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
            _ => attr("tabindex").is_some() || editing::editable_root(d, node).is_some(),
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

    /// The UTF-16 offset under a viewport point in a text control's value.
    fn control_offset_at(&self, node: NodeId, x: f32, _y: f32) -> Option<usize> {
        let root = self.painted_layout.as_ref().or(self.layout.as_ref())?;
        let d = self.dom.borrow();
        let value = editing::control_value(&d, node);
        let b = find_node_box(root, node)?;
        Some(swiftforge_layout::offset_in_run(
            &b.font,
            b.font_size,
            &value,
            b.letter_spacing,
            b.word_spacing,
            x - b.rect.x,
        ))
    }

    /// The host's absolute UTF-16 offset under a viewport point: the text box
    /// the point fell in holds it, so a second paragraph takes it too.
    fn editable_offset_at(&self, host: NodeId, x: f32, y: f32) -> Option<usize> {
        let document_y = y + self.scroll_y;
        let root = self.painted_layout.as_ref().or(self.layout.as_ref())?;
        let host_box = find_node_box(root, host)?;
        let boxes = text_boxes_with_base(host_box);
        let (b, base) = *boxes.iter().find(|(b, _)| covers(b, x, document_y))?;
        let offset = swiftforge_layout::offset_in_run(
            &b.font,
            b.font_size,
            &b.text,
            b.letter_spacing,
            b.word_spacing,
            x - b.rect.x,
        );
        Some(base + offset)
    }

    /// Place the caret where a click lands, in a text control or a
    /// `contenteditable` host. A point outside the element's text leaves the
    /// caret where it was.
    ///
    /// A host can hold several text nodes; the click picks the box it fell in
    /// and the offset is read in that box's own text, so a second paragraph
    /// takes the caret instead of the host's first one.
    pub(super) fn place_caret_at(&mut self, node: NodeId, x: f32, y: f32) {
        let d = self.dom.borrow();
        if editing::is_text_control(&d, node) {
            let value = editing::control_value(&d, node);
            let Some(offset) = self.control_offset_at(node, x, y) else {
                return;
            };
            let len = editing::utf16_len(&value);
            editing::set_caret(0, node, offset, len);
            return;
        }
        let Some(host) = editing::editable_root(&d, node) else {
            return;
        };
        let Some(at) = self.editable_offset_at(host, x, y) else {
            return;
        };
        if let Some(caret) = editing::caret_at(&d, host, at) {
            editing::place_caret(0, host, caret.text, caret.offset);
        }
    }

    /// Select from one viewport point to another: the element under the first
    /// point takes focus, that point is the anchor and the second is the focus,
    /// so a backwards drag selects backwards. This is a drag, not a click: no
    /// `click` event fires. Answers whether an editable element took it.
    pub fn select_range(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) -> bool {
        let d = self.dom.borrow();
        let Some(node) = self.element_at(x0, y0) else {
            return false;
        };
        if editing::is_text_control(&d, node) {
            let Some(anchor) = self.control_offset_at(node, x0, y0) else {
                return false;
            };
            let focus = self.control_offset_at(node, x1, y1).unwrap_or(anchor);
            let value = editing::control_value(&d, node);
            let len = editing::utf16_len(&value);
            drop(d);
            self.focus = Some(node);
            self.focus_from_keyboard = false;
            swiftforge_webapi::set_active_element(0, Some(node));
            let (start, end, direction) = if focus >= anchor {
                (anchor, focus, "forward")
            } else {
                (focus, anchor, "backward")
            };
            editing::set_control_selection(0, node, start, end, direction, len);
            return true;
        }
        let Some(host) = editing::editable_root(&d, node) else {
            return false;
        };
        let Some(anchor_at) = self.editable_offset_at(host, x0, y0) else {
            return false;
        };
        let focus_at = self.editable_offset_at(host, x1, y1).unwrap_or(anchor_at);
        let (Some(anchor), Some(focus)) = (
            editing::caret_at(&d, host, anchor_at),
            editing::caret_at(&d, host, focus_at),
        ) else {
            return false;
        };
        drop(d);
        self.focus = Some(host);
        self.focus_from_keyboard = false;
        swiftforge_webapi::set_active_element(0, Some(host));
        editing::place_selection(0, host, anchor, focus);
        true
    }

    /// Extend the current selection to a viewport point: the anchor stays and
    /// the focus moves, which is what a Shift+click does. Answers whether an
    /// editable element held a selection to extend.
    pub fn extend_selection_at(&mut self, x: f32, y: f32) -> bool {
        let Some(node) = self.focus else {
            return false;
        };
        let d = self.dom.borrow();
        // The point must land in the element that holds the selection; a
        // Shift+click elsewhere is a plain click, not an extension of a box the
        // pointer left.
        let Some(hit) = self.element_at(x, y) else {
            return false;
        };
        if editing::is_text_control(&d, node) {
            if hit != node && !d.descendants(node).contains(&hit) {
                return false;
            }
            let value = editing::control_value(&d, node);
            let len = editing::utf16_len(&value);
            let (start, end, direction) = editing::control_selection(0, node, len);
            // A backward selection's anchor is its end; every other selection
            // keeps its start as the anchor.
            let anchor = if direction == "backward" { end } else { start };
            let Some(target) = self.control_offset_at(node, x, y) else {
                return false;
            };
            drop(d);
            let (lo, hi, direction) = if target >= anchor {
                (anchor, target, "forward")
            } else {
                (target, anchor, "backward")
            };
            editing::set_control_selection(0, node, lo, hi, direction, len);
            return true;
        }
        let Some(host) = editing::editable_root(&d, node) else {
            return false;
        };
        if editing::editable_root(&d, hit) != Some(host) {
            return false;
        }
        let Some((anchor, _)) = editing::selection_in(&d, 0, host) else {
            return false;
        };
        let Some(at) = self.editable_offset_at(host, x, y) else {
            return false;
        };
        let Some(focus) = editing::caret_at(&d, host, at) else {
            return false;
        };
        drop(d);
        editing::place_selection(0, host, anchor, focus);
        true
    }

    /// The caret's box in viewport CSS pixels `(x, y, width, height)`, where an
    /// input method points its candidate window. `None` when no editable element
    /// holds the caret.
    pub fn caret_rect(&self) -> Option<(f32, f32, f32, f32)> {
        let focus = self.focus?;
        let root = self.painted_layout.as_ref().or(self.layout.as_ref())?;
        let d = self.dom.borrow();
        let (_, caret) = self.editing_rects(&d, root, focus);
        let rect = caret?;
        Some((rect.x, rect.y - self.scroll_y, rect.width, rect.height))
    }

    /// Write one IME composition update into the focused control or
    /// `contenteditable` host: `text` replaces the text the input method wrote
    /// before, and `commit` ends the composition. Answers whether the element
    /// took it.
    pub fn compose(&mut self, text: &str, commit: bool) -> bool {
        let Some(node) = self.focus else {
            return false;
        };
        let dom = self.dom.clone();
        let mut dispatch = |event: &str, fields: &[(&str, &str)]| {
            self.dispatch_with(node.0, event, fields);
        };
        editing::compose(&dom, 0, node, text, commit, &mut dispatch)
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
        let (bands, caret) = self.editing_rects(&d, root, focus);
        // A `::selection` rule may name the band's own colour; the engine's
        // default is what a page with no such rule gets.
        let band_colour = find_node_box(root, focus)
            .and_then(|b| b.selection_background)
            .unwrap_or(SELECTION);
        // The band paints behind the element's text, so it goes under the first
        // text run the selected box owns: a control's own run, or a text box
        // inside an editable host.
        let text_nodes: Vec<u32> = match find_node_box(root, focus) {
            Some(b) => text_boxes_with_base(b)
                .iter()
                .map(|(tb, _)| tb.node.0)
                .collect(),
            None => Vec::new(),
        };
        for rect in bands {
            let at = list.items.iter().position(|it| {
                matches!(it.paint, Paint::TextRun { .. })
                    && (it.node == focus.0 || text_nodes.contains(&it.node))
            });
            insert_item(list, keys, at, focus, rect, band_colour);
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

    /// Mark the selected part of each text box the frame paints, so the display
    /// list colours those glyphs with `::selection` and the band paints its
    /// background. A text control is a replaced box, which `::selection` does
    /// not match, so its own selection keeps the engine's colour.
    pub(super) fn apply_selection(&self, root: &mut LayoutBox) {
        let Some(focus) = self.focus else { return };
        let d = self.dom.borrow();
        if editing::is_text_control(&d, focus) {
            return;
        }
        let Some(host) = editing::editable_root(&d, focus) else {
            return;
        };
        let Some((anchor, focus_caret)) = editing::selection_in(&d, 0, host) else {
            return;
        };
        let end = editing::absolute(&d, host, focus_caret).unwrap_or(0);
        let start = editing::absolute(&d, host, anchor).unwrap_or(end);
        let (start, end) = (start.min(end), start.max(end));
        if start == end {
            return;
        }
        let Some(host_box) = find_node_box(root, host) else {
            return;
        };
        // The range is in the host's UTF-16 offsets; each text box takes its
        // own slice of it, in the byte offsets that box's text uses. A text box
        // carries no node id of its own, so the boxes are matched in walk order.
        let ranges: Vec<Option<(usize, usize)>> = text_boxes_with_base(host_box)
            .iter()
            .map(|(b, base)| {
                let len = editing::utf16_len(&b.text);
                let lo = start.saturating_sub(*base).min(len);
                let hi = end.saturating_sub(*base).min(len);
                (hi > lo).then(|| (prefix(&b.text, lo).len(), prefix(&b.text, hi).len()))
            })
            .collect();
        if let Some(host_box) = find_node_box_mut(root, host) {
            let mut boxes = Vec::new();
            text_boxes_mut(host_box, &mut boxes);
            for (b, range) in boxes.into_iter().zip(ranges) {
                b.selection_range = range;
            }
        }
    }

    /// The rects a selection paints (one band per text box it covers) and where
    /// the caret sits, in the list's own coordinates.
    fn editing_rects(
        &self,
        d: &Document,
        root: &LayoutBox,
        focus: NodeId,
    ) -> (Vec<Rect>, Option<Rect>) {
        if editing::is_text_control(d, focus) {
            let value = editing::control_value(d, focus);
            let len = editing::utf16_len(&value);
            let (start, end, _) = editing::control_selection(0, focus, len);
            let Some(b) = find_node_box(root, focus) else {
                return (Vec::new(), None);
            };
            let (selection, caret) = self.range_rects(b, &value, start, end);
            return (selection.into_iter().collect(), caret);
        }
        let Some(host) = editing::editable_root(d, focus) else {
            return (Vec::new(), None);
        };
        let Some(host_box) = find_node_box(root, host) else {
            return (Vec::new(), None);
        };
        let Some((anchor, focus)) = editing::selection_in(d, 0, host) else {
            return (Vec::new(), None);
        };
        let end = editing::absolute(d, host, focus).unwrap_or(0);
        let start = editing::absolute(d, host, anchor).unwrap_or(end);
        let (start, end) = (start.min(end), start.max(end));
        let boxes = text_boxes_with_base(host_box);
        let caret = caret_rect(&boxes, end);
        if start == end {
            return (Vec::new(), caret);
        }
        let mut bands = Vec::new();
        for (b, base) in &boxes {
            let len = editing::utf16_len(&b.text);
            let lo = start.saturating_sub(*base).min(len);
            let hi = end.saturating_sub(*base).min(len);
            if hi > lo {
                bands.push(band_rect(b, lo, hi));
            }
        }
        (bands, caret)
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
        let caret = Some(caret_rect_in(b, text, end));
        let selection = (start != end).then(|| band_rect_in(b, text, start, end));
        (selection, caret)
    }
}

/// The text boxes inside `b`'s subtree, in order, with the offset of each box's
/// first character in the subtree's text.
fn text_boxes_with_base(b: &LayoutBox) -> Vec<(&LayoutBox, usize)> {
    let mut out = Vec::new();
    let mut base = 0;
    fn walk<'a>(b: &'a LayoutBox, out: &mut Vec<(&'a LayoutBox, usize)>, base: &mut usize) {
        if b.kind == swiftforge_layout::BoxKind::Text {
            out.push((b, *base));
            *base += editing::utf16_len(&b.text);
            return;
        }
        for child in &b.children {
            walk(child, out, base);
        }
    }
    walk(b, &mut out, &mut base);
    out
}

/// Whether a viewport point is inside a text box.
fn covers(b: &LayoutBox, x: f32, y: f32) -> bool {
    let r = b.border_rect();
    x >= r.x && x <= r.x + r.width && y >= r.y && y <= r.y + r.height
}

/// The vertical band the first line of `b` occupies: its top and height.
fn line_band(b: &LayoutBox) -> (f32, f32) {
    let line = b.lines.first();
    let line_y = b.rect.y + line.map(|l| l.y).unwrap_or(0.0);
    let line_h = line.map(|l| l.height).unwrap_or(b.font_size * 1.2);
    let height = (line_h - 4.0).max(b.font_size * 0.8).max(8.0);
    (line_y + ((line_h - height) / 2.0).max(0.0), height)
}

/// The x of UTF-16 offset `offset` in `b`'s laid-out text.
fn x_at(b: &LayoutBox, offset: usize) -> f32 {
    b.rect.x
        + swiftforge_layout::measure_run(
            &b.font,
            b.font_size,
            prefix(&b.text, offset),
            b.letter_spacing,
            b.word_spacing,
        )
}

/// The caret rect at `offset` in the text `text` laid out in `b`.
fn caret_rect_in(b: &LayoutBox, text: &str, offset: usize) -> Rect {
    let (top, height) = line_band(b);
    let x = b.rect.x
        + swiftforge_layout::measure_run(
            &b.font,
            b.font_size,
            prefix(text, offset),
            b.letter_spacing,
            b.word_spacing,
        );
    Rect {
        x,
        y: top,
        width: CARET_WIDTH,
        height,
    }
}

/// The band `[from, to)` of `b`'s own text paints.
fn band_rect(b: &LayoutBox, from: usize, to: usize) -> Rect {
    let (top, height) = line_band(b);
    let x = x_at(b, from);
    Rect {
        x,
        y: top,
        width: (x_at(b, to) - x).max(0.0),
        height,
    }
}

/// The band `[from, to)` of the text `text` laid out in `b` paints.
fn band_rect_in(b: &LayoutBox, text: &str, from: usize, to: usize) -> Rect {
    let (top, height) = line_band(b);
    let x = b.rect.x
        + swiftforge_layout::measure_run(
            &b.font,
            b.font_size,
            prefix(text, from),
            b.letter_spacing,
            b.word_spacing,
        );
    let right = b.rect.x
        + swiftforge_layout::measure_run(
            &b.font,
            b.font_size,
            prefix(text, to),
            b.letter_spacing,
            b.word_spacing,
        );
    Rect {
        x,
        y: top,
        width: (right - x).max(0.0),
        height,
    }
}

/// The caret rect at the host's absolute offset `at`, in the text box that
/// holds it.
fn caret_rect(boxes: &[(&LayoutBox, usize)], at: usize) -> Option<Rect> {
    for (b, base) in boxes {
        let len = editing::utf16_len(&b.text);
        if at <= base + len {
            return Some(caret_rect_in(b, &b.text, at.saturating_sub(*base)));
        }
    }
    boxes
        .last()
        .map(|(b, _)| caret_rect_in(b, &b.text, editing::utf16_len(&b.text)))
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

/// The text boxes inside `b`'s subtree, in painting order, for a walk that
/// marks them.
fn text_boxes_mut<'a>(b: &'a mut LayoutBox, out: &mut Vec<&'a mut LayoutBox>) {
    if b.kind == swiftforge_layout::BoxKind::Text {
        out.push(b);
        return;
    }
    for child in &mut b.children {
        text_boxes_mut(child, out);
    }
}

/// The layout box for `node`, if this tree holds it.
fn find_node_box_mut<'a>(b: &'a mut LayoutBox, node: NodeId) -> Option<&'a mut LayoutBox> {
    if b.node == node {
        return Some(b);
    }
    for child in &mut b.children {
        if let Some(found) = find_node_box_mut(child, node) {
            return Some(found);
        }
    }
    None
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
