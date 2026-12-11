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

/// The document a service worker in this process answers for `url`, when one is
/// running and controls it. The renderer answers a navigation's document query
/// with this, so a reload can come from the worker (ADR 0058, D6).
pub fn controlled_document(url: &str) -> Option<(String, Vec<u8>)> {
    swiftforge_webapi::service_worker::controlled_document(url)
}

/// The answer a running worker gives a controlled request, for the browser that
/// offered it before the network (ADR 0058, D6). `None` means the network
/// answers.
pub fn controlled_fetch(url: &str, method: &str) -> Option<Result<(u16, String, Vec<u8>), String>> {
    swiftforge_webapi::service_worker::controlled_fetch(url, method)
}

/// Attach the host that owns this page's registrations.
/// Tell the engine layer whether the browser hosts workers in processes of its
/// own, so this process starts no realm (ADR 0058, D2).
pub fn set_hosted(hosted: bool) {
    swiftforge_webapi::service_worker::set_hosted(hosted);
}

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
