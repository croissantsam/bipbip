//! The policy around a page's `fetch`: CORS, the preflight, the headers a
//! script may set, the method and body of an init object, and the history state
//! `pushState` stores. Split out of `context/install.rs` for the 1000-line limit
//! (`AGENTS.md` rule 6); the code is unchanged.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_js::{Function, Interpreter, Object, Value};

use crate::context::{WebContext, WebState};
use super::super::{resolve_against, set_document_url};

/// Whether a `fetch` response may be read: same-origin always, cross-origin only
/// when the response carries `Access-Control-Allow-Origin` matching the
/// document's origin (or `*`).
///
/// Deliberate subset (ADR 0010, phase 5): there is no `mode`/`credentials`
/// distinction yet (the engine always includes cookies, partitioned per site),
/// so `*` is accepted as well as an exact echo. A non-simple cross-origin
/// request is preflighted first (see `preflight_refusal`).
pub(crate) fn cors_allows(
    doc_origin: Option<&swiftforge_origin::Origin>,
    target: &str,
    headers: &[(String, String)],
) -> bool {
    // A document with no comparable origin (mirror, file) reads anything, as
    // before.
    let Some(doc) = doc_origin else {
        return true;
    };
    // A document with an opaque origin (a `file://` fixture, a mirror) can only
    // ask for an unreadable answer anyway; it is not policed, as before.
    if doc.is_opaque() {
        return true;
    }
    let Ok(target) = swiftforge_origin::Origin::parse(target) else {
        return true;
    };
    if doc.is_same_origin(&target) {
        return true;
    }
    // The last header wins, as in a browser.
    headers
        .iter()
        .rev()
        .find(|(name, _)| name.eq_ignore_ascii_case("access-control-allow-origin"))
        .map(|(_, value)| {
            let value = value.trim();
            value == "*" || value.eq_ignore_ascii_case(&doc.serialize())
        })
        .unwrap_or(false)
}

/// The method and body `fetch(url, init)` asks for. A method the engine does not
/// know falls back to `GET` (never to something the page did not ask for), and
/// page script cannot set request headers at all.
pub(crate) fn fetch_init(
    init: Option<&Value>,
) -> (
    swiftforge_net::Method,
    Option<Vec<u8>>,
    Vec<(String, String)>,
) {
    let Some(Value::Object(obj)) = init else {
        return (swiftforge_net::Method::Get, None, Vec::new());
    };
    let b = obj.borrow();
    let method = b
        .get("method")
        .map(|v| v.to_string())
        .and_then(|name| swiftforge_net::Method::parse(&name))
        .unwrap_or(swiftforge_net::Method::Get);
    let body = match b.get("body") {
        None | Some(Value::Undefined) | Some(Value::Null) => None,
        Some(value) => Some(value.to_string().into_bytes()),
    };
    (method, body, script_headers(&b))
}

/// The headers the page asked for, minus the ones that are the engine's to set.
/// A forbidden name is dropped rather than honoured: the page cannot become the
/// source of `Origin`, `Cookie` or `Host`.
pub(crate) fn script_headers(init: &swiftforge_js::Object) -> Vec<(String, String)> {
    let Some(Value::Object(headers)) = init.get("headers") else {
        return Vec::new();
    };
    headers
        .borrow()
        .ordered()
        .into_iter()
        .filter(|(name, _)| !is_forbidden_header(name))
        .filter_map(|(name, value)| match value {
            Value::Undefined | Value::Null => None,
            other => Some((name, other.to_string())),
        })
        .collect()
}

/// A header the page may never set: the engine's identity and transport ones.
pub(crate) fn is_forbidden_header(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    if name.starts_with("proxy-") || name.starts_with("sec-") {
        return true;
    }
    matches!(
        name.as_str(),
        "accept-charset"
            | "accept-encoding"
            | "access-control-request-headers"
            | "access-control-request-method"
            | "connection"
            | "content-length"
            | "cookie"
            | "cookie2"
            | "date"
            | "host"
            | "keep-alive"
            | "origin"
            | "referer"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
            | "via"
    )
}

/// A CORS-safelisted request header: setting one never triggers a preflight.
pub(crate) fn is_safelisted_header(name: &str, value: &str) -> bool {
    let name = name.to_ascii_lowercase();
    if matches!(
        name.as_str(),
        "accept" | "accept-language" | "content-language"
    ) {
        return true;
    }
    if name != "content-type" {
        return false;
    }
    let essence = value
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    matches!(
        essence.as_str(),
        "application/x-www-form-urlencoded" | "multipart/form-data" | "text/plain"
    )
}

/// The lowercase names of the page's headers that a preflight must ask for, in a
/// stable order (sorted, deduplicated).
pub(crate) fn unsafe_request_headers(headers: &[(String, String)]) -> Vec<String> {
    let mut names: Vec<String> = headers
        .iter()
        .filter(|(name, value)| !is_safelisted_header(name, value))
        .map(|(name, _)| name.to_ascii_lowercase())
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Whether `target` is another origin than the document's. A document with no
/// comparable origin (mirror, file) is never cross-origin here: its fetches are
/// already unpoliced, as before.
pub(crate) fn is_cross_origin(doc: Option<&swiftforge_origin::Origin>, target: &str) -> bool {
    let Some(doc) = doc else { return false };
    if doc.is_opaque() {
        return false;
    }
    match swiftforge_origin::Origin::parse(target) {
        Ok(target) => !doc.is_same_origin(&target),
        Err(_) => false,
    }
}

/// Why a preflight answer does not allow `method`, if it does not.
pub(crate) fn preflight_refusal(
    resp: &swiftforge_net::Response,
    doc: Option<&swiftforge_origin::Origin>,
    method: &swiftforge_net::Method,
    requested_headers: &[String],
) -> Option<String> {
    if !(200..300).contains(&resp.status) {
        return Some(format!("status {}", resp.status));
    }
    if !cors_allows(doc, &resp.url, &resp.headers) {
        return Some("no matching Access-Control-Allow-Origin".to_string());
    }
    if !requested_headers.is_empty() {
        let allowed = resp
            .headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("access-control-allow-headers"))
            .map(|(_, value)| value.clone());
        if let Some(missing) = match allowed {
            Some(list) => {
                let list: Vec<String> = list
                    .split(',')
                    .map(|entry| entry.trim().to_ascii_lowercase())
                    .collect();
                if list.iter().any(|entry| entry == "*") {
                    None
                } else {
                    requested_headers
                        .iter()
                        .find(|name| !list.contains(name))
                        .cloned()
                }
            }
            None => requested_headers.first().cloned(),
        } {
            return Some(format!(
                "Access-Control-Allow-Headers does not allow {missing}"
            ));
        }
    }
    // A simple method needs no entry: the page may only make it safer (`GET`,
    // `HEAD`, `POST` with a form/plain body) by adding a header.
    if method.is_simple() {
        return None;
    }
    let methods = resp
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("access-control-allow-methods"))
        .map(|(_, value)| value.clone());
    match methods {
        Some(value)
            if value.split(',').any(|allowed| {
                let allowed = allowed.trim();
                allowed == "*" || allowed.eq_ignore_ascii_case(method.as_str())
            }) =>
        {
            None
        }
        Some(_) => Some(format!(
            "Access-Control-Allow-Methods does not allow {}",
            method.as_str()
        )),
        None => Some("no Access-Control-Allow-Methods".to_string()),
    }
}

/// `history.pushState(state, title, url)` / `replaceState`: move the document
/// URL without a load, remember the state object, and keep `history` honest.
///
/// Same-origin only: the new URL must resolve to the document's own origin, and
/// `replaceState` rewrites the current entry instead of adding one.
pub(crate) fn push_state(
    state: &Rc<WebState>,
    history: &Value,
    args: &[Value],
    replace: bool,
) -> Result<Value, swiftforge_js::Error> {
    let current = state.page_url.borrow().clone();
    let candidate = args
        .get(2)
        .map(|value| value.to_string())
        .unwrap_or_default();
    if !candidate.is_empty()
        && candidate != "undefined"
        && candidate != "null"
        && !current.is_empty()
    {
        let resolved = resolve_against(&current, &candidate);
        let same_origin = (resolved.starts_with("http://") || resolved.starts_with("https://"))
            && swiftforge_origin::Origin::from_page_url(&resolved)
                == swiftforge_origin::Origin::from_page_url(&current);
        if !same_origin {
            return Err(swiftforge_js::Error::new(format!(
                "SecurityError: history cannot move to another origin ({resolved})"
            )));
        }
        set_document_url(state, &resolved);
    }
    *state.history_state.borrow_mut() = args.first().cloned().unwrap_or(Value::Undefined);
    if !replace {
        state.history_len.set(state.history_len.get() + 1);
    }
    if let Value::Object(entry) = history {
        let mut entry = entry.borrow_mut();
        entry.set("length", Value::Number(state.history_len.get() as f64));
        entry.set("state", state.history_state.borrow().clone());
    }
    Ok(Value::Undefined)
}
