//! Who owns the registrations: the process that hosts the page.
//!
//! A page never owns a registry (ADR 0058, D5). The browser process does, so a
//! registration outlives the tab that made it, and only the privileged side
//! decides that a request is answered by a worker. A browser installs the store
//! it owns; a renderer installs a host that asks that browser over its pipe.
//!
//! A page with no host is refused, because nothing could answer for the scope.
//! That is not a missing feature: a registration nobody owns would be a lie
//! about persistence.

use std::rc::Rc;
use std::sync::Arc;

use swiftforge_origin::service_worker::{RegisterError, Registration, WorkerState};
use swiftforge_origin::Origin;

use crate::context::{WebContext, WebState};

pub use swiftforge_origin::service_worker::ServiceWorkerStore;

/// One registration as a host reports it. The registry keeps the state machine;
/// this is the part a page and the pipe may see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerRecord {
    pub script_url: String,
    pub scope: String,
    pub state: WorkerState,
}

impl WorkerRecord {
    /// Whether the worker controls its scope now.
    pub fn activated(&self) -> bool {
        self.state == WorkerState::Activated
    }
}

impl From<Registration> for WorkerRecord {
    fn from(registration: Registration) -> Self {
        let state = registration.state();
        WorkerRecord {
            script_url: registration.script_url,
            scope: registration.scope,
            state,
        }
    }
}

/// What a page may ask about registrations.
///
/// `Err` is a host that could not answer — a dead pipe, a browser that has no
/// registry — and it must stay distinguishable from an empty registry. A page
/// that reads `null` because the browser is gone would be told a lie about its
/// own state. For `register`, the message is already shaped as the spec's
/// `SecurityError` or `TypeError`, so every host refuses in the same words.
pub trait ServiceWorkerHost {
    /// Register `script_url` for `origin`; `scope` is absolute, `None` means the
    /// script's own directory.
    fn register(
        &self,
        origin: &Origin,
        script_url: &str,
        scope: Option<&str>,
    ) -> Result<WorkerRecord, String>;
    /// The origin's registration, whatever its state.
    fn registration(&self, origin: &Origin) -> Result<Option<WorkerRecord>, String>;
    /// The worker that controls `request_url`, when one does.
    fn controller_for(
        &self,
        origin: &Origin,
        request_url: &str,
    ) -> Result<Option<WorkerRecord>, String>;
    /// Move a registration to activated. `false` means the origin has none.
    fn activate(&self, origin: &Origin) -> Result<bool, String>;
    /// Drop a registration. `false` means the origin had none.
    fn unregister(&self, origin: &Origin) -> Result<bool, String>;
}

impl ServiceWorkerHost for Arc<ServiceWorkerStore> {
    fn register(
        &self,
        origin: &Origin,
        script_url: &str,
        scope: Option<&str>,
    ) -> Result<WorkerRecord, String> {
        self.as_ref()
            .register(origin, script_url, scope)
            .map(WorkerRecord::from)
            .map_err(|error| page_message(&error))
    }

    fn registration(&self, origin: &Origin) -> Result<Option<WorkerRecord>, String> {
        Ok(self.as_ref().registration(origin).map(WorkerRecord::from))
    }

    fn controller_for(
        &self,
        origin: &Origin,
        request_url: &str,
    ) -> Result<Option<WorkerRecord>, String> {
        Ok(self
            .as_ref()
            .controller_for(origin, request_url)
            .map(WorkerRecord::from))
    }

    fn activate(&self, origin: &Origin) -> Result<bool, String> {
        Ok(self.as_ref().advance(origin, WorkerState::Activated))
    }

    fn unregister(&self, origin: &Origin) -> Result<bool, String> {
        Ok(self.as_ref().unregister(origin))
    }
}

/// What a refused registration reads as in script: a cross-origin script or
/// scope is the spec's `SecurityError`, a scope outside the script's directory
/// its `TypeError`.
pub(crate) fn page_message(error: &RegisterError) -> String {
    match error {
        RegisterError::OpaqueOrigin
        | RegisterError::ScriptNotSameOrigin { .. }
        | RegisterError::ScopeNotSameOrigin { .. } => format!("SecurityError: {error}"),
        RegisterError::ScopeOutsideScriptDirectory { .. } => format!("TypeError: {error}"),
    }
}

/// The host this page was given, if any.
pub(crate) fn installed(state: &Rc<WebState>) -> Option<Rc<dyn ServiceWorkerHost>> {
    state.service_workers.borrow().clone()
}

/// Install the host that owns this page's registrations.
pub fn set_host(state: &Rc<WebState>, host: Rc<dyn ServiceWorkerHost>) {
    *state.service_workers.borrow_mut() = Some(host);
}

/// Detach the host: registrations are refused again, as with none installed.
pub fn clear_host(state: &Rc<WebState>) {
    *state.service_workers.borrow_mut() = None;
}

impl WebContext {
    /// Give this page the registry its browser owns, as a host.
    pub fn set_service_worker_host(&self, host: Rc<dyn ServiceWorkerHost>) {
        set_host(&self.state, host);
    }

    /// Give this page the store its browser owns (the in-process shape, where
    /// the embedder stands in for the browser).
    pub fn set_service_worker_store(&self, store: Arc<ServiceWorkerStore>) {
        set_host(&self.state, Rc::new(store));
    }

    /// Detach the registry: registration is refused until a host is installed.
    pub fn clear_service_worker_host(&self) {
        clear_host(&self.state);
    }
}
