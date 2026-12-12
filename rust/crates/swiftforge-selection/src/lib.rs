//! `Range` and `Selection` over the document.
//!
//! Both are plain JS objects over the DOM the page already has: a `Range` is a
//! pair of boundary points (a node and an offset) and its text is the document's
//! text between them. There is no layout here, so `getBoundingClientRect` and
//! `getClientRects` are absent rather than guessed — printing a rectangle would
//! repeat the mistake the observers' host snapshot removed. `Selection` is the
//! document's selection, not a caret the host draws: nothing edits the document
//! behind it (`contenteditable` stays unimplemented), so a selection only
//! changes when a script changes it.
//!
//! Offsets are UTF-16 code units, as in a browser. A boundary that would fall
//! inside a surrogate pair clamps to the nearest character boundary: a Rust
//! `String` cannot hold a lone surrogate, so a range never yields half of a
//! character (documented in `docs/standards/js.md`).
//!
//! The family lives in its own crate (ADR 0051). It needs the documents, the
//! node wrappers and one selection object per document — the five methods of
//! [`Host`] — and it never names the host state object. The wrapper layout
//! (`__nodeId`/`__docKey`) stays with its owner: a value arrives here already
//! resolved by [`Host::node_of`], and a point goes back out through
//! [`Host::wrap_node`], so `range.startContainer === el` still holds.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use swiftforge_dom::{Document, NodeId, NodeKind};
use swiftforge_js::{Error, Function, Value};

/// A shared, mutable document, as the host registry keeps it.
pub type SharedDom = Rc<RefCell<Document>>;

/// What this crate needs from the page that owns a document.
pub trait Host {
    /// The document a doc key names (0 is the main document).
    fn document(&self, doc_key: usize) -> SharedDom;
    /// The JS wrapper for a node, shared with the DOM bindings so a range's
    /// boundary points compare equal to the nodes a page holds.
    fn wrap_node(&self, doc_key: usize, node: NodeId) -> Value;
    /// A wrapped node's document key and id; `None` for any other value.
    fn node_of(&self, value: &Value) -> Option<(usize, NodeId)>;
    /// The document's selection object, if one was built already.
    fn selection(&self, doc_key: usize) -> Option<Value>;
    /// Keep the document's selection object, so `document.getSelection()` and
    /// `window.getSelection()` answer the same value.
    fn set_selection(&self, doc_key: usize, value: Value);
    /// The engine's own selection in a `contenteditable` host, as `(anchor
    /// node, anchor offset, focus node, focus offset)`. `None` when no host
    /// holds the caret, so the selection a script set is the one that answers.
    fn editable_selection(&self, _doc_key: usize) -> Option<(NodeId, usize, NodeId, usize)> {
        None
    }
}

/// A page's host, shared by every object this crate builds for it.
pub type HostRef = Rc<dyn Host>;

/// Define a native method on an object this crate builds.
fn set_method<F>(obj: &Value, name: &str, f: F)
where
    F: Fn(&mut dyn swiftforge_js::NativeHost, Value, Vec<Value>) -> swiftforge_js::Result<Value>
        + 'static,
{
    obj.as_object().borrow_mut().set(
        name,
        Value::Function(Rc::new(Function::Native(Box::new(f)))),
    );
}

/// One boundary point: a node, and an offset into it (a child index for an
/// element or the document, a UTF-16 offset for a text node).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Point {
    doc: usize,
    node: NodeId,
    offset: usize,
}

/// A start and an end point.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Span {
    start: Point,
    end: Point,
}

/// The document's text nodes in document order, each with its absolute UTF-16
/// offset in the concatenated text.
struct TextIndex {
    /// Every node of the document in document (pre-)order, so a subtree is one
    /// contiguous slice of it.
    order: HashMap<NodeId, usize>,
    /// `(node, absolute start, UTF-16 length)` per text node, in order.
    texts: Vec<(NodeId, usize, usize)>,
    total: usize,
}

impl TextIndex {
    fn new(d: &Document) -> Self {
        let root = d.root();
        let tree: Vec<NodeId> = std::iter::once(root).chain(d.descendants(root)).collect();
        let order: HashMap<NodeId, usize> =
            tree.iter().enumerate().map(|(i, &n)| (n, i)).collect();
        let mut texts = Vec::new();
        let mut total = 0;
        for &n in &tree {
            if d.node(n).kind() == NodeKind::Text {
                let len = d.node(n).text().map(utf16_len).unwrap_or(0);
                texts.push((n, total, len));
                total += len;
            }
        }
        TextIndex {
            order,
            texts,
            total,
        }
    }

    fn text(&self, node: NodeId) -> Option<(usize, usize)> {
        self.texts
            .iter()
            .find(|(n, _, _)| *n == node)
            .map(|(_, start, len)| (*start, *len))
    }

    /// The order index just past `node`'s subtree.
    fn subtree_end(&self, d: &Document, node: NodeId) -> usize {
        self.order.get(&node).copied().unwrap_or(0) + d.descendants(node).len()
    }

    /// Absolute offset of `point`.
    ///
    /// A text point is its offset; an element or document point is the start of
    /// the child at that index, or the end of the node when the index is past
    /// the last child.
    fn abs(&self, d: &Document, point: Point) -> usize {
        let n = d.node(point.node);
        if n.kind() == NodeKind::Text {
            return match self.text(point.node) {
                Some((start, len)) => start + point.offset.min(len),
                None => 0,
            };
        }
        match n.children().get(point.offset) {
            Some(&child) => self.start_of(d, child),
            None => self.end_of(d, point.node),
        }
    }

    /// Offset of the first character inside `node`'s subtree, or of the text
    /// that follows it when the subtree has none.
    fn start_of(&self, d: &Document, node: NodeId) -> usize {
        let from = self.order.get(&node).copied().unwrap_or(0);
        let to = self.subtree_end(d, node);
        self.texts
            .iter()
            .find(|(t, _, _)| (from..=to).contains(&self.order[t]))
            .or_else(|| self.texts.iter().find(|(t, _, _)| self.order[t] > to))
            .map(|(_, start, _)| *start)
            .unwrap_or(self.total)
    }

    /// Offset just past the last character inside `node`'s subtree.
    fn end_of(&self, d: &Document, node: NodeId) -> usize {
        let from = self.order.get(&node).copied().unwrap_or(0);
        let to = self.subtree_end(d, node);
        self.texts
            .iter()
            .rev()
            .find(|(t, _, _)| (from..=to).contains(&self.order[t]))
            .map(|(_, start, len)| *start + *len)
            .unwrap_or_else(|| self.start_of(d, node))
    }
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// UTF-16 units `[from, to)` of `s`, clamped outwards to character boundaries.
fn utf16_slice(s: &str, from: usize, to: usize) -> String {
    let mut out = String::new();
    let mut pos = 0;
    for ch in s.chars() {
        let (start, end) = (pos, pos + ch.len_utf16());
        pos = end;
        if end <= from {
            continue;
        }
        if start >= to {
            break;
        }
        // A boundary inside a surrogate pair drops that character.
        if start < from || end > to {
            continue;
        }
        out.push(ch);
    }
    out
}

/// The document's text: every text node, in order, concatenated.
fn document_text(d: &Document, index: &TextIndex) -> String {
    let mut out = String::new();
    for (node, _, _) in &index.texts {
        if let Some(text) = d.node(*node).text() {
            out.push_str(text);
        }
    }
    out
}

/// The text between two points; empty when the span is reversed or spans two
/// documents.
fn text_between(host: &HostRef, span: Span) -> String {
    if span.start.doc != span.end.doc {
        return String::new();
    }
    let dom = host.document(span.start.doc);
    let d = dom.borrow();
    let index = TextIndex::new(&d);
    let (start, end) = (index.abs(&d, span.start), index.abs(&d, span.end));
    if end <= start {
        return String::new();
    }
    utf16_slice(&document_text(&d, &index), start, end)
}

/// The deepest node containing both `a` and `b`.
fn common_ancestor(d: &Document, a: NodeId, b: NodeId) -> NodeId {
    let mut chain: Vec<NodeId> = Vec::new();
    let mut cur = Some(a);
    while let Some(n) = cur {
        chain.push(n);
        cur = d.node(n).parent();
    }
    let mut cur = Some(b);
    while let Some(n) = cur {
        if chain.contains(&n) {
            return n;
        }
        cur = d.node(n).parent();
    }
    d.root()
}

/// How long a node is: child count for an element, UTF-16 length for text.
fn node_len(d: &Document, node: NodeId) -> usize {
    let n = d.node(node);
    match n.kind() {
        NodeKind::Text | NodeKind::Comment => n.text().map(utf16_len).unwrap_or(0),
        _ => n.children().len(),
    }
}

/// Read a boundary point from two JS arguments, validating the offset.
fn point_arg(
    host: &HostRef,
    node: Option<&Value>,
    offset: Option<&Value>,
) -> swiftforge_js::Result<Point> {
    let node = node.ok_or_else(|| Error::new("TypeError: a node is required"))?;
    let (doc, id) =
        host.node_of(node)
            .ok_or_else(|| Error::new("TypeError: the first argument must be a node"))?;
    let len = node_len(&host.document(doc).borrow(), id);
    let offset = match offset {
        None | Some(Value::Undefined) => 0,
        Some(Value::Number(n)) if n.is_finite() && *n >= 0.0 => *n as usize,
        Some(_) => {
            return Err(Error::new(
                "TypeError: offset must be a non-negative number",
            ))
        }
    };
    if offset > len {
        return Err(Error::new(format!(
            "IndexSizeError: offset {offset} is larger than the node's length {len}"
        )));
    }
    Ok(Point {
        doc,
        node: id,
        offset,
    })
}

/// The point just before or just after `node` inside its parent.
fn sibling_point(host: &HostRef, node: &Value, after: bool) -> swiftforge_js::Result<Point> {
    let (doc, id) =
        host.node_of(node)
            .ok_or_else(|| Error::new("TypeError: the argument must be a node"))?;
    let dom = host.document(doc);
    let d = dom.borrow();
    let parent = d
        .node(id)
        .parent()
        .ok_or_else(|| Error::new("TypeError: the node has no parent"))?;
    let index = d
        .node(parent)
        .children()
        .iter()
        .position(|&c| c == id)
        .unwrap_or(0);
    Ok(Point {
        doc,
        node: parent,
        offset: if after { index + 1 } else { index },
    })
}

/// Keep `start <= end` after a mutation, collapsing to the point that moved.
fn fix_order(host: &HostRef, span: &mut Span, moved_start: bool) {
    if span.start.doc != span.end.doc {
        return;
    }
    let dom = host.document(span.start.doc);
    let d = dom.borrow();
    let index = TextIndex::new(&d);
    if index.abs(&d, span.start) > index.abs(&d, span.end) {
        if moved_start {
            span.end = span.start;
        } else {
            span.start = span.end;
        }
    }
}

/// Write the visible properties of a span on its JS object.
fn refresh(host: &HostRef, obj: &Value, span: &Span) {
    let wrap = |p: Point| host.wrap_node(p.doc, p.node);
    let dom = host.document(span.start.doc);
    let ancestor = common_ancestor(&dom.borrow(), span.start.node, span.end.node);
    let mut o = obj.as_object().borrow_mut();
    o.set("startContainer", wrap(span.start));
    o.set("startOffset", Value::Number(span.start.offset as f64));
    o.set("endContainer", wrap(span.end));
    o.set("endOffset", Value::Number(span.end.offset as f64));
    o.set("collapsed", Value::Bool(span.start == span.end));
    o.set(
        "commonAncestorContainer",
        host.wrap_node(span.start.doc, ancestor),
    );
}

/// Add a mutating method that replaces the range's span, then refreshes the
/// object so its properties always describe the new span.
fn set_mutator<F>(obj: &Value, name: &str, host: &HostRef, state: &Rc<RefCell<Span>>, f: F)
where
    F: Fn(&HostRef, &Span, &[Value]) -> swiftforge_js::Result<Span> + 'static,
{
    let h = host.clone();
    let s = state.clone();
    let o = obj.clone();
    set_method(obj, name, move |_i, _t, args| {
        let next = f(&h, &*s.borrow(), &args)?;
        *s.borrow_mut() = next;
        refresh(&h, &o, &*s.borrow());
        Ok(Value::Undefined)
    });
}

/// Build a `Range` object over `span`.
fn range_object(host: &HostRef, doc_key: usize, span: Span) -> Value {
    let state = Rc::new(RefCell::new(span));
    let obj = Value::object();
    refresh(host, &obj, &state.borrow());

    set_mutator(&obj, "setStart", host, &state, |h, span, args| {
        let mut next = *span;
        next.start = point_arg(h, args.first(), args.get(1))?;
        fix_order(h, &mut next, true);
        Ok(next)
    });
    set_mutator(&obj, "setEnd", host, &state, |h, span, args| {
        let mut next = *span;
        next.end = point_arg(h, args.first(), args.get(1))?;
        fix_order(h, &mut next, false);
        Ok(next)
    });
    set_mutator(&obj, "setStartBefore", host, &state, |h, span, args| {
        let mut next = *span;
        next.start = sibling_point(h, args.first().unwrap_or(&Value::Undefined), false)?;
        fix_order(h, &mut next, true);
        Ok(next)
    });
    set_mutator(&obj, "setStartAfter", host, &state, |h, span, args| {
        let mut next = *span;
        next.start = sibling_point(h, args.first().unwrap_or(&Value::Undefined), true)?;
        fix_order(h, &mut next, true);
        Ok(next)
    });
    set_mutator(&obj, "setEndBefore", host, &state, |h, span, args| {
        let mut next = *span;
        next.end = sibling_point(h, args.first().unwrap_or(&Value::Undefined), false)?;
        fix_order(h, &mut next, false);
        Ok(next)
    });
    set_mutator(&obj, "setEndAfter", host, &state, |h, span, args| {
        let mut next = *span;
        next.end = sibling_point(h, args.first().unwrap_or(&Value::Undefined), true)?;
        fix_order(h, &mut next, false);
        Ok(next)
    });
    set_mutator(&obj, "selectNode", host, &state, |h, span, args| {
        let node = args.first().unwrap_or(&Value::Undefined);
        let mut next = *span;
        next.start = sibling_point(h, node, false)?;
        next.end = sibling_point(h, node, true)?;
        Ok(next)
    });
    set_mutator(&obj, "selectNodeContents", host, &state, |h, _span, args| {
        let node = args.first().unwrap_or(&Value::Undefined);
        let (doc, id) =
            h.node_of(node)
                .ok_or_else(|| Error::new("TypeError: the argument must be a node"))?;
        let len = node_len(&h.document(doc).borrow(), id);
        Ok(Span {
            start: Point {
                doc,
                node: id,
                offset: 0,
            },
            end: Point {
                doc,
                node: id,
                offset: len,
            },
        })
    });
    set_mutator(&obj, "collapse", host, &state, |_h, span, args| {
        let point = if args.is_empty() || args[0].is_truthy() {
            span.start
        } else {
            span.end
        };
        Ok(Span {
            start: point,
            end: point,
        })
    });

    {
        let h = host.clone();
        let s = state.clone();
        set_method(&obj, "cloneRange", move |_i, _t, _a| {
            Ok(range_object(&h, doc_key, *s.borrow()))
        });
    }
    set_method(&obj, "detach", |_i, _t, _a| Ok(Value::Undefined));

    {
        let h = host.clone();
        let s = state.clone();
        set_method(&obj, "toString", move |_i, _t, _a| {
            Ok(Value::string(text_between(&h, *s.borrow())))
        });
    }

    obj
}

/// Read a span back from a `Range` object's own properties.
fn span_of(host: &HostRef, value: &Value) -> Option<Span> {
    let obj = match value {
        Value::Object(o) => o,
        _ => return None,
    };
    let o = obj.borrow();
    let point = |container: &str, offset: &str| -> Option<Point> {
        let node = o.get(container)?;
        let (doc, id) = host.node_of(&node)?;
        let offset = match o.get(offset)? {
            Value::Number(n) if *n >= 0.0 => *n as usize,
            _ => return None,
        };
        Some(Point {
            doc,
            node: id,
            offset,
        })
    };
    Some(Span {
        start: point("startContainer", "startOffset")?,
        end: point("endContainer", "endOffset")?,
    })
}

/// Build the document's `Selection`.
///
/// One object is built per document ([`current_selection`]) and returned by both
/// `window.getSelection()` and `document.getSelection()`, as a browser does.
fn selection_object(host: &HostRef, doc_key: usize) -> Value {
    let state = Rc::new(RefCell::new(None::<Span>));
    let obj = Value::object();

    // What the object reports right now: the engine's selection in an editable
    // host wins while that host holds the caret; otherwise the range a script
    // set is the one that answers. The properties are accessors, so a key that
    // moves the caret is visible to `getSelection()` without a notification.
    let live: Rc<dyn Fn() -> Option<Span>> = {
        let h = host.clone();
        let s = state.clone();
        Rc::new(move || {
            if let Some((anchor, anchor_offset, focus, focus_offset)) = h.editable_selection(doc_key)
            {
                return Some(Span {
                    start: Point {
                        doc: doc_key,
                        node: anchor,
                        offset: anchor_offset,
                    },
                    end: Point {
                        doc: doc_key,
                        node: focus,
                        offset: focus_offset,
                    },
                });
            }
            *s.borrow()
        })
    };
    {
        let l = live.clone();
        accessor(&obj, "rangeCount", move |_i, _t, _a| {
            Ok(Value::Number(if l().is_some() { 1.0 } else { 0.0 }))
        });
    }
    {
        let l = live.clone();
        accessor(&obj, "isCollapsed", move |_i, _t, _a| {
            Ok(Value::Bool(l().map(|s| s.start == s.end).unwrap_or(true)))
        });
    }
    {
        let l = live.clone();
        let h = host.clone();
        accessor(&obj, "anchorNode", move |_i, _t, _a| {
            Ok(l()
                .map(|s| h.wrap_node(s.start.doc, s.start.node))
                .unwrap_or(Value::Null))
        });
    }
    {
        let l = live.clone();
        accessor(&obj, "anchorOffset", move |_i, _t, _a| {
            Ok(Value::Number(l().map(|s| s.start.offset as f64).unwrap_or(0.0)))
        });
    }
    {
        let l = live.clone();
        let h = host.clone();
        accessor(&obj, "focusNode", move |_i, _t, _a| {
            Ok(l()
                .map(|s| h.wrap_node(s.end.doc, s.end.node))
                .unwrap_or(Value::Null))
        });
    }
    {
        let l = live.clone();
        accessor(&obj, "focusOffset", move |_i, _t, _a| {
            Ok(Value::Number(l().map(|s| s.end.offset as f64).unwrap_or(0.0)))
        });
    }
    {
        let l = live.clone();
        accessor(&obj, "type", move |_i, _t, _a| {
            Ok(Value::string(match l() {
                None => "None",
                Some(span) if span.start == span.end => "Caret",
                Some(_) => "Range",
            }))
        });
    }

    {
        let s = state.clone();
        let host = host.clone();
        set_method(&obj, "addRange", move |_i, _t, args| {
            let range = args
                .first()
                .ok_or_else(|| Error::new("TypeError: addRange requires a range"))?;
            let span = span_of(&host, range)
                .ok_or_else(|| Error::new("TypeError: addRange requires a range"))?;
            // Keep the selection inside its own document rather than silently
            // moving it: both points must belong to it.
            if span.start.doc != doc_key || span.end.doc != doc_key {
                return Err(Error::new(
                    "WrongDocumentError: the range belongs to another document",
                ));
            }
            *s.borrow_mut() = Some(span);
            Ok(Value::Undefined)
        });
    }
    // `empty()` is `removeAllRanges()` under another name, as in the DOM.
    obj.as_object()
        .borrow_mut()
        .set("removeAllRanges", clear_method(&state));
    obj.as_object()
        .borrow_mut()
        .set("empty", clear_method(&state));
    {
        let s = state.clone();
        let host = host.clone();
        set_method(&obj, "removeRange", move |_i, _t, args| {
            let span = span_of(&host, args.first().unwrap_or(&Value::Undefined))
                .ok_or_else(|| Error::new("TypeError: removeRange requires a range"))?;
            if *s.borrow() != Some(span) {
                return Err(Error::new(
                    "NotFoundError: the range is not in the selection",
                ));
            }
            *s.borrow_mut() = None;
            Ok(Value::Undefined)
        });
    }
    {
        let h = host.clone();
        let s = state.clone();
        set_method(&obj, "collapse", move |_i, _t, args| {
            let point = point_arg(&h, args.first(), args.get(1))?;
            *s.borrow_mut() = Some(Span {
                start: point,
                end: point,
            });
            Ok(Value::Undefined)
        });
    }
    {
        let h = host.clone();
        let s = state.clone();
        set_method(&obj, "selectAllChildren", move |_i, _t, args| {
            let node = args
                .first()
                .ok_or_else(|| Error::new("TypeError: selectAllChildren requires a node"))?;
            let (doc, id) = h
                .node_of(node)
                .ok_or_else(|| Error::new("TypeError: selectAllChildren requires a node"))?;
            let len = node_len(&h.document(doc).borrow(), id);
            *s.borrow_mut() = Some(Span {
                start: Point {
                    doc,
                    node: id,
                    offset: 0,
                },
                end: Point {
                    doc,
                    node: id,
                    offset: len,
                },
            });
            Ok(Value::Undefined)
        });
    }
    {
        let h = host.clone();
        let l = live.clone();
        set_method(&obj, "getRangeAt", move |_i, _t, args| {
            let index = match args.first() {
                Some(Value::Number(n)) => *n as i64,
                _ => 0,
            };
            match l() {
                Some(span) if index == 0 => Ok(range_object(&h, doc_key, span)),
                _ => Err(Error::new(format!(
                    "IndexSizeError: there is no range at index {index}"
                ))),
            }
        });
    }
    {
        let h = host.clone();
        let l = live.clone();
        set_method(&obj, "toString", move |_i, _t, _a| {
            Ok(Value::string(match l() {
                Some(span) => text_between(&h, span),
                None => String::new(),
            }))
        });
    }

    obj
}

/// Define a live property: its getter runs on every read.
fn accessor<F>(obj: &Value, name: &str, f: F)
where
    F: Fn(&mut dyn swiftforge_js::NativeHost, Value, Vec<Value>) -> swiftforge_js::Result<Value>
        + 'static,
{
    obj.as_object()
        .borrow_mut()
        .set_accessor(name, Value::Function(Rc::new(Function::Native(Box::new(f)))));
}

/// Drop the selection's range: `removeAllRanges()`/`empty()`.
fn clear_method(state: &Rc<RefCell<Option<Span>>>) -> Value {
    let s = state.clone();
    Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
        *s.borrow_mut() = None;
        Ok(Value::Undefined)
    }))))
}

/// A document's `Selection`, built on first use and kept by the host, so
/// `document.getSelection()` and `window.getSelection()` return one object per
/// document — a frame keeps its own, as in a browser.
pub fn current_selection(host: &HostRef, doc_key: usize) -> Value {
    if let Some(existing) = host.selection(doc_key) {
        return existing;
    }
    let built = selection_object(host, doc_key);
    host.set_selection(doc_key, built.clone());
    built
}

/// `document.createRange()`: a collapsed range at the document's start.
pub fn create_range(host: &HostRef, doc_key: usize) -> Value {
    let root = host.document(doc_key).borrow().root();
    let point = Point {
        doc: doc_key,
        node: root,
        offset: 0,
    };
    range_object(
        host,
        doc_key,
        Span {
            start: point,
            end: point,
        },
    )
}
