//! Service worker registrations, keyed by origin: one worker per origin.
//!
//! A registration is a script URL and a scope. The browser process decides
//! whether a request is inside a scope, because the renderer has no network and
//! must never be the one that says "this response is served offline".
//!
//! The scope check is a path check at a segment boundary: `/app` covers
//! `/app/x` and `/app` but not `/application/x`, and a prefix check alone would
//! hand a worker requests it does not control.

use std::collections::BTreeMap;

use url::Url;

use crate::Origin;

/// Where a registration is in its lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerState {
    /// The script was registered and its install has not finished.
    Installing,
    /// The install ran; the worker waits for the old one to leave.
    Installed,
    /// The activate step is running.
    Activating,
    /// The worker controls its scope.
    Activated,
    /// The browser threw the registration away.
    Redundant,
}

/// One registration. Fields are read-only to callers; the registry owns the
/// state machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registration {
    /// The worker script, absolute and same-origin with the registering page.
    pub script_url: String,
    /// The scope URL: requests whose path is inside it go to this worker.
    pub scope: String,
    state: WorkerState,
}

impl Registration {
    /// The lifecycle state.
    pub fn state(&self) -> WorkerState {
        self.state
    }
}

/// Why a registration was refused. The page sees a `SecurityError` or a
/// `TypeError`, depending on which one it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegisterError {
    /// `file:` and `data:` pages cannot register a worker.
    OpaqueOrigin,
    /// The script is on another origin than the page.
    ScriptNotSameOrigin { script: String },
    /// The scope is on another origin than the page.
    ScopeNotSameOrigin { scope: String },
    /// The scope is not inside the script's directory, so the worker could
    /// never answer for it (the spec's `TypeError`).
    ScopeOutsideScriptDirectory { scope: String, script: String },
}

impl std::fmt::Display for RegisterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RegisterError::OpaqueOrigin => write!(f, "an opaque origin cannot register a worker"),
            RegisterError::ScriptNotSameOrigin { script } => {
                write!(f, "the worker script is cross-origin: {script}")
            }
            RegisterError::ScopeNotSameOrigin { scope } => {
                write!(f, "the scope is cross-origin: {scope}")
            }
            RegisterError::ScopeOutsideScriptDirectory { scope, script } => {
                write!(f, "{scope} is not inside the directory of {script}")
            }
        }
    }
}

impl std::error::Error for RegisterError {}

/// The registrations of one browser, keyed by origin.
#[derive(Debug, Default)]
pub struct ServiceWorkerRegistry {
    by_origin: BTreeMap<String, Registration>,
}

impl ServiceWorkerRegistry {
    /// An empty registry.
    pub fn new() -> Self {
        ServiceWorkerRegistry::default()
    }

    /// Register `script_url` for `origin`, replacing any earlier registration of
    /// that origin: one worker per origin is the phase-1 rule, and a second
    /// registration is the update of the first, not a second worker.
    ///
    /// `scope` is an absolute URL; `None` means the script's own directory.
    pub fn register(
        &mut self,
        origin: &Origin,
        script_url: &str,
        scope: Option<&str>,
    ) -> Result<&Registration, RegisterError> {
        if origin.is_opaque() {
            return Err(RegisterError::OpaqueOrigin);
        }
        let script = Url::parse(script_url).map_err(|_| RegisterError::ScriptNotSameOrigin {
            script: script_url.to_string(),
        })?;
        if !Origin::from_url(&script).is_same_origin(origin) {
            return Err(RegisterError::ScriptNotSameOrigin {
                script: script_url.to_string(),
            });
        }
        let script_dir = directory_of(script.path());
        let scope_url = match scope {
            Some(scope) => {
                let parsed = Url::parse(scope).map_err(|_| RegisterError::ScopeNotSameOrigin {
                    scope: scope.to_string(),
                })?;
                if !Origin::from_url(&parsed).is_same_origin(origin) {
                    return Err(RegisterError::ScopeNotSameOrigin {
                        scope: scope.to_string(),
                    });
                }
                parsed
            }
            None => script
                .join(script_dir)
                .unwrap_or_else(|_| script.clone()),
        };
        if !scope_url.path().starts_with(script_dir) {
            return Err(RegisterError::ScopeOutsideScriptDirectory {
                scope: scope_url.to_string(),
                script: script_url.to_string(),
            });
        }
        let registration = Registration {
            script_url: script_url.to_string(),
            scope: scope_url.to_string(),
            state: WorkerState::Installing,
        };
        self.by_origin.insert(origin.key(), registration);
        Ok(self
            .by_origin
            .get(&origin.key())
            .expect("the registration was just inserted"))
    }

    /// The origin's registration, whatever its state.
    pub fn registration(&self, origin: &Origin) -> Option<&Registration> {
        if origin.is_opaque() {
            return None;
        }
        self.by_origin.get(&origin.key())
    }

    /// Move a registration to `state`. `false` means the origin has none.
    pub fn advance(&mut self, origin: &Origin, state: WorkerState) -> bool {
        if origin.is_opaque() {
            return false;
        }
        match self.by_origin.get_mut(&origin.key()) {
            Some(registration) => {
                registration.state = state;
                true
            }
            None => false,
        }
    }

    /// Drop a registration (`registration.unregister()`). `false` means the
    /// origin had none.
    pub fn unregister(&mut self, origin: &Origin) -> bool {
        if origin.is_opaque() {
            return false;
        }
        self.by_origin.remove(&origin.key()).is_some()
    }

    /// The worker that controls `request_url`, or `None`.
    ///
    /// The answer needs three things at once: an activated registration, the
    /// same origin for the request, and a path inside the scope. Any two are
    /// not enough — a cross-origin request must never reach a worker.
    pub fn controller_for(&self, origin: &Origin, request_url: &str) -> Option<&Registration> {
        if origin.is_opaque() {
            return None;
        }
        let registration = self.by_origin.get(&origin.key())?;
        if registration.state != WorkerState::Activated {
            return None;
        }
        let request = Url::parse(request_url).ok()?;
        if !Origin::from_url(&request).is_same_origin(origin) {
            return None;
        }
        if !scope_covers(&registration.scope_path(), request.path()) {
            return None;
        }
        Some(registration)
    }
}

impl Registration {
    /// The path of the scope URL (`/app/`), which is what a request is matched
    /// against.
    pub fn scope_path(&self) -> String {
        Url::parse(&self.scope)
            .map(|u| u.path().to_string())
            .unwrap_or_else(|_| "/".to_string())
    }
}

/// Whether `scope` (a path) covers `path` (a path).
///
/// A scope that does not end in `/` covers exactly itself and its children, so
/// `/app` covers `/app/x` but never `/application/x`.
pub fn scope_covers(scope: &str, path: &str) -> bool {
    if scope.is_empty() {
        return true;
    }
    if !path.starts_with(scope) {
        return false;
    }
    if scope.ends_with('/') {
        return true;
    }
    let rest = &path[scope.len()..];
    rest.is_empty() || rest.starts_with('/')
}

/// The directory of a path: everything up to and including the last `/`.
fn directory_of(path: &str) -> &str {
    match path.rfind('/') {
        Some(i) => &path[..=i],
        None => "/",
    }
}
