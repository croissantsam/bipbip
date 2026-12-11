//! Text editing: a text control's own selection, a `contenteditable` caret,
//! and the order an edit makes — `beforeinput`, then the mutation, then `input`.
//!
//! The model is the page's, not the host's: a text control's selection is a
//! pair of UTF-16 offsets, and a `contenteditable` caret is a text node plus an
//! offset. Both are per thread, like the `:focus` chain (every page runs on the
//! thread that made it), keyed by document and node.
//!
//! No document borrow lives across a dispatch: a listener reads the DOM, so an
//! edit is planned against the old document, `beforeinput` fires, the plan is
//! applied, and `input` fires. An edit inserts or deletes text through the DOM
//! the page already sees, so the next frame paints it with no second document.
//!
//! What is absent is written here rather than guessed: there is no IME, no
//! composition, no spellcheck, no `contenteditable` range selection, and
//! `execCommand` supports `insertText` only.

use std::cell::RefCell;
use std::collections::HashMap;

use swiftforge_dom::{Document, NodeId, NodeKind};

use crate::dom::SharedDom;

/// A saved text-control selection: two UTF-16 offsets and which end moved.
#[derive(Clone, Copy, Debug)]
struct Selection {
    start: usize,
    end: usize,
    /// 0 = `none`, 1 = `forward`, 2 = `backward`.
    direction: u8,
}

/// A `contenteditable` caret: the text node it sits in and its UTF-16 offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caret {
    pub text: NodeId,
    pub offset: usize,
}

thread_local! {
    /// Each text control's own selection, by document and node.
    static CONTROL: RefCell<HashMap<(usize, NodeId), Selection>> = RefCell::new(HashMap::new());
    /// Each `contenteditable` host's caret, by document and host node.
    static CARETS: RefCell<HashMap<(usize, NodeId), Caret>> = RefCell::new(HashMap::new());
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

/// Place a `contenteditable` caret at a text node and offset.
pub fn place_caret(doc_key: usize, root: NodeId, text: NodeId, offset: usize) {
    CARETS.with(|slot| {
        slot.borrow_mut()
            .insert((doc_key, root), Caret { text, offset });
    });
}

/// Forget a `contenteditable` caret (a fresh document or host).
pub fn clear_caret(doc_key: usize, root: NodeId) {
    CARETS.with(|slot| {
        slot.borrow_mut().remove(&(doc_key, root));
    });
}

/// The caret an edit reads: the saved one while its text node still belongs to
/// the host, else the end of the host's last text node.
pub fn caret_in(d: &Document, doc_key: usize, root: NodeId) -> Option<Caret> {
    let saved = CARETS.with(|slot| slot.borrow().get(&(doc_key, root)).copied());
    if let Some(caret) = saved {
        if (caret.text.0 as usize) < d.node_count()
            && d.node(caret.text).kind() == NodeKind::Text
        {
            let len = utf16_len(d.node(caret.text).text().unwrap_or(""));
            return Some(Caret {
                offset: caret.offset.min(len),
                ..caret
            });
        }
    }
    let texts: Vec<NodeId> = d
        .descendants(root)
        .into_iter()
        .filter(|&id| d.node(id).kind() == NodeKind::Text)
        .collect();
    texts.last().map(|&text| Caret {
        text,
        offset: utf16_len(d.node(text).text().unwrap_or("")),
    })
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
    /// Replace a text node's range inside a `contenteditable` host. `text` is
    /// `None` when an empty host has no text node yet.
    EditableEdit {
        input_type: &'static str,
        data: String,
        text: Option<NodeId>,
        from: usize,
        to: usize,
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
                (start - 1, start, "deleteContentBackward")
            } else {
                if end >= len {
                    return Some(KeyPlan::Consumed);
                }
                (end, end + 1, "deleteContentForward")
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
            to: if start != end { start } else { start.saturating_sub(1) },
        },
        "ArrowRight" => KeyPlan::ControlCaret {
            to: if start != end { end } else { (start + 1).min(len) },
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
    Some(match key {
        "Backspace" | "Delete" => {
            let Some(caret) = caret_in(d, doc_key, root) else {
                return Some(KeyPlan::Consumed);
            };
            let (from, to, input_type) = if key == "Backspace" {
                if caret.offset == 0 {
                    return Some(KeyPlan::Consumed);
                }
                (caret.offset - 1, caret.offset, "deleteContentBackward")
            } else {
                (caret.offset, caret.offset + 1, "deleteContentForward")
            };
            KeyPlan::EditableEdit {
                input_type,
                data: String::new(),
                text: Some(caret.text),
                from,
                to,
            }
        }
        key if printable(key) => {
            let caret = caret_in(d, doc_key, root);
            KeyPlan::EditableEdit {
                input_type: "insertText",
                data: key.to_string(),
                text: caret.map(|c| c.text),
                from: caret.map(|c| c.offset).unwrap_or(0),
                to: caret.map(|c| c.offset).unwrap_or(0),
            }
        }
        _ => return None,
    })
}

/// Apply a planned edit and leave the caret after the change.
fn apply_plan(dom: &SharedDom, doc_key: usize, node: NodeId, plan: &KeyPlan) {
    let mut d = dom.borrow_mut();
    match plan {
        KeyPlan::ControlEdit {
            data, from, to, ..
        } => {
            let value = control_value(&d, node);
            let next = splice(&value, *from, *to, data);
            set_control_value(&mut d, node, &next);
            let caret = from + utf16_len(data);
            set_caret(doc_key, node, caret, utf16_len(&next));
        }
        KeyPlan::ControlCaret { to } => {
            let len = utf16_len(&control_value(&d, node));
            set_caret(doc_key, node, *to, len);
        }
        KeyPlan::EditableEdit {
            data, text, from, ..
        } => {
            let text = match text {
                Some(text) => *text,
                None => {
                    let created = d.create_text("");
                    d.append(node, created);
                    created
                }
            };
            let current = d.node(text).text().unwrap_or("").to_string();
            let next = splice(&current, *from, *from, data);
            d.node_mut(text).set_text(next);
            place_caret(doc_key, node, text, from + utf16_len(data));
        }
        KeyPlan::Consumed => {}
    }
}

fn fire(
    dispatch: &mut dyn FnMut(&str, &[(&str, &str)]),
    event: &str,
    input_type: &str,
    data: &str,
) {
    dispatch(event, &[("inputType", input_type), ("data", data)]);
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
        fire(dispatch, "beforeinput", input_type, data);
    }
    apply_plan(dom, doc_key, node, &plan);
    if let Some((input_type, data)) = plan.edit_event() {
        fire(dispatch, "input", input_type, data);
    }
    true
}

/// `document.execCommand`: the one command this engine serves is `insertText`,
/// which inserts at a `contenteditable` caret. Everything else answers `false`
/// rather than doing something else under the name.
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
        let caret = caret_in(&d, doc_key, root);
        KeyPlan::EditableEdit {
            input_type: "insertText",
            data: value.to_string(),
            text: caret.map(|c| c.text),
            from: caret.map(|c| c.offset).unwrap_or(0),
            to: caret.map(|c| c.offset).unwrap_or(0),
        }
    };
    fire(dispatch, "beforeinput", "insertText", value);
    apply_plan(dom, doc_key, node, &plan);
    fire(dispatch, "input", "insertText", value);
    true
}
