//! The host side of a page's permission prompts.
//!
//! A page asks through `navigator.geolocation`, `navigator.clipboard` or
//! `new Notification`; the engine turns each ask into a [`PermissionRequest`]
//! and hands it to the handler this module installs. The handler answers at once
//! (`Some`) or later, through [`resolve_permission`] — the shape a shell needs,
//! because a user takes time to answer.
//!
//! A page with no handler keeps its requests waiting. That is deliberate: a
//! prompt nobody shows is not a grant, and no request here reaches a device.

use std::rc::Rc;

use crate::InteractivePage;
pub use swiftforge_webapi::permissions::{
    HostPosition, PermissionDecision, PermissionHost, PermissionKind, PermissionRequest,
};

/// The handler a shell installs: answer now, or `None` to answer later.
pub type Handler = Box<dyn Fn(&PermissionRequest) -> Option<PermissionDecision>>;

/// A [`PermissionHost`] that forwards every prompt to a closure.
struct HandlerHost {
    handler: Handler,
}

impl PermissionHost for HandlerHost {
    fn ask(&self, request: &PermissionRequest) -> Option<PermissionDecision> {
        (self.handler)(request)
    }
}

/// Attach the handler that answers this page's prompts.
pub fn set_permission_handler(page: &InteractivePage, handler: Handler) {
    set_host(page, Rc::new(HandlerHost { handler }));
}

/// Attach a host that also receives granted notifications.
pub fn set_host(page: &InteractivePage, host: Rc<dyn PermissionHost>) {
    swiftforge_webapi::permissions::set_host(&page.ctx.state, host);
}

/// Detach the host: new requests stay pending, as with none attached.
pub fn clear_host(page: &InteractivePage) {
    swiftforge_webapi::permissions::clear_host(&page.ctx.state);
}

/// Answer the prompt `id` with `decision`.
///
/// `false` when no request with that id is waiting: an id answered twice, or one
/// that belongs to another page, settles nothing.
pub fn resolve_permission(
    page: &InteractivePage,
    id: u64,
    decision: PermissionDecision,
) -> bool {
    swiftforge_webapi::permissions::resolve(&page.ctx.state, id, decision)
}

/// Answer `id` with what crosses the C ABI: a bool, and one string that carries
/// the text of a clipboard read or `latitude,longitude,accuracy`.
pub fn resolve_host_answer(
    page: &InteractivePage,
    id: u64,
    granted: bool,
    payload: Option<&str>,
) -> bool {
    swiftforge_webapi::permissions::resolve_host_answer(&page.ctx.state, id, granted, payload)
}

/// Every prompt this page raised, in order.
pub fn requested(page: &InteractivePage) -> Vec<PermissionRequest> {
    swiftforge_webapi::permissions::asked(&page.ctx.state)
}

/// The state of one permission for this document's origin: `granted`, `denied`
/// or `prompt`.
pub fn state_of(page: &InteractivePage, kind: PermissionKind) -> &'static str {
    swiftforge_webapi::permissions::state_of(&page.ctx.state, kind)
}
