//! The service worker registry a page can see, and where it lives.
//!
//! The registry is not the page's (ADR 0058, D5): the process that hosts the
//! page owns it and installs a host here. A browser passes the store it owns; a
//! renderer passes a host that asks the browser over its pipe. A page with no
//! host is refused, because nothing could answer for a scope.

use std::rc::Rc;
use std::sync::Arc;

use crate::InteractivePage;

pub use swiftforge_webapi::service_worker::{
    ServiceWorkerHost, ServiceWorkerStore, WorkerRecord,
};

/// Attach the host that owns this page's registrations.
pub fn set_host(page: &InteractivePage, host: Rc<dyn ServiceWorkerHost>) {
    swiftforge_webapi::service_worker::set_host(&page.ctx.state, host);
}

/// Attach a store directly: the shape an embedder that stands in for the
/// browser uses (tests, and a page loaded in this process).
pub fn set_store(page: &InteractivePage, store: Arc<ServiceWorkerStore>) {
    set_host(page, Rc::new(store));
}

/// Detach the host: registration is refused until one is installed.
pub fn clear_host(page: &InteractivePage) {
    swiftforge_webapi::service_worker::clear_host(&page.ctx.state);
}
