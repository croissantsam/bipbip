//! Form submission: what a `<form>` sends, and where.
//!
//! A form is encoded as `application/x-www-form-urlencoded` — every successful
//! control, in document order, `name=value` — and turned into one request. That
//! request is a *navigation request*, like `location.assign`: it is recorded on
//! the page and the embedder (the browser, which owns loading) fetches it, so a
//! form inside an isolated frame keeps its frame and its process.
//!
//! A `post` form sends the same encoding as its body, with
//! `Content-Type: application/x-www-form-urlencoded`; a `get` form puts it in the
//! query instead.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_dom::{Document, NodeId};

use crate::context::{resolve_against, NavigationRequest, WebState};

/// Encode `form` and resolve where it goes. `None` when `node` is not a form.
///
/// `submitter` is the button that was pressed, if any: a submit button only
/// contributes its name and value when it is the one that submitted.
pub fn plan(
    dom: &Rc<RefCell<Document>>,
    form: NodeId,
    page_url: &str,
    submitter: Option<NodeId>,
) -> Option<NavigationRequest> {
    let d = dom.borrow();
    if d.node(form).tag() != Some("form") {
        return None;
    }
    let action = d
        .node(form)
        .attributes()
        .get("action")
        .unwrap_or("")
        .to_string();
    let method = d
        .node(form)
        .attributes()
        .get("method")
        .unwrap_or("")
        .to_ascii_lowercase();

    let mut pairs: Vec<String> = Vec::new();
    for id in d.descendants(form) {
        if let Some((name, value)) = control(&d, id, submitter) {
            pairs.push(format!("{}={}", encode(&name), encode(&value)));
        }
    }
    let query = pairs.join("&");
    let target = if action.trim().is_empty() {
        page_url.to_string()
    } else {
        resolve_against(page_url, action.trim())
    };
    if method == "post" {
        // The body *is* the query string; the action keeps its own query.
        return Some(NavigationRequest::post(target, query));
    }
    // A GET form replaces the action's query with the encoded controls, and
    // drops any fragment.
    let without_fragment = match target.find('#') {
        Some(i) => &target[..i],
        None => &target[..],
    };
    let path = match without_fragment.find('?') {
        Some(i) => &without_fragment[..i],
        None => without_fragment,
    };
    let url = if query.is_empty() {
        path.to_string()
    } else {
        format!("{path}?{query}")
    };
    Some(NavigationRequest::get(url))
}

/// Record `form`'s submission on the page: the embedder loads it.
pub fn submit(dom: &Rc<RefCell<Document>>, state: &WebState, form: NodeId) {
    submit_from(dom, state, form, None)
}

/// Submit `form` as if `submitter` (a control of the form) had been pressed.
pub fn submit_from(
    dom: &Rc<RefCell<Document>>,
    state: &WebState,
    form: NodeId,
    submitter: Option<NodeId>,
) {
    let page_url = state.page_url.borrow().clone();
    if let Some(nav) = plan(dom, form, &page_url, submitter) {
        *state.pending_navigation.borrow_mut() = Some(nav);
    }
}

/// A successful control's `(name, value)`, or `None` when it contributes
/// nothing to the submission.
fn control(d: &Document, id: NodeId, submitter: Option<NodeId>) -> Option<(String, String)> {
    let node = d.node(id);
    let tag = node.tag()?;
    let attr = |name: &str| node.attributes().get(name).map(|s| s.to_string());
    // Nameless and disabled controls never send anything.
    let name = attr("name")?;
    if name.is_empty() || attr("disabled").is_some() {
        return None;
    }
    match tag {
        "input" => {
            let ty = attr("type")
                .unwrap_or_else(|| "text".to_string())
                .to_ascii_lowercase();
            match ty.as_str() {
                // Only the pressed submit button is a successful control; the
                // others contribute nothing.
                "submit" => {
                    if submitter != Some(id) {
                        return None;
                    }
                }
                "button" | "reset" | "image" | "file" => return None,
                "checkbox" | "radio" => {
                    if attr("checked").is_none() {
                        return None;
                    }
                    // An unnamed checkbox value defaults to "on".
                    return Some((name, attr("value").unwrap_or_else(|| "on".to_string())));
                }
                _ => {}
            }
            Some((name, attr("value").unwrap_or_default()))
        }
        "textarea" => {
            // A textarea's value is its text content, the same string `.value`
            // reads. The `value` attribute is only its initial value, so a
            // script or an edit that replaced the text must win here too.
            Some((name, swiftforge_editing::control_value(d, id)))
        }
        "select" => {
            let options: Vec<NodeId> = d
                .descendants(id)
                .into_iter()
                .filter(|&c| d.node(c).tag() == Some("option"))
                .collect();
            let chosen = options
                .iter()
                .find(|&&c| d.node(c).attributes().get("selected").is_some())
                .or_else(|| options.first())?;
            let value = d
                .node(*chosen)
                .attributes()
                .get("value")
                .map(|s| s.to_string())
                .unwrap_or_else(|| d.text_content(*chosen).trim().to_string());
            Some((name, value))
        }
        _ => None,
    }
}

/// `application/x-www-form-urlencoded`: unreserved bytes stand, a space is `+`,
/// everything else is `%XX`.
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}
