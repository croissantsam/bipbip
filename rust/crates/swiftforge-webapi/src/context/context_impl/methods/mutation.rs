//! The mutating half of `call_method`: a call that changes an attribute or a
//! child list, and the `MutationRecord` it must describe.
//!
//! A record describes the state as it was *before* the mutation, so everything
//! it needs is snapshotted first. Names the host table does not answer fall
//! through to the interpreter, so the node's JS members win: `hasOwnProperty`
//! comes from `Object.prototype`, and a custom element's class method comes from
//! its prototype.

use super::super::super::*;

/// Run the call and, when it mutated the DOM, queue the record that describes
/// the change. `None` means the host table did not answer the name.
pub(super) fn call_and_describe(
    ctx: &WebContext,
    this: &Value,
    node: NodeId,
    doc_key: usize,
    method: &str,
    args: Vec<Value>,
) -> Option<swiftforge_js::Result<Value>> {
    let change = Change::snapshot(ctx, this, doc_key, node, method, &args);
    let result = ctx.dom_handle.call(doc_key, node, method, args.clone());
    if matches!(&result, Some(Err(e)) if e.missing_member) {
        return None;
    }
    if change.mutating && change.changed {
        let rec = change.record(&args);
        swiftforge_js::notify_mutation(ctx.state.page_id as usize, rec);
    }
    result
}

/// The call being made, and the pre-mutation state its record must describe.
struct Change<'a> {
    ctx: &'a WebContext,
    this: &'a Value,
    doc_key: usize,
    node: NodeId,
    method: &'a str,
    is_attr: bool,
    is_child: bool,
    mutating: bool,
    changed: bool,
    old_value: Value,
    parent_before: Option<NodeId>,
    kids_before: Vec<NodeId>,
}

impl<'a> Change<'a> {
    fn snapshot(
        ctx: &'a WebContext,
        this: &'a Value,
        doc_key: usize,
        node: NodeId,
        method: &'a str,
        args: &[Value],
    ) -> Self {
        let is_attr = matches!(
            method,
            "setAttribute" | "removeAttribute" | "setAttributeNS" | "removeAttributeNS"
        );
        let is_child = matches!(
            method,
            "appendChild"
                | "removeChild"
                | "insertBefore"
                | "replaceChild"
                | "remove"
                | "append"
                | "prepend"
                | "replaceChildren"
                | "replaceWith"
        );
        // A child-list call may have inserted a custom element that no
        // `createElement` upgraded (Lit's renders build their children this
        // way). The host settles them once the current microtask queue drains.
        if is_child {
            ctx.state.upgrade_pending.set(true);
        }
        let (parent_before, kids_before) = before_state(ctx, doc_key, node, is_child);
        let old_value = if is_attr {
            current_attribute_value(ctx, doc_key, node, method, args)
        } else {
            Value::Null
        };
        let changed = changed_by(method, args, is_attr, &old_value);
        Change {
            ctx,
            this,
            doc_key,
            node,
            method,
            is_attr,
            is_child,
            mutating: is_attr || is_child,
            changed,
            old_value,
            parent_before,
            kids_before,
        }
    }

    /// The `MutationRecord` for the change the call made.
    fn record(&self, args: &[Value]) -> Value {
        let rec = Value::object();
        let record_node = self.record_target();
        rec.as_object()
            .borrow_mut()
            .set("type", Value::string(if self.is_attr { "attributes" } else { "childList" }));
        rec.as_object().borrow_mut().set(
            "target",
            wrap_node_keyed(&self.ctx.dom_handle.doc(self.doc_key), self.doc_key, record_node),
        );
        if self.is_attr {
            self.attribute_record(&rec, args);
        } else {
            self.child_list_record(&rec, args);
        }
        // Ancestors of the record target, used for `subtree` matching.
        let mut anc: Vec<Value> = Vec::new();
        {
            let dom = self.ctx.dom_handle.doc(self.doc_key);
            let d = dom.borrow();
            let mut cur = d.node(record_node).parent();
            while let Some(p) = cur {
                anc.push(Value::Number(p.0 as f64));
                cur = d.node(p).parent();
            }
        }
        rec.as_object()
            .borrow_mut()
            .set("ancestors", Value::array(anc));
        rec
    }

    /// `remove`/`replaceWith` mutate the *parent*, so the record's target is the
    /// parent, not the removed node itself.
    fn record_target(&self) -> NodeId {
        if matches!(self.method, "remove" | "replaceWith") {
            self.parent_before.unwrap_or(self.node)
        } else {
            self.node
        }
    }

    fn attribute_record(&self, rec: &Value, args: &[Value]) {
        let m = rec.as_object();
        m.borrow_mut().set(
            "attributeName",
            Value::string(attribute_name_of(self.method, args)),
        );
        m.borrow_mut().set(
            "attributeNamespace",
            if matches!(self.method, "setAttributeNS" | "removeAttributeNS") {
                args.first().cloned().unwrap_or(Value::Null)
            } else {
                Value::Null
            },
        );
        m.borrow_mut().set("oldValue", self.old_value.clone());
        m.borrow_mut()
            .set("addedNodes", Value::array(Vec::new()));
        m.borrow_mut()
            .set("removedNodes", Value::array(Vec::new()));
    }

    fn child_list_record(&self, rec: &Value, args: &[Value]) {
        let m = rec.as_object();
        m.borrow_mut().set("attributeName", Value::Null);
        m.borrow_mut().set("attributeNamespace", Value::Null);
        // `oldValue`/`characterDataOldValue` only apply to characterData.
        m.borrow_mut().set("oldValue", Value::Null);

        let (added, mut removed) = child_changes(self.method, args, self.this);
        if self.method == "replaceChildren" {
            removed = self
                .kids_before
                .iter()
                .map(|k| wrap_node_keyed(&self.ctx.dom_handle.doc(self.doc_key), self.doc_key, *k))
                .collect();
        }
        m.borrow_mut()
            .set("addedNodes", Value::array(added.clone()));
        m.borrow_mut()
            .set("removedNodes", Value::array(removed.clone()));

        let (prev, next) = self.siblings(&added, &removed);
        m.borrow_mut().set(
            "previousSibling",
            prev.map(|k| wrap_node_keyed(&self.ctx.dom_handle.doc(self.doc_key), self.doc_key, k))
                .unwrap_or(Value::Null),
        );
        m.borrow_mut().set(
            "nextSibling",
            next.map(|k| wrap_node_keyed(&self.ctx.dom_handle.doc(self.doc_key), self.doc_key, k))
                .unwrap_or(Value::Null),
        );
    }

    /// Siblings are relative to the first inserted node, or — if nothing was
    /// inserted — the first removed node. Insertions are described from the
    /// post-mutation child list, removals from the pre-mutation one.
    fn siblings(
        &self,
        added: &[Value],
        removed: &[Value],
    ) -> (Option<NodeId>, Option<NodeId>) {
        let probe = added.first().or_else(|| removed.first()).cloned();
        let probe_id = probe.as_ref().and_then(|v| match v {
            Value::Object(o) => o.borrow().get("__nodeId").map(|n| n.to_number() as u32),
            _ => None,
        });
        let record_node = self.record_target();
        let siblings = if added.is_empty() {
            self.kids_before.clone()
        } else {
            let dom = self.ctx.dom_handle.doc(self.doc_key);
            let d = dom.borrow();
            d.node(record_node).children().to_vec()
        };
        match probe_id.and_then(|id| siblings.iter().position(|k| k.0 == id)) {
            Some(p) => (
                if p > 0 { Some(siblings[p - 1]) } else { None },
                if p + 1 < siblings.len() {
                    Some(siblings[p + 1])
                } else {
                    None
                },
            ),
            None => (None, None),
        }
    }
}

/// The parent and the child list as they were before a child-list call.
fn before_state(
    ctx: &WebContext,
    doc_key: usize,
    node: NodeId,
    is_child: bool,
) -> (Option<NodeId>, Vec<NodeId>) {
    let dom = ctx.dom_handle.doc(doc_key);
    let d = dom.borrow();
    (
        d.node(node).parent(),
        if is_child {
            d.node(node).children().to_vec()
        } else {
            Vec::new()
        },
    )
}

fn current_attribute_value(
    ctx: &WebContext,
    doc_key: usize,
    node: NodeId,
    method: &str,
    args: &[Value],
) -> Value {
    let attr_name = attribute_name_of(method, args);
    let dom = ctx.dom_handle.doc(doc_key);
    let d = dom.borrow();
    d.node(node)
        .attributes()
        .get(&attr_name)
        .map(|s| Value::string(s.to_string()))
        .unwrap_or(Value::Null)
}

/// A record is only queued when the DOM actually changes.
fn changed_by(method: &str, args: &[Value], is_attr: bool, old_value: &Value) -> bool {
    if !is_attr {
        return true;
    }
    if matches!(method, "removeAttribute" | "removeAttributeNS") {
        return !matches!(old_value, Value::Null);
    }
    let new_value = args
        .get(attribute_value_index(method))
        .cloned()
        .unwrap_or(Value::Undefined);
    match old_value {
        Value::Null => true,
        old => old.to_string() != new_value.to_string(),
    }
}
