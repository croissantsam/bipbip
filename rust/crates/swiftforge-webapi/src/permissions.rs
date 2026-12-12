//! Permissions: the page asks, the host answers, and the answer is remembered.
//!
//! The renderer is sandboxed (ADR 0010): it cannot open a camera, read a
//! position or touch the clipboard. A page's request therefore becomes a
//! [`PermissionRequest`] for the browser, and only the browser's answer travels
//! back. Nothing is assumed granted:
//!
//! - with no [`PermissionHost`] attached the request stays pending, exactly as a
//!   browser's unanswered prompt stays unanswered;
//! - a refusal is remembered for the document's origin, so a page cannot ask
//!   again until the origin's answers are cleared (a host drops the state when
//!   it drops the document);
//! - the answer reaches the page as the next task, never inside the call that
//!   asked, so `getCurrentPosition` and `clipboard.readText` behave like their
//!   browser versions even when the host answers at once.
//!
//! Every grant carries only what the host chose to send: a fix for
//! geolocation, the text for a clipboard read. A denied request never reaches
//! the device.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_js::{Error, Function, Interpreter, Value};

use crate::context::WebState;

/// A result the JS bridge returns.
pub type Result<T> = std::result::Result<T, Error>;

/// The capabilities a page can ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionKind {
    Geolocation,
    Notifications,
    ClipboardRead,
    ClipboardWrite,
}

impl PermissionKind {
    /// The name the host sees, and the name `navigator.permissions.query` takes.
    pub fn as_str(self) -> &'static str {
        match self {
            PermissionKind::Geolocation => "geolocation",
            PermissionKind::Notifications => "notifications",
            PermissionKind::ClipboardRead => "clipboard-read",
            PermissionKind::ClipboardWrite => "clipboard-write",
        }
    }

    /// Parse a permission name. `Some` only for a name this engine honours: an
    /// unknown name is not a capability, and `query` reports it as `prompt`.
    pub fn parse(name: &str) -> Option<PermissionKind> {
        match name {
            "geolocation" => Some(PermissionKind::Geolocation),
            "notifications" => Some(PermissionKind::Notifications),
            "clipboard-read" => Some(PermissionKind::ClipboardRead),
            "clipboard-write" => Some(PermissionKind::ClipboardWrite),
            _ => None,
        }
    }
}

/// A geographic fix the host supplies with a granted position request.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HostPosition {
    pub latitude: f64,
    pub longitude: f64,
    /// Radius of uncertainty in metres.
    pub accuracy: f64,
}

/// What the host answered a prompt with.
#[derive(Debug, Clone, PartialEq)]
pub struct PermissionDecision {
    pub granted: bool,
    /// A fix, for a granted geolocation request. `None` means the host allowed
    /// the request but has no position: the page is told POSITION_UNAVAILABLE,
    /// not that the user refused.
    pub position: Option<HostPosition>,
    /// The text of the host clipboard, for a granted read.
    pub text: Option<String>,
    /// Why the host refused, in the page's error. Empty on a grant.
    pub message: String,
}

impl PermissionDecision {
    /// Granted, with no value: a notification, a clipboard write, a fullscreen.
    pub fn allow() -> Self {
        PermissionDecision {
            granted: true,
            position: None,
            text: None,
            message: String::new(),
        }
    }

    /// Granted, with the fix the host measured.
    pub fn allow_position(position: HostPosition) -> Self {
        PermissionDecision {
            granted: true,
            position: Some(position),
            text: None,
            message: String::new(),
        }
    }

    /// Granted, carrying the text the host read.
    pub fn allow_text(text: impl Into<String>) -> Self {
        PermissionDecision {
            granted: true,
            position: None,
            text: Some(text.into()),
            message: String::new(),
        }
    }

    /// Refused, with the reason the page's error message shows.
    pub fn deny(message: impl Into<String>) -> Self {
        PermissionDecision {
            granted: false,
            position: None,
            text: None,
            message: message.into(),
        }
    }
}

/// One prompt: what the page asked for, and the id the answer goes with.
#[derive(Debug, Clone, PartialEq)]
pub struct PermissionRequest {
    pub id: u64,
    pub kind: PermissionKind,
    /// The origin that asked, as `Origin::key` writes it.
    pub origin: String,
    /// The part a prompt must show: a notification's title and body, or the
    /// text a clipboard write wants to store. Empty for the rest.
    pub detail: String,
}

/// The browser side of the prompts: the shell implements this.
pub trait PermissionHost {
    /// Answer `request` now, or return `None` to answer later.
    ///
    /// A shell that shows a prompt returns `None` and calls
    /// [`resolve`] when the user answers. A test handler answers at once.
    fn ask(&self, request: &PermissionRequest) -> Option<PermissionDecision>;

    /// A permitted notification reaches the shell exactly once, here.
    ///
    /// The default does nothing: a host that keeps no notification centre is
    /// not a failure, it just shows nothing.
    fn deliver_notification(&self, _title: &str, _body: &str) {}
}

/// What a request does with its answer, once the answer is known.
pub(crate) type Settle = Box<dyn FnOnce(&mut dyn swiftforge_js::NativeHost, &PermissionDecision) -> Result<()>>;

struct Pending {
    id: u64,
    kind: PermissionKind,
    origin: String,
    settle: Settle,
}

/// A document's permission state: its host, the answers it remembers, and the
/// prompts still waiting.
pub struct Permissions {
    host: Option<Rc<dyn PermissionHost>>,
    /// Remembered answers, one per (origin, kind). A refusal is remembered too:
    /// a page that the user said no to must not ask again on every click.
    decided: Vec<(String, PermissionKind, PermissionDecision)>,
    pending: Vec<Pending>,
    /// Every prompt this document raised, in order (tests and diagnostics).
    asked: Vec<PermissionRequest>,
    next_id: u64,
}

impl Default for Permissions {
    fn default() -> Self {
        Permissions {
            host: None,
            decided: Vec::new(),
            pending: Vec::new(),
            asked: Vec::new(),
            next_id: 0,
        }
    }
}

impl Permissions {
    /// Attach the host that answers this document's prompts.
    pub fn set_host(&mut self, host: Rc<dyn PermissionHost>) {
        self.host = Some(host);
    }

    /// Detach the host: new requests stay pending again.
    pub fn clear_host(&mut self) {
        self.host = None;
    }

    /// The host attached to this document, if any.
    pub fn host(&self) -> Option<Rc<dyn PermissionHost>> {
        self.host.clone()
    }

    /// The prompts raised so far, in order.
    pub fn asked(&self) -> &[PermissionRequest] {
        &self.asked
    }

    /// The state `navigator.permissions.query` reports for `kind`.
    pub fn state_of(&self, origin: &str, kind: PermissionKind) -> &'static str {
        match self.remembered(origin, kind) {
            Some(decision) if decision.granted => "granted",
            Some(_) => "denied",
            None => "prompt",
        }
    }

    /// The answer this origin already gave for `kind`, if any.
    fn remembered(&self, origin: &str, kind: PermissionKind) -> Option<PermissionDecision> {
        self.decided
            .iter()
            .rev()
            .find(|(o, k, _)| o == origin && *k == kind)
            .map(|(_, _, d)| d.clone())
    }
}

/// The origin a request is made for. A document with no origin yet (nothing
/// loaded) asks as `null`, which is what an opaque origin reports.
pub fn current_origin(state: &WebState) -> String {
    state
        .document_origin
        .borrow()
        .as_ref()
        .map(|o| o.key())
        .unwrap_or_else(|| "null".to_string())
}

/// Attach the host that answers this document's prompts.
pub fn set_host(state: &Rc<WebState>, host: Rc<dyn PermissionHost>) {
    state.permissions.borrow_mut().set_host(host);
}

/// Detach the host: new requests stay pending, as with none attached.
pub fn clear_host(state: &Rc<WebState>) {
    state.permissions.borrow_mut().clear_host();
}

/// The prompts this document raised, in order.
pub fn asked(state: &Rc<WebState>) -> Vec<PermissionRequest> {
    state.permissions.borrow().asked().to_vec()
}

/// The state of one permission for this document's origin.
pub fn state_of(state: &Rc<WebState>, kind: PermissionKind) -> &'static str {
    let origin = current_origin(state);
    state.permissions.borrow().state_of(&origin, kind)
}

/// Ask for `kind`, delivering the answer through `settle`.
///
/// Returns the id of the request while it waits for the host; `None` when the
/// answer was already known (the page gets it at its next task) or when the
/// host answered inside this call.
pub fn ask(
    state: &Rc<WebState>,
    kind: PermissionKind,
    detail: &str,
    settle: Settle,
) -> Option<u64> {
    let origin = current_origin(state);
    let remembered = state.permissions.borrow().remembered(&origin, kind);
    if let Some(decision) = remembered {
        // Nothing to ask: an answer this origin already gave is delivered the
        // same way a fresh one is.
        defer(state, move |it| settle(it, &decision));
        return None;
    }

    let (request, host) = {
        let mut p = state.permissions.borrow_mut();
        let id = p.next_id;
        p.next_id += 1;
        let request = PermissionRequest {
            id,
            kind,
            origin,
            detail: detail.to_string(),
        };
        p.pending.push(Pending {
            id,
            kind,
            origin: request.origin.clone(),
            settle,
        });
        p.asked.push(request.clone());
        (request, p.host())
    };

    if let Some(host) = host {
        // A host that answers at once (a test, or a remembered decision the
        // shell keeps) settles the request through the same path a later answer
        // takes, so the page sees one delivery either way.
        if let Some(decision) = host.ask(&request) {
            resolve(state, request.id, decision);
            return None;
        }
    }
    Some(request.id)
}

/// Answer a waiting request.
///
/// `false` when the id is not waiting here: an id answered twice, or one that
/// belongs to another document, settles nothing.
pub fn resolve(state: &Rc<WebState>, id: u64, decision: PermissionDecision) -> bool {
    let pending = {
        let mut p = state.permissions.borrow_mut();
        match p.pending.iter().position(|r| r.id == id) {
            Some(i) => p.pending.remove(i),
            None => return false,
        }
    };
    {
        let mut p = state.permissions.borrow_mut();
        p.decided
            .push((pending.origin.clone(), pending.kind, decision.clone()));
    }
    let settle = pending.settle;
    defer(state, move |it| settle(it, &decision));
    true
}

/// Answer a request with what crosses the C ABI: a bool and one string.
///
/// The string is the text of a clipboard read, or `latitude,longitude,accuracy`
/// for a granted position. A granted position with no parsable string leaves
/// the request granted and the page hears POSITION_UNAVAILABLE — an absent fix
/// is not a refusal, and must not be remembered as one.
pub fn resolve_host_answer(
    state: &Rc<WebState>,
    id: u64,
    granted: bool,
    payload: Option<&str>,
) -> bool {
    let kind = state
        .permissions
        .borrow()
        .pending
        .iter()
        .find(|r| r.id == id)
        .map(|r| r.kind);
    let Some(kind) = kind else {
        return false;
    };
    let decision = if !granted {
        PermissionDecision::deny("the user denied the request")
    } else {
        match kind {
            PermissionKind::ClipboardRead => {
                PermissionDecision::allow_text(payload.unwrap_or_default())
            }
            PermissionKind::Geolocation => match payload.and_then(parse_position) {
                Some(position) => PermissionDecision::allow_position(position),
                None => PermissionDecision::allow(),
            },
            _ => PermissionDecision::allow(),
        }
    };
    resolve(state, id, decision)
}

/// `latitude,longitude[,accuracy]`, the position a host sends across the ABI.
fn parse_position(text: &str) -> Option<HostPosition> {
    let mut parts = text.split(',');
    let latitude = parts.next()?.trim().parse::<f64>().ok()?;
    let longitude = parts.next()?.trim().parse::<f64>().ok()?;
    let accuracy = parts
        .next()
        .and_then(|a| a.trim().parse::<f64>().ok())
        .unwrap_or(0.0);
    if !(-90.0..=90.0).contains(&latitude) || !(-180.0..=180.0).contains(&longitude) {
        return None;
    }
    Some(HostPosition {
        latitude,
        longitude,
        accuracy,
    })
}

/// Run host work as the document's next task.
///
/// A timer with a zero delay is the engine's "next task": the event loop fires
/// it after the script that asked returns, which is where a browser delivers a
/// prompt's answer and where a promise reaction belongs. It needs the
/// interpreter, which only the loop has, so the closure is kept until then.
pub fn defer(state: &Rc<WebState>, task: impl FnOnce(&mut dyn swiftforge_js::NativeHost) -> Result<()> + 'static) {
    let slot: Rc<RefCell<Option<Box<dyn FnOnce(&mut dyn swiftforge_js::NativeHost) -> Result<()>>>>> =
        Rc::new(RefCell::new(Some(Box::new(task))));
    let callback = Value::Function(Rc::new(Function::Native(Box::new(
        move |it: &mut dyn swiftforge_js::NativeHost, _this: Value, _args: Vec<Value>| {
            if let Some(task) = slot.borrow_mut().take() {
                task(it)?;
            }
            Ok(Value::Undefined)
        },
    ))));
    state.timers.borrow_mut().schedule(0.0, None, callback);
}

/// Install `navigator.permissions`, `navigator.geolocation`,
/// `navigator.clipboard` and `Notification`.
///
/// Called once from `install_globals`, after `navigator` exists and before it is
/// defined on the global: the objects attach to that same `navigator` value.
pub fn install(interp: &mut dyn swiftforge_js::NativeHost, state: &Rc<WebState>, navigator: &Value) {
    crate::geolocation::install(navigator, state);
    crate::clipboard::install(navigator, state);
    install_permissions_api(navigator, state);
    crate::notifications::install(interp, state);
}

/// `navigator.permissions.query({name})`: the state a page can read without
/// asking, so feature detection does not raise a prompt.
fn install_permissions_api(navigator: &Value, state: &Rc<WebState>) {
    let permissions = Value::object();
    let st = state.clone();
    permissions.as_object().borrow_mut().set(
        "query",
        Value::Function(Rc::new(Function::Native(Box::new(
            move |it: &mut dyn swiftforge_js::NativeHost, _this: Value, args: Vec<Value>| {
                let name = args
                    .first()
                    .and_then(|descriptor| match descriptor {
                        Value::Object(o) => o.borrow().get("name").cloned(),
                        _ => None,
                    })
                    .map(|v| v.to_string())
                    .unwrap_or_default();
                let reported = match PermissionKind::parse(&name) {
                    Some(kind) => state_of(&st, kind),
                    // A name this engine does not implement is not a
                    // capability: report the state a browser reports for one it
                    // has never been asked about.
                    None => "prompt",
                };
                let status = Value::object();
                status
                    .as_object()
                    .borrow_mut()
                    .set("state", Value::string(reported));
                status
                    .as_object()
                    .borrow_mut()
                    .set("onchange", Value::Null);
                // A query settles as the next task, like every other promise.
                let promise = it.new_promise();
                let settle = promise.clone();
                defer(&st, move |it| it.resolve_promise(settle, status));
                Ok(Value::Promise(promise))
            },
        )))),
    );
    navigator
        .as_object()
        .borrow_mut()
        .set("permissions", permissions);
}
