//! An IME composition: marked text written into the focused control or
//! `contenteditable` host, and the events around it.
//!
//! The input method owns the text until it commits. Each update replaces the
//! text the method wrote before — never appends — so a Japanese or Chinese
//! candidate list shows one word, not its whole history. The order is the
//! browser's: `compositionstart`, then `compositionupdate`, `beforeinput` and
//! `input` around each write, and `compositionend` when the method commits.
//!
//! The document is never borrowed while a listener runs: the target is read,
//! the events fire, the write happens, and the events after it fire.

use swiftforge_dom::{Document, NodeId};

use super::*;
use crate::dom::SharedDom;

/// Where a composition writes.
enum Target {
    /// A text control: a UTF-16 range of its value.
    Control,
    /// A `contenteditable` host: a range of its text nodes.
    Editable(NodeId),
}

impl Target {
    /// The range the composition replaces: the control's selection, or the
    /// host's selected range.
    fn selection(&self, d: &Document, doc_key: usize, node: NodeId) -> (usize, usize) {
        match self {
            Target::Control => {
                let value = control_value(d, node);
                let len = utf16_len(&value);
                let (start, end, _) = control_selection(doc_key, node, len);
                (start, end)
            }
            Target::Editable(root) => match selection_in(d, doc_key, *root) {
                Some((anchor, focus)) => {
                    let total = host_length(d, *root);
                    let a = absolute(d, *root, anchor).unwrap_or(total);
                    let f = absolute(d, *root, focus).unwrap_or(total);
                    (a.min(f), a.max(f))
                }
                None => (0, 0),
            },
        }
    }

    /// Replace `[from, to)` with `text`, and leave the caret after it.
    fn replace(
        &self,
        dom: &SharedDom,
        doc_key: usize,
        node: NodeId,
        from: usize,
        to: usize,
        text: &str,
    ) -> usize {
        match self {
            Target::Control => {
                let mut d = dom.borrow_mut();
                let value = control_value(&d, node);
                let next = splice(&value, from, to, text);
                set_control_value(&mut d, node, &next);
                let at = from + utf16_len(text);
                set_caret(doc_key, node, at, utf16_len(&next));
                at
            }
            Target::Editable(root) => {
                let mut d = dom.borrow_mut();
                let at = replace_range(&mut d, *root, from, to, text);
                if let Some(caret) = caret_at(&d, *root, at) {
                    place_caret(doc_key, *root, caret.text, caret.offset);
                }
                at
            }
        }
    }
}

/// Write one composition update: `text` replaces the text the input method wrote
/// before, and `commit` ends the composition.
///
/// A commit with no open composition inserts `text` as plain text, so a host
/// that has no IME still gets the characters. Answers whether the element took
/// the text.
pub fn compose(
    dom: &SharedDom,
    doc_key: usize,
    node: NodeId,
    text: &str,
    commit: bool,
    dispatch: &mut dyn FnMut(&str, &[(&str, &str)]),
) -> bool {
    let target = {
        let d = dom.borrow();
        if is_text_control(&d, node) {
            Some(Target::Control)
        } else {
            editable_root(&d, node).map(Target::Editable)
        }
    };
    let Some(target) = target else {
        return false;
    };

    let session = composing_map(|map| map.get(&(doc_key, node)).cloned());
    if session.is_none() && commit {
        // No input method began: the host produced plain text (a keystroke
        // through the input context, a dead key), so it is one `insertText`
        // edit with no composition around it.
        return insert_text(dom, doc_key, node, text, dispatch);
    }
    if session.is_none() && text.is_empty() {
        // A method that cancelled before it wrote anything: no event, no edit.
        return true;
    }

    // A composition that has not started yet reports its start, then the first
    // update; the start's `data` is empty, as in a browser.
    if session.is_none() && !text.is_empty() {
        fire_fields(dispatch, "compositionstart", &[("data", "")]);
    }

    let (start, end) = match &session {
        Some(session) => (session.start, session.end),
        None => {
            let d = dom.borrow();
            target.selection(&d, doc_key, node)
        }
    };

    let changed = session.as_ref().map(|s| s.text != text).unwrap_or(true);
    let mut next_end = end;
    if changed {
        // An empty update cancels the composition: the marked text goes too,
        // as a browser removes it.
        let input_type = if text.is_empty() {
            "deleteCompositionText"
        } else {
            "insertCompositionText"
        };
        if !text.is_empty() {
            fire_fields(dispatch, "compositionupdate", &[("data", text)]);
        }
        fire_fields(
            dispatch,
            "beforeinput",
            &[
                ("inputType", input_type),
                ("data", text),
                ("isComposing", "true"),
            ],
        );
        next_end = target.replace(dom, doc_key, node, start, end, text);
        fire_fields(
            dispatch,
            "input",
            &[
                ("inputType", input_type),
                ("data", text),
                ("isComposing", "true"),
            ],
        );
        if text.is_empty() {
            composing_map(|map| map.remove(&(doc_key, node)));
        } else {
            composing_map(|map| {
                map.insert(
                    (doc_key, node),
                    Composing {
                        start,
                        end: next_end,
                        text: text.to_string(),
                    },
                );
            });
        }
    }

    if commit {
        if session.is_none() && text.is_empty() {
            return true;
        }
        fire_fields(dispatch, "compositionend", &[("data", text)]);
        composing_map(|map| map.remove(&(doc_key, node)));
    }
    true
}
