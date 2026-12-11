//! The resource broker: one place where network identity is attached to
//! requests (ADR 0010, phase 2).
//!
//! The renderer never talks to the network. It asks for resources; the broker
//! decides, from the document's origin and the cookie jar it owns, which
//! `Origin`, `Referer` and `Cookie` headers a request carries and which
//! `Set-Cookie` responses are stored. Page script cannot forge any of it.
//!
//! In phase 2 the broker runs in-process and its jar lives as long as the
//! broker (`navigate` creates one per navigation). Phase 3 moves ownership to
//! the browser process, where one jar serves every renderer; the interface
//! stays the same.
//!
//! The jar and the document context sit behind `Arc<Mutex<..>>`, not
//! `Rc<RefCell<..>>`, so a broker can be handed to the subresource scheduler's
//! worker threads: four requests in flight share the one jar, and a clone
//! shares it too. A poisoned lock is recovered rather than propagated — a panic
//! in one caller must not poison the cookie jar for the rest of the navigation.

use std::sync::{Arc, Mutex, MutexGuard};

use swiftforge_origin::{
    referrer_for_policy, referrer_policy_from_headers, Origin, ReferrerPolicy, Site,
};
use url::Url;

use crate::cookies::CookieJar;
use crate::fetcher::{FetchError, FetchRequest, Fetcher, HopJar, Method, RedirectPolicy};
use crate::response::Response;

/// What a subresource is for. Mirrors `swiftforge_ipc::ResourceKind`; the
/// broker does not depend on the IPC crate, so the two stay in sync by hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceKind {
    Document,
    Style,
    Script,
    Module,
    Image,
    Font,
    Other,
}

/// Whether a request may carry and store cookies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Credentials {
    /// Send cookies and store `Set-Cookie` (same-origin and cross-origin).
    Include,
    /// Send no cookies and store none (e.g. a `no-cors` beacon).
    Omit,
    /// Cookies only for same-origin requests.
    SameOrigin,
}

/// A resource request as the engine describes it.
#[derive(Debug, Clone)]
pub struct ResourceRequest {
    pub url: String,
    pub kind: ResourceKind,
    pub credentials: Credentials,
    pub policy: RedirectPolicy,
    /// A form submission is the only thing that is not a `get`.
    pub method: Method,
    /// Encoded form body (`post` only).
    pub body: Option<Vec<u8>>,
    /// Set by a scheduler for one navigation: the transport stops the request
    /// when this flag is set, instead of running to its timeout.
    pub cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}

impl ResourceRequest {
    /// A request with credentials included, as subresources default to.
    pub fn get(url: impl Into<String>, kind: ResourceKind) -> Self {
        ResourceRequest {
            url: url.into(),
            kind,
            credentials: Credentials::Include,
            policy: RedirectPolicy::default(),
            method: Method::Get,
            body: None,
            cancel: None,
        }
    }

    /// A form submission: a `post` with an url-encoded body.
    pub fn post(url: impl Into<String>, kind: ResourceKind, body: impl Into<Vec<u8>>) -> Self {
        ResourceRequest {
            url: url.into(),
            kind,
            credentials: Credentials::Include,
            policy: RedirectPolicy::default(),
            method: Method::Post,
            body: Some(body.into()),
            cancel: None,
        }
    }

    pub fn with_credentials(mut self, credentials: Credentials) -> Self {
        self.credentials = credentials;
        self
    }

    pub fn with_policy(mut self, policy: RedirectPolicy) -> Self {
        self.policy = policy;
        self
    }
}

/// The document a broker is currently serving. Set with
/// [`FetcherBroker::set_document`]; shared by clones so a host can hand a clone
/// to the renderer and keep the original.
#[derive(Debug, Clone, Default)]
struct Context {
    origin: Option<Origin>,
    url: Option<String>,
    partition: Option<Site>,
    /// The document's `Referrer-Policy`, when it named one. `None` means the
    /// engine default (`strict-origin-when-cross-origin`).
    referrer_policy: Option<ReferrerPolicy>,
    /// Overrides the system clock for cookie expiry, for tests.
    now: Option<i64>,
}

/// A [`Fetcher`] that enforces the identity rules and owns the cookie jar.
///
/// Implementing `Fetcher` (rather than a parallel trait) means every existing
/// loader goes through the broker just by wrapping its fetcher once.
#[derive(Clone)]
pub struct FetcherBroker<F> {
    fetcher: F,
    jar: Arc<Mutex<CookieJar>>,
    context: Arc<Mutex<Context>>,
}

impl<F: Fetcher> FetcherBroker<F> {
    pub fn new(fetcher: F) -> Self {
        FetcherBroker {
            fetcher,
            jar: Arc::new(Mutex::new(CookieJar::new())),
            context: Arc::new(Mutex::new(Context::default())),
        }
    }

    /// The document context. A poisoned lock is taken anyway: see the module
    /// doc.
    fn context(&self) -> MutexGuard<'_, Context> {
        self.context
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The cookie jar, on the same terms.
    fn jar(&self) -> MutexGuard<'_, CookieJar> {
        self.jar
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Make `document_url` the document this broker serves: its origin becomes
    /// the request `Origin`, its URL the referrer source, and its site the
    /// cookie partition. Call again after a cross-origin navigation.
    pub fn set_document(&self, document_url: &str) {
        let mut ctx = self.context();
        ctx.origin = Some(Origin::from_page_url(document_url));
        ctx.url = Some(document_url.to_string());
        ctx.partition = Site::from_url_str(document_url);
        // A policy belongs to one document: a new document starts without one.
        ctx.referrer_policy = None;
    }

    /// Make `document_url` the document this broker serves, with the response
    /// headers it arrived with: its `Referrer-Policy` then decides which
    /// referrer its requests carry.
    pub fn set_document_with_headers(&self, document_url: &str, headers: &[(String, String)]) {
        self.set_document(document_url);
        if let Some(policy) = referrer_policy_from_headers(headers) {
            self.set_referrer_policy(policy);
        }
    }

    /// Adopt the document's `Referrer-Policy`.
    pub fn set_referrer_policy(&self, policy: ReferrerPolicy) {
        self.context().referrer_policy = Some(policy);
    }

    /// Forget the current document (no identity headers will be sent).
    pub fn clear_document(&self) {
        let mut ctx = self.context();
        ctx.origin = None;
        ctx.url = None;
        ctx.partition = None;
        ctx.referrer_policy = None;
    }

    /// Freeze the clock used to evaluate cookie expiry.
    pub fn set_now(&self, now: i64) {
        self.context().now = Some(now);
    }

    /// Inspect the jar (tests, diagnostics).
    pub fn with_jar<R>(&self, f: impl FnOnce(&CookieJar) -> R) -> R {
        f(&self.jar())
    }

    /// Replace the jar's contents (tests that start signed in).
    pub fn with_jar_mut<R>(&self, f: impl FnOnce(&mut CookieJar) -> R) -> R {
        f(&mut self.jar())
    }

    fn now(&self) -> i64 {
        if let Some(now) = self.context().now {
            return now;
        }
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }

    fn may_use_cookies(&self, req: &ResourceRequest, ctx: &Context) -> bool {
        match req.credentials {
            Credentials::Include => true,
            Credentials::Omit => false,
            Credentials::SameOrigin => match (&ctx.origin, Origin::parse(&req.url).ok()) {
                (Some(doc), Some(target)) => doc.is_same_origin(&target),
                _ => false,
            },
        }
    }

    /// Fetch a described resource, attaching and storing identity.
    pub fn fetch_resource(&self, req: &ResourceRequest) -> Result<Response, FetchError> {
        self.fetch_resource_with_policy(req, None)
    }

    /// The same, with the policy the document's own process reported.
    ///
    /// A `<meta name="referrer">` is only visible to the process that parsed
    /// the document, so the renderer states its document's policy and the
    /// browser applies it to the subresources it fetches. The broker still
    /// composes the referrer itself from the document URL and the policy: a
    /// renderer can choose among the eight policies for its own document, but
    /// it can never hand over a referrer value, and the policy cannot make it
    /// send someone else's URL.
    pub fn fetch_resource_with_policy(
        &self,
        req: &ResourceRequest,
        document_policy: Option<ReferrerPolicy>,
    ) -> Result<Response, FetchError> {
        let scheme = Url::parse(&req.url)
            .ok()
            .map(|u| u.scheme().to_ascii_lowercase());
        if let Some(scheme) = &scheme {
            if !matches!(scheme.as_str(), "http" | "https" | "file") {
                return Err(FetchError::UnsupportedScheme(scheme.clone()));
            }
        }
        // Url::parse failing means a bare path (mirrors, fixtures): pass it
        // through untouched, as before.
        let is_network = matches!(scheme.as_deref(), Some("http") | Some("https"));

        let ctx = self.context().clone();
        let now = self.now();
        let mut request = match req.method {
            Method::Get => FetchRequest::get(req.url.clone()),
            Method::Post => FetchRequest::post(
                req.url.clone(),
                req.body.clone().unwrap_or_default(),
                "application/x-www-form-urlencoded",
            ),
            other => FetchRequest::new(req.url.clone(), other),
        }
        .with_policy(req.policy);
        if let Some(cancel) = &req.cancel {
            request = request.with_cancel(cancel.clone());
        }

        let mut store_cookies = false;
        if is_network {
            if let Some(origin) = ctx.origin.clone() {
                request = request.with_origin(origin);
            }
            // No referrer for the document request itself (ctx is unset until
            // the document has landed) or when the initiator is opaque. The
            // document's own `Referrer-Policy` decides how much of its URL is
            // sent.
            if let Some(document) = &ctx.url {
                let policy = document_policy
                    .or(ctx.referrer_policy)
                    .unwrap_or_default();
                if let Some(referrer) = referrer_for_policy(policy, document, &req.url) {
                    request = request.with_referer(referrer);
                }
            }
            store_cookies = self.may_use_cookies(req, &ctx);
            if store_cookies {
                if let Some(header) =
                    self.jar()
                        .request_header(&req.url, ctx.partition.as_ref(), now)
                {
                    request = request.with_header("cookie", header);
                }
            }
        }

        // The jar travels with the chain: a hop that sets a session must have
        // it sent on the next one, so the transport stores each hop's cookie as
        // it arrives and asks the jar again for every redirect target.
        let response = if store_cookies {
            let jar = BrokerJar {
                jar: &self.jar,
                partition: ctx.partition.as_ref(),
                now,
            };
            self.fetcher.fetch_chain_with_jar(&request, &jar)?
        } else {
            // Credentials are omitted: nothing to send, nothing to store.
            self.fetcher.fetch_chain(&request)?.0
        };

        Ok(response)
    }
}

/// The broker's jar as a redirect chain sees it.
///
/// Ownership, partitioning and expiry stay in the broker: a transport only asks
/// and stores, and cannot see or replace the jar.
struct BrokerJar<'a> {
    jar: &'a Mutex<CookieJar>,
    partition: Option<&'a Site>,
    now: i64,
}

impl HopJar for BrokerJar<'_> {
    /// A cookie belongs to the URL that answered it, not to the URL the chain
    /// was asked for: a login that sets its session on a redirect must land on
    /// the host that sent it.
    fn store(&self, value: &str, answered_by: &str) {
        let Ok(url) = Url::parse(answered_by) else {
            return;
        };
        if !matches!(url.scheme(), "http" | "https") {
            return;
        }
        // Rejections are silent on the wire, as in browsers.
        let mut jar = self
            .jar
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let _ = jar.store(value, answered_by, self.partition, self.now);
    }

    /// What the next hop should carry: the jar decides, so a hop on another host
    /// receives only what that host may see.
    fn header(&self, url: &str) -> Option<String> {
        self.jar
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .request_header(url, self.partition, self.now)
    }
}

impl<F: Fetcher> Fetcher for FetcherBroker<F> {
    fn fetch(&self, url: &str, policy: RedirectPolicy) -> Result<Response, FetchError> {
        self.fetch_resource(&ResourceRequest::get(url, ResourceKind::Other).with_policy(policy))
    }

    /// A navigation that named its own policy (`rel="noreferrer"`) still gets
    /// its identity from the broker: only the policy is the caller's.
    fn fetch_with_referrer_policy(
        &self,
        url: &str,
        policy: RedirectPolicy,
        referrer_policy: Option<ReferrerPolicy>,
    ) -> Result<Response, FetchError> {
        self.fetch_resource_with_policy(
            &ResourceRequest::get(url, ResourceKind::Other).with_policy(policy),
            referrer_policy,
        )
    }
}
