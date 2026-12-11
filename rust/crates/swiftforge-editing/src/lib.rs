//! Text editing: a text control's own selection, a `contenteditable`
//! selection, an IME composition, and the order an edit makes — `beforeinput`,
//! then the mutation, then `input`.
//!
//! The model is the page's, not the host's: a text control's selection is a
//! pair of UTF-16 offsets, and a `contenteditable` selection is a pair of
//! carets (a text node plus an offset) — an anchor that stays and a focus that
//! moves. Both are per thread, like the `:focus` chain (every page runs on the
//! thread that made it), keyed by document and node.
//!
//! No document borrow lives across a dispatch: a listener reads the DOM, so an
//! edit is planned against the old document, `beforeinput` fires, the plan is
//! applied, and `input` fires. An edit inserts or deletes text through the DOM
//! the page already sees, so the next frame paints it with no second document.
//!
//! What is absent is written here rather than guessed: a text control's
//! `beforeinput` cannot be cancelled, there is no spellcheck, and
//! `execCommand` supports `insertText` only. An IME composes in its own module
//! ([`composition`]); it writes marked text into the DOM as
//! `insertCompositionText` and ends with `compositionend`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use swiftforge_dom::{Document, NodeId, NodeKind};

/// The document a page owns. The host hands its DOM bindings the same handle,
/// so an edit changes the document the page already reads.
pub type SharedDom = Rc<RefCell<Document>>;

mod composition;
pub use composition::compose;

/// A saved text-control selection: two UTF-16 offsets and which end moved.
#[derive(Clone, Copy, Debug)]
struct Selection {
    start: usize,
    end: usize,
    /// 0 = `none`, 1 = `forward`, 2 = `backward`.
    direction: u8,
}

/// A point in a `contenteditable` host: the text node it sits in and its
/// UTF-16 offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caret {
    pub text: NodeId,
    pub offset: usize,
}

/// A host's selection: the end that stays (`anchor`) and the end that moves
/// (`focus`). A collapsed selection holds the same caret twice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Editable {
    anchor: Caret,
    focus: Caret,
}

/// One composition (IME) session: the host's absolute text it covers and the
/// text the input method last wrote there.
#[derive(Clone, Debug)]
pub(crate) struct Composing {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

thread_local! {
    /// Each text control's own selection, by document and node.
    static CONTROL: RefCell<HashMap<(usize, NodeId), Selection>> = RefCell::new(HashMap::new());
    /// Each `contenteditable` host's selection, by document and host node.
    static EDITABLES: RefCell<HashMap<(usize, NodeId), Editable>> = RefCell::new(HashMap::new());
    /// Each host's open composition, by document and focused node.
    static COMPOSING: RefCell<HashMap<(usize, NodeId), Composing>> = RefCell::new(HashMap::new());
}

fn direction_name(direction: u8) -> &'static str {
    match direction {
        1 => "forward",
        2 => "backward",
        _ => "none",
    }
}

fn direction_code(name: &str) -> u8 {
    match name.trim().to_ascii_lowercase().as_str() {
        "forward" => 1,
        "backward" => 2,
        _ => 0,
    }
}

/// The UTF-16 length of a string, the unit every DOM offset uses.
pub fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// The byte index of UTF-16 offset `offset`, clamped to a character boundary.
fn byte_of_utf16(s: &str, offset: usize) -> usize {
    let mut units = 0;
    for (index, ch) in s.char_indices() {
        if units >= offset {
            return index;
        }
        units += ch.len_utf16();
    }
    s.len()
}

/// `s` with UTF-16 units `[from, to)` replaced by `insert`.
fn splice(s: &str, from: usize, to: usize, insert: &str) -> String {
    let len = utf16_len(s);
    let (from, to) = (from.min(len), to.min(len));
    let (from, to) = if to < from { (to, from) } else { (from, to) };
    let start = byte_of_utf16(s, from);
    let end = byte_of_utf16(s, to);
    let mut next = String::with_capacity(s.len() + insert.len());
    next.push_str(&s[..start]);
    next.push_str(insert);
    next.push_str(&s[end..]);
    next
}

/// The offset of the character before `offset`, and of the one after it.
fn char_before(s: &str, offset: usize) -> usize {
    let mut units = 0;
    let mut previous = 0;
    for ch in s.chars() {
        if units >= offset {
            return previous;
        }
        previous = units;
        units += ch.len_utf16();
    }
    previous
}

fn char_after(s: &str, offset: usize) -> usize {
    let mut units = 0;
    for ch in s.chars() {
        units += ch.len_utf16();
        if units > offset {
            return units;
        }
    }
    units
}

/// Whether `node` is a text control: an `<input>` of a text-like type, or a
/// `<textarea>`.
pub fn is_text_control(d: &Document, node: NodeId) -> bool {
    let n = d.node(node);
    match n.tag() {
        Some("textarea") => true,
        Some("input") => {
            let ty = n
                .attributes()
                .get("type")
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            matches!(
                ty.as_str(),
                "" | "text" | "search" | "url" | "tel" | "email" | "password" | "number"
            )
        }
        _ => false,
    }
}

/// The `contenteditable` host `node` belongs to, if it is editable.
///
/// The attribute is inherited: the nearest ancestor that names it decides, and
/// `contenteditable="false"` inside an editable host stops the inheritance.
pub fn editable_root(d: &Document, node: NodeId) -> Option<NodeId> {
    let mut current = Some(node);
    while let Some(id) = current {
        let n = d.node(id);
        if n.kind() == NodeKind::Element {
            if let Some(value) = n.attributes().get("contenteditable") {
                let value = value.trim().to_ascii_lowercase();
                if value == "false" {
                    return None;
                }
                return Some(id);
            }
        }
        current = n.parent();
    }
    None
}

/// `el.contentEditable`: `"inherit"` when the attribute is absent, else the
/// value the attribute names (`"true"` for an empty one).
pub fn contenteditable_value(d: &Document, node: NodeId) -> &'static str {
    match d.node(node).attributes().get("contenteditable") {
        None => "inherit",
        Some(value) => match value.trim().to_ascii_lowercase().as_str() {
            "false" => "false",
            "plaintext-only" => "plaintext-only",
            _ => "true",
        },
    }
}

/// A text control's value: an `<input>`'s `value` attribute, or a
/// `<textarea>`'s text content.
pub fn control_value(d: &Document, node: NodeId) -> String {
    match d.node(node).tag() {
        Some("textarea") => d.text_content(node),
        _ => d
            .node(node)
            .attributes()
            .get("value")
            .unwrap_or("")
            .to_string(),
    }
}

/// Write a text control's value. A textarea keeps its value as text content,
/// which is what it paints and what a form sends.
pub fn set_control_value(d: &mut Document, node: NodeId, value: &str) {
    if d.node(node).tag() == Some("textarea") {
        let children: Vec<NodeId> = d.node(node).children().to_vec();
        for child in children {
            d.remove(child);
        }
        let text = d.create_text(value);
        d.append(node, text);
    } else {
        d.node_mut(node)
            .attributes_mut()
            .set("value".into(), value.to_string());
    }
}

/// A text control's selection, clamped to `len`. A control a script never
/// selected answers a caret at the end, as a browser does.
pub fn control_selection(doc_key: usize, node: NodeId, len: usize) -> (usize, usize, &'static str) {
    CONTROL.with(|slot| {
        let map = slot.borrow();
        match map.get(&(doc_key, node)) {
            Some(sel) => (
                sel.start.min(len),
                sel.end.min(len),
                direction_name(sel.direction),
            ),
            None => (len, len, "none"),
        }
    })
}

/// Replace a text control's selection. The two offsets are clamped to `len`, and
/// a backwards pair collapses to its start rather than staying reversed.
pub fn set_control_selection(
    doc_key: usize,
    node: NodeId,
    start: usize,
    end: usize,
    direction: &str,
    len: usize,
) {
    let start = start.min(len);
    let end = end.min(len).max(start);
    CONTROL.with(|slot| {
        slot.borrow_mut().insert(
            (doc_key, node),
            Selection {
                start,
                end,
                direction: direction_code(direction),
            },
        );
    });
}

/// A collapsed text-control selection at `offset`.
pub fn set_caret(doc_key: usize, node: NodeId, offset: usize, len: usize) {
    set_control_selection(doc_key, node, offset, offset, "none", len);
}

/// A control's value changed under the page's feet (a script wrote `.value`):
/// its caret goes to the end, and the next edit starts from there.
pub fn value_replaced(doc_key: usize, node: NodeId, len: usize) {
    CONTROL.with(|slot| {
        slot.borrow_mut().insert(
            (doc_key, node),
            Selection {
                start: len,
                end: len,
                direction: 0,
            },
        );
    });
}

/// Every text node inside `root`, in document order, with the offset of its
/// first character in the host's concatenated text.
///
/// This is the map an edit reads: a range is two absolute offsets, and a caret
/// is turned back into a node and an offset from the same list.
pub fn text_runs(d: &Document, root: NodeId) -> Vec<(NodeId, usize, usize)> {
    let mut runs = Vec::new();
    let mut base = 0;
    for id in d.descendants(root) {
        if d.node(id).kind() == NodeKind::Text {
            let len = utf16_len(d.node(id).text().unwrap_or(""));
            runs.push((id, base, len));
            base += len;
        }
    }
    runs
}

/// The UTF-16 length of everything an editable host holds.
pub fn host_length(d: &Document, root: NodeId) -> usize {
    text_runs(d, root)
        .last()
        .map(|(_, base, len)| base + len)
        .unwrap_or(0)
}

/// The host's text: every text node, in order, concatenated.
pub fn host_text(d: &Document, root: NodeId) -> String {
    let mut out = String::new();
    for (text, _, _) in text_runs(d, root) {
        out.push_str(d.node(text).text().unwrap_or(""));
    }
    out
}

/// The absolute offset of `caret` in the host's text.
pub fn absolute(d: &Document, root: NodeId, caret: Caret) -> Option<usize> {
    text_runs(d, root)
        .into_iter()
        .find(|(text, _, _)| *text == caret.text)
        .map(|(_, base, len)| base + caret.offset.min(len))
}

/// The caret at absolute offset `at`, in the text node that holds it.
pub fn caret_at(d: &Document, root: NodeId, at: usize) -> Option<Caret> {
    let runs = text_runs(d, root);
    for (text, base, len) in &runs {
        if at <= base + len {
            return Some(Caret {
                text: *text,
                offset: at.saturating_sub(*base).min(*len),
            });
        }
    }
    runs.last().map(|(text, base, len)| Caret {
        text: *text,
        offset: at.saturating_sub(*base).min(*len),
    })
}

/// A saved caret, while its text node still belongs to the host.
fn valid_caret(d: &Document, root: NodeId, caret: Caret) -> Option<Caret> {
    if (caret.text.0 as usize) >= d.node_count() || d.node(caret.text).kind() != NodeKind::Text {
        return None;
    }
    if !d.descendants(root).contains(&caret.text) {
        return None;
    }
    let len = utf16_len(d.node(caret.text).text().unwrap_or(""));
    Some(Caret {
        offset: caret.offset.min(len),
        ..caret
    })
}

/// The end of the host's last text node: where a host nobody clicked writes.
fn end_caret(d: &Document, root: NodeId) -> Option<Caret> {
    text_runs(d, root)
        .last()
        .map(|(text, _, len)| Caret {
            text: *text,
            offset: *len,
        })
}

/// Place a `contenteditable` caret at a text node and offset.
pub fn place_caret(doc_key: usize, root: NodeId, text: NodeId, offset: usize) {
    let caret = Caret { text, offset };
    place_selection(doc_key, root, caret, caret);
}

/// Place a `contenteditable` selection: the anchor stays, the focus moves.
pub fn place_selection(doc_key: usize, root: NodeId, anchor: Caret, focus: Caret) {
    EDITABLES.with(|slot| {
        slot.borrow_mut()
            .insert((doc_key, root), Editable { anchor, focus });
    });
}

/// Forget a `contenteditable` selection (a fresh document or host).
pub fn clear_caret(doc_key: usize, root: NodeId) {
    EDITABLES.with(|slot| {
        slot.borrow_mut().remove(&(doc_key, root));
    });
    COMPOSING.with(|slot| {
        slot.borrow_mut().remove(&(doc_key, root));
    });
}

/// The selection an edit reads: the saved one while its text nodes still belong
/// to the host, else a caret at the end of the host's last text node.
pub fn selection_in(d: &Document, doc_key: usize, root: NodeId) -> Option<(Caret, Caret)> {
    let saved = EDITABLES.with(|slot| slot.borrow().get(&(doc_key, root)).copied());
    if let Some(sel) = saved {
        if let (Some(anchor), Some(focus)) = (
            valid_caret(d, root, sel.anchor),
            valid_caret(d, root, sel.focus),
        ) {
            return Some((anchor, focus));
        }
    }
    let end = end_caret(d, root)?;
    Some((end, end))
}

/// The focus end of a host's selection: where a typed character goes.
pub fn caret_in(d: &Document, doc_key: usize, root: NodeId) -> Option<Caret> {
    selection_in(d, doc_key, root).map(|(_, focus)| focus)
}

/// A composition session's state for `node`, and the map it lives in.
pub(crate) fn composing_map<R>(
    f: impl FnOnce(&mut HashMap<(usize, NodeId), Composing>) -> R,
) -> R {
    COMPOSING.with(|slot| f(&mut slot.borrow_mut()))
}

/// What one key asks for, decided before any event fires so the document is
/// never borrowed while a listener runs.
enum KeyPlan {
    /// Replace a text control's range with `data` (empty = delete it).
    ControlEdit {
        input_type: &'static str,
        data: String,
        from: usize,
        to: usize,
    },
    /// Move a text control's caret; no edit, so no edit event.
    ControlCaret { to: usize },
    /// Replace the host's range between two carets with `data`. A `None` caret
    /// means an empty host, which has no text node yet.
    EditableEdit {
        input_type: &'static str,
        data: String,
        start: Option<Caret>,
        end: Option<Caret>,
    },
    /// Move the host's selection; no edit, so no edit event.
    EditableCaret {
        anchor: Option<Caret>,
        focus: Option<Caret>,
    },
    /// The element took the key and changes nothing.
    Consumed,
}

impl KeyPlan {
    /// The `(inputType, data)` an edit reports, or `None` for a key that only
    /// moves a caret or is consumed.
    fn edit_event(&self) -> Option<(&'static str, &str)> {
        match self {
            KeyPlan::ControlEdit {
                input_type, data, ..
            }
            | KeyPlan::EditableEdit {
                input_type, data, ..
            } => Some((input_type, data)),
            _ => None,
        }
    }
}

fn printable(key: &str) -> bool {
    key.chars().count() == 1
}

/// Plan the edit one key makes, without changing anything.
fn plan_key(d: &Document, doc_key: usize, node: NodeId, key: &str) -> Option<KeyPlan> {
    if is_text_control(d, node) {
        return control_plan(d, doc_key, node, key);
    }
    let root = editable_root(d, node)?;
    editable_plan(d, doc_key, root, key)
}

fn control_plan(d: &Document, doc_key: usize, node: NodeId, key: &str) -> Option<KeyPlan> {
    let value = control_value(d, node);
    let len = utf16_len(&value);
    let (start, end, _) = control_selection(doc_key, node, len);
    Some(match key {
        "Backspace" | "Delete" => {
            let (from, to, input_type) = if start != end {
                (start, end, if key == "Backspace" {
                    "deleteContentBackward"
                } else {
                    "deleteContentForward"
                })
            } else if key == "Backspace" {
                if start == 0 {
                    return Some(KeyPlan::Consumed);
                }
                (char_before(&value, start), start, "deleteContentBackward")
            } else {
                if end >= len {
                    return Some(KeyPlan::Consumed);
                }
                (end, char_after(&value, end), "deleteContentForward")
            };
            KeyPlan::ControlEdit {
                input_type,
                data: String::new(),
                from,
                to,
            }
        }
        "Enter" if d.node(node).tag() == Some("textarea") => KeyPlan::ControlEdit {
            input_type: "insertLineBreak",
            data: "\n".to_string(),
            from: start,
            to: end,
        },
        // Enter in a one-line field is the page's to handle: it fires `change`
        // and submits the form, which needs the document, not this module.
        "Enter" => return None,
        "ArrowLeft" => KeyPlan::ControlCaret {
            to: if start != end { start } else { char_before(&value, start) },
        },
        "ArrowRight" => KeyPlan::ControlCaret {
            to: if start != end { end } else { char_after(&value, end) },
        },
        "Home" => KeyPlan::ControlCaret { to: 0 },
        "End" => KeyPlan::ControlCaret { to: len },
        key if printable(key) => KeyPlan::ControlEdit {
            input_type: "insertText",
            data: key.to_string(),
            from: start,
            to: end,
        },
        _ => return None,
    })
}

fn editable_plan(d: &Document, doc_key: usize, root: NodeId, key: &str) -> Option<KeyPlan> {
    let selection = selection_in(d, doc_key, root);
    let anchor = selection.map(|(anchor, _)| anchor);
    let focus = selection.map(|(_, focus)| focus);
    let anchor_at = anchor.and_then(|caret| absolute(d, root, caret));
    let focus_at = focus.and_then(|caret| absolute(d, root, caret));
    let (a, f) = (
        anchor_at.unwrap_or_else(|| host_length(d, root)),
        focus_at.unwrap_or_else(|| host_length(d, root)),
    );
    let (start, end) = (a.min(f), a.max(f));
    let text = host_text(d, root);
    let extend = key.strip_prefix("Shift+");
    let base = extend.unwrap_or(key);
    if let Some(base) = extend {
        let target = match base {
            "ArrowLeft" => Some(char_before(&text, f)),
            "ArrowRight" => Some(char_after(&text, f)),
            "Home" => Some(0),
            "End" => Some(utf16_len(&text)),
            _ => None,
        };
        return target.map(|to| KeyPlan::EditableCaret {
            anchor,
            focus: caret_at(d, root, to),
        });
    }
    Some(match base {
        "Backspace" | "Delete" => {
            let (from, to, input_type) = if start != end {
                (
                    start,
                    end,
                    if base == "Backspace" {
                        "deleteContentBackward"
                    } else {
                        "deleteContentForward"
                    },
                )
            } else if base == "Backspace" {
                if f == 0 {
                    return Some(KeyPlan::Consumed);
                }
                (char_before(&text, f), f, "deleteContentBackward")
            } else {
                if f >= utf16_len(&text) {
                    return Some(KeyPlan::Consumed);
                }
                (f, char_after(&text, f), "deleteContentForward")
            };
            KeyPlan::EditableEdit {
                input_type,
                data: String::new(),
                start: caret_at(d, root, from),
                end: caret_at(d, root, to),
            }
        }
        "ArrowLeft" => {
            let to = if start != end { start } else { char_before(&text, f) };
            let caret = caret_at(d, root, to);
            KeyPlan::EditableCaret {
                anchor: caret,
                focus: caret,
            }
        }
        "ArrowRight" => {
            let to = if start != end { end } else { char_after(&text, f) };
            let caret = caret_at(d, root, to);
            KeyPlan::EditableCaret {
                anchor: caret,
                focus: caret,
            }
        }
        "Home" | "End" => {
            let to = if base == "Home" { 0 } else { utf16_len(&text) };
            let caret = caret_at(d, root, to);
            KeyPlan::EditableCaret {
                anchor: caret,
                focus: caret,
            }
        }
        key if printable(key) => KeyPlan::EditableEdit {
            input_type: "insertText",
            data: key.to_string(),
            start: caret_at(d, root, start),
            end: caret_at(d, root, end),
        },
        _ => return None,
    })
}

/// Replace the host's text between two absolute offsets, inserting `data`
/// once. Answers the absolute offset just past the inserted text.
fn replace_range(d: &mut Document, root: NodeId, from: usize, to: usize, data: &str) -> usize {
    let (from, to) = (from.min(to), to.max(from));
    let runs = text_runs(d, root);
    if runs.is_empty() {
        let text = d.create_text(data);
        d.append(root, text);
        return utf16_len(data);
    }
    let mut inserted = false;
    for (node, base, len) in runs {
        let end = base + len;
        let lo = from.saturating_sub(base).min(len);
        let hi = to.saturating_sub(base).min(len);
        let insert_here = !inserted && from >= base && from <= end;
        if lo == hi && !insert_here {
            continue;
        }
        let current = d.node(node).text().unwrap_or("").to_string();
        let next = splice(&current, lo, hi, if insert_here { data } else { "" });
        if insert_here {
            inserted = true;
        }
        d.node_mut(node).set_text(next);
    }
    from + utf16_len(data)
}

/// Apply a planned edit and leave the caret after the change.
fn apply_plan(dom: &SharedDom, doc_key: usize, node: NodeId, plan: &KeyPlan) {
    match plan {
        KeyPlan::ControlEdit {
            data, from, to, ..
        } => {
            let mut d = dom.borrow_mut();
            let value = control_value(&d, node);
            let next = splice(&value, *from, *to, data);
            set_control_value(&mut d, node, &next);
            let caret = from + utf16_len(data);
            set_caret(doc_key, node, caret, utf16_len(&next));
        }
        KeyPlan::ControlCaret { to } => {
            let d = dom.borrow();
            let len = utf16_len(&control_value(&d, node));
            set_caret(doc_key, node, *to, len);
        }
        KeyPlan::EditableEdit {
            data, start, end, ..
        } => {
            let mut d = dom.borrow_mut();
            let total = host_length(&d, node);
            let from = start.and_then(|c| absolute(&d, node, c)).unwrap_or(total);
            let to = end.and_then(|c| absolute(&d, node, c)).unwrap_or(total);
            let at = replace_range(&mut d, node, from.min(to), from.max(to), data);
            if let Some(caret) = caret_at(&d, node, at) {
                place_caret(doc_key, node, caret.text, caret.offset);
            }
        }
        KeyPlan::EditableCaret { anchor, focus } => {
            if let (Some(anchor), Some(focus)) = (anchor, focus) {
                place_selection(doc_key, node, *anchor, *focus);
            }
        }
        KeyPlan::Consumed => {}
    }
}

/// Fire one event with the fields an edit listener reads.
pub(crate) fn fire_fields(
    dispatch: &mut dyn FnMut(&str, &[(&str, &str)]),
    event: &str,
    fields: &[(&str, &str)],
) {
    dispatch(event, fields);
}

/// Apply one key to the focused control or `contenteditable` host.
///
/// The host supplies `dispatch`, so the same code serves the page (whose
/// dispatcher runs listeners) and a test (whose dispatcher records). The answer
/// is whether the element took the key: a printable character, `Backspace`,
/// `Delete`, an arrow, `Home`/`End`, or a newline in a textarea.
///
/// `beforeinput` cannot cancel the edit yet: a handler's `preventDefault()` is
/// not read here.
pub fn apply_key(
    dom: &SharedDom,
    doc_key: usize,
    node: NodeId,
    key: &str,
    dispatch: &mut dyn FnMut(&str, &[(&str, &str)]),
) -> bool {
    let plan = {
        let d = dom.borrow();
        plan_key(&d, doc_key, node, key)
    };
    let Some(plan) = plan else {
        return false;
    };
    if let Some((input_type, data)) = plan.edit_event() {
        fire_fields(
            dispatch,
            "beforeinput",
            &[("inputType", input_type), ("data", data), ("isComposing", "false")],
        );
    }
    apply_plan(dom, doc_key, node, &plan);
    if let Some((input_type, data)) = plan.edit_event() {
        fire_fields(
            dispatch,
            "input",
            &[("inputType", input_type), ("data", data), ("isComposing", "false")],
        );
    }
    true
}

/// Replace the focused element's selection with `text`, as one `insertText`
/// edit. A host that produced text without a composition (a plain keystroke
/// through the input context, a dead key) sends it here. Answers whether an
/// editable element took it.
pub fn insert_text(
    dom: &SharedDom,
    doc_key: usize,
    node: NodeId,
    text: &str,
    dispatch: &mut dyn FnMut(&str, &[(&str, &str)]),
) -> bool {
    let plan = {
        let d = dom.borrow();
        if is_text_control(&d, node) {
            let value = control_value(&d, node);
            let len = utf16_len(&value);
            let (start, end, _) = control_selection(doc_key, node, len);
            KeyPlan::ControlEdit {
                input_type: "insertText",
                data: text.to_string(),
                from: start,
                to: end,
            }
        } else if let Some(root) = editable_root(&d, node) {
            let selection = selection_in(&d, doc_key, root);
            KeyPlan::EditableEdit {
                input_type: "insertText",
                data: text.to_string(),
                start: selection.map(|(anchor, _)| anchor),
                end: selection.map(|(_, focus)| focus),
            }
        } else {
            return false;
        }
    };
    fire_fields(
        dispatch,
        "beforeinput",
        &[("inputType", "insertText"), ("data", text), ("isComposing", "false")],
    );
    apply_plan(dom, doc_key, node, &plan);
    fire_fields(
        dispatch,
        "input",
        &[("inputType", "insertText"), ("data", text), ("isComposing", "false")],
    );
    true
}

/// `document.execCommand`: the one command this engine serves is `insertText`,
/// which replaces the `contenteditable` selection. Everything else answers
/// `false` rather than doing something else under the name.
pub fn exec_command(
    dom: &SharedDom,
    doc_key: usize,
    node: NodeId,
    command: &str,
    value: &str,
    dispatch: &mut dyn FnMut(&str, &[(&str, &str)]),
) -> bool {
    if !command.trim().eq_ignore_ascii_case("insertText") {
        return false;
    }
    let plan = {
        let d = dom.borrow();
        let Some(root) = editable_root(&d, node) else {
            return false;
        };
        let selection = selection_in(&d, doc_key, root);
        KeyPlan::EditableEdit {
            input_type: "insertText",
            data: value.to_string(),
            start: selection.map(|(anchor, _)| anchor),
            end: selection.map(|(_, focus)| focus),
        }
    };
    fire_fields(
        dispatch,
        "beforeinput",
        &[("inputType", "insertText"), ("data", value), ("isComposing", "false")],
    );
    apply_plan(dom, doc_key, node, &plan);
    fire_fields(
        dispatch,
        "input",
        &[("inputType", "insertText"), ("data", value), ("isComposing", "false")],
    );
    true
}
