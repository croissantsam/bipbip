//! The device APIs: permissions, notifications, geolocation, the clipboard,
//! fullscreen and picture-in-picture.
//!
//! The renderer is sandboxed (ADR 0010): it cannot read a position, touch the
//! clipboard or resize the screen. Each of those is a *request* the page makes
//! and the host answers, or a record the host reads and carries out. Nothing is
//! assumed granted, and no request reaches a device on its own.
//!
//! The host that owns a document answers the facts this crate cannot know
//! through [`Host`]: the origin that asks, the document's permission state, the
//! element in fullscreen, the timer queue that makes an answer the document's
//! next task, the clock a position is stamped with, the node wrapper, the event
//! dispatch, and the media element that holds picture-in-picture.
//! `WebState` in `swiftforge-webapi` implements it (`src/device_host.rs`), so
//! the dependency edge points one way: the host calls this crate, never the
//! reverse (ADR 0071).

pub mod clipboard;
pub mod fullscreen;
pub mod geolocation;
pub mod notifications;
pub mod permissions;
pub mod picture_in_picture;

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_dom::NodeId;
use swiftforge_js::{NativeHost, Value};

pub use permissions::{
    asked, clear_host, HostPosition, PermissionDecision, PermissionHost, PermissionKind,
    PermissionRequest, Permissions, Result, resolve, resolve_host_answer, set_host, state_of,
};

/// What this crate needs from the page that owns it: the origin a call belongs
/// to, the state a prompt answer is kept in, the element in fullscreen, a way to
/// run a task later, the clock, the node wrapper, the event dispatch and the
/// element that holds picture-in-picture.
///
/// The host owns all of them (`WebState` in `swiftforge-webapi`), so this crate
/// never names `WebState`.
pub trait Host {
    /// The origin that asks, as `Origin::key` writes it. A document with no
    /// origin yet asks as `null`, which is what an opaque origin reports.
    fn origin_key(&self) -> String;

    /// The document's permission state: the host keeps it, this crate fills it.
    fn permissions(&self) -> &RefCell<Permissions>;

    /// The element in fullscreen, with the document that owns it. One at a
    /// time, as the Fullscreen API says.
    fn fullscreen(&self) -> &RefCell<Option<(usize, NodeId)>>;

    /// Run `callback` as the document's next task, the task source
    /// `setTimeout(…, 0)` uses: a prompt's answer is never delivered inside the
    /// call that asked.
    fn schedule_task(&self, callback: Value);

    /// Milliseconds since the document started, for a position's `timestamp`.
    fn elapsed_ms(&self) -> f64;

    /// Wrap `node` of the document `doc_key` names as the page object for it.
    fn wrap_node(&self, doc_key: usize, node: NodeId) -> Value;

    /// Dispatch `kind` at the root of the document `doc_key` names.
    fn fire_at_document(&self, interp: &mut dyn NativeHost, doc_key: usize, kind: &str);

    /// The element that holds picture-in-picture in this document, if any.
    fn picture_in_picture_element(&self) -> Option<NodeId>;

    /// Leave picture-in-picture on `node`: the element's own state, and its
    /// `leavepictureinpicture`.
    fn leave_picture_in_picture(&self, doc_key: usize, node: NodeId);
}

/// Install `navigator.permissions`, `navigator.geolocation`,
/// `navigator.clipboard` and `Notification`.
///
/// Called once from `install_globals`, after `navigator` exists and before it is
/// defined on the global: the objects attach to that same `navigator` value.
pub fn install<H: Host + 'static>(interp: &mut dyn NativeHost, page: &Rc<H>, navigator: &Value) {
    geolocation::install(navigator, page);
    clipboard::install(navigator, page);
    permissions::install_permissions_api(navigator, page);
    notifications::install(interp, page);
}
