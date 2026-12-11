//! `fetch` inside a worker, under the document's own policy.
//!
//! A worker must not be a way around the page's rules. Each decision below is
//! the one the page's own `fetch` makes, with the same helpers
//! (`context/install/fetch_policy.rs`), in the same order:
//!
//! 1. mixed content is refused;
//! 2. `connect-src` refuses the destination before any request leaves;
//! 3. a non-simple cross-origin request is preflighted, and the request is not
//!    sent when the answer does not allow it;
//! 4. a cross-origin response is readable only with a matching
//!    `Access-Control-Allow-Origin`;
//! 5. a refused request settles the promise as `TypeError: Failed to fetch`,
//!    the string the page's `fetch` rejects with, and no body is attached.
//!
//! `importScripts` and a module worker's `import` are script loads, so they go
//! through the same three checks: [`FetchPolicy::load`] for one script, and
//! [`PolicyFetcher`] as the module graph's transport.
//!
//! Tests: `a_worker_fetch_follows_the_same_cors_policy_as_the_page`,
//! `a_worker_fetch_obeys_the_page_connect_src` (the refused destination is never
//! contacted), `a_cross_origin_import_script_without_cors_is_refused` and
//! `a_module_import_from_another_origin_without_cors_is_refused`.
//!
//! The worker runs on its own thread and cannot borrow the page's `RefCell`s, so
//! [`FetchPolicy`] is a plain snapshot taken when the worker starts. It carries
//! no handle to the page: the thread owns its copy. A worker inherits the policy
//! of the document that created it, as a browser's does.

use std::rc::Rc;

use swiftforge_js::{Function, Value};

use crate::context::install::fetch_policy::{
    cors_allows, fetch_init, is_cross_origin, preflight_refusal, unsafe_request_headers,
};
use crate::context::resolve_against;

/// What a settled request carries: status, `ok`, body and final URL.
type Answer = (u16, bool, String, String);

/// The document's fetch policy, copied for the worker's thread.
#[derive(Clone)]
pub(crate) struct FetchPolicy {
    /// The document's origin. `None` for a mirror or an opaque document, which
    /// is not policed, as for the page's own `fetch`.
    pub origin: Option<swiftforge_origin::Origin>,
    /// The document's `connect-src`, when it has one.
    pub connect: Option<swiftforge_net::csp::ConnectPolicy>,
    /// The document's URL: the mixed-content rule, the base a `connect-src`
    /// source matches against, and the initiator of its `Referer`.
    pub document_url: String,
    /// The document's `Referrer-Policy`.
    pub referrer: swiftforge_origin::ReferrerPolicy,
    /// The document mirror's root, for a `file://` or mirror URL.
    pub file_root: String,
}

impl FetchPolicy {
    /// The two rules a URL must pass before it is contacted at all: mixed
    /// content, then `connect-src`.
    fn check_url(&self, url: &str) -> Option<()> {
        // An https document may not reach http, whatever its policy says.
        if swiftforge_origin::is_mixed_content(&self.document_url, url) {
            return None;
        }
        // `connect-src`: a refused destination is never contacted at all.
        if let Some(connect) = &self.connect {
            if !connect.allows_url(url, &self.document_url) {
                return None;
            }
        }
        Some(())
    }

    /// The rule a response must pass before its bytes are read: a cross-origin
    /// body needs a matching `Access-Control-Allow-Origin`.
    fn check_read(&self, response: &swiftforge_net::Response) -> Option<()> {
        cors_allows(self.origin.as_ref(), &response.url, &response.headers).then_some(())
    }

    /// The one route a script load takes under the policy: the two checks around
    /// a fetch. A module import, a script for `importScripts` and a mirror read
    /// all pass here, so the rules cannot drift apart.
    fn fetch_url(
        &self,
        url: &str,
        redirects: swiftforge_net::RedirectPolicy,
    ) -> Result<swiftforge_net::Response, swiftforge_net::FetchError> {
        let refused = |why: &str| {
            swiftforge_net::FetchError::Transport(format!("blocked by the document's policy: {why}"))
        };
        self.check_url(url)
            .ok_or_else(|| refused("mixed content or connect-src"))?;
        let response = if url.starts_with("http://") || url.starts_with("https://") {
            let fetcher = swiftforge_net::UreqFetcher::new();
            swiftforge_net::Fetcher::fetch(&fetcher, url, redirects)?
        } else {
            let fetcher = swiftforge_net::FileFetcher::new(&self.file_root);
            swiftforge_net::Fetcher::fetch(&fetcher, url, redirects)?
        };
        self.check_read(&response).ok_or_else(|| refused("CORS"))?;
        Ok(response)
    }

    /// Load a script for `importScripts`. `None` is a refusal, and the caller
    /// throws a `NetworkError`.
    pub(crate) fn load(&self, url: &str) -> Option<String> {
        self.fetch_url(url, swiftforge_net::RedirectPolicy::default())
            .ok()
            .map(|response| response.into_resource().text())
    }

    /// One request, and the answer the worker may read. `None` says the policy
    /// refused it, and the caller rejects the promise with no body.
    fn request(
        &self,
        url: &str,
        method: swiftforge_net::Method,
        body: Option<Vec<u8>>,
        headers: Vec<(String, String)>,
    ) -> Option<Answer> {
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            // The document mirror: a read, never a network request, and
            // `fetch_url` runs the same two checks.
            return match self.fetch_url(url, swiftforge_net::RedirectPolicy::default()) {
                Ok(response) => Some((200, true, response.into_resource().text(), url.to_string())),
                Err(_) => Some((404, false, String::new(), url.to_string())),
            };
        }
        self.check_url(url)?;

        let fetcher = swiftforge_net::UreqFetcher::new();
        let unsafe_headers = unsafe_request_headers(&headers);
        if is_cross_origin(self.origin.as_ref(), url)
            && (!method.is_simple() || !unsafe_headers.is_empty())
        {
            let mut preflight =
                swiftforge_net::FetchRequest::new(url.to_string(), swiftforge_net::Method::Options);
            if let Some(origin) = self.origin.clone() {
                preflight = preflight.with_origin(origin);
            }
            preflight.extra_headers.push((
                "access-control-request-method".to_string(),
                method.as_str().to_string(),
            ));
            if !unsafe_headers.is_empty() {
                preflight.extra_headers.push((
                    "access-control-request-headers".to_string(),
                    unsafe_headers.join(", "),
                ));
            }
            let allowed = match swiftforge_net::Fetcher::fetch_request(&fetcher, &preflight) {
                Ok(response) => preflight_refusal(
                    &response,
                    self.origin.as_ref(),
                    &method,
                    &unsafe_headers,
                )
                .is_none(),
                Err(_) => false,
            };
            if !allowed {
                return None;
            }
        }

        let mut request = swiftforge_net::FetchRequest::new(url.to_string(), method);
        if let Some(body) = body {
            request.body = Some(body);
            if !headers
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case("content-type"))
            {
                request.content_type = Some("text/plain;charset=UTF-8".to_string());
            }
        }
        request.extra_headers.extend(headers);
        if let Some(origin) = self.origin.clone() {
            request = request.with_origin(origin);
        }
        if let Some(referrer) = swiftforge_origin::referrer_for_policy(
            self.referrer,
            &self.document_url,
            url,
        ) {
            request = request.with_referer(referrer);
        }
        let response = match swiftforge_net::Fetcher::fetch_request(&fetcher, &request) {
            Ok(response) => response,
            // The page answers a transport failure with an empty 404-shaped
            // response rather than a rejection; a worker does the same.
            Err(_) => return Some((404, false, String::new(), url.to_string())),
        };
        // A cross-origin response is readable only when it says so.
        self.check_read(&response)?;
        let status = response.status;
        let final_url = response.url.clone();
        let body = response.into_resource().text();
        Some((status, (200..300).contains(&status), body, final_url))
    }
}

/// The worker's module transport. An `import` is a script load, so it goes
/// through the same two checks as `fetch` and `importScripts`: mixed content and
/// `connect-src` before the request, CORS before its bytes are read. A refusal
/// is a transport error, so the module graph does not load and the worker fails
/// to start, as a browser fails it.
pub(crate) struct PolicyFetcher(FetchPolicy);

impl PolicyFetcher {
    pub(crate) fn new(policy: FetchPolicy) -> Self {
        PolicyFetcher(policy)
    }
}

impl swiftforge_net::Fetcher for PolicyFetcher {
    fn fetch(
        &self,
        url: &str,
        redirects: swiftforge_net::RedirectPolicy,
    ) -> Result<swiftforge_net::Response, swiftforge_net::FetchError> {
        self.0.fetch_url(url, redirects)
    }
}

/// Install `fetch` on a worker's global object. The promise settles before the
/// handler returns: a worker has one task queue, and this one runs the request
/// to the end rather than suspending on it.
pub(crate) fn install_fetch(
    global: &swiftforge_js::runtime::Env,
    script_url: &str,
    policy: FetchPolicy,
) {
    let base = script_url.to_string();
    let fetch = Value::Function(Rc::new(Function::Native(Box::new(
        move |it, _this, args| {
            let raw = args.first().map(|v| v.to_string()).unwrap_or_default();
            let url = resolve_against(&base, &raw);
            let (method, body, headers) = fetch_init(args.get(1));
            let promise = it.new_promise();
            match policy.request(&url, method, body, headers) {
                Some((status, ok, body, final_url)) => {
                    it.resolve_promise(promise.clone(), response(status, ok, body, &final_url))?;
                }
                None => it.reject_promise(
                    promise.clone(),
                    Value::string("TypeError: Failed to fetch"),
                )?,
            }
            Ok(Value::Promise(promise))
        },
    ))));
    global.borrow_mut().define("fetch".to_string(), fetch);
}

/// The response object a worker's `fetch` resolves with: the same fields the
/// page's `fetch` answers with. The body is already in memory, so `text()` and
/// `json()` settle at once.
fn response(status: u16, ok: bool, body: String, url: &str) -> Value {
    let response = Value::object();
    {
        let object = response.as_object().clone();
        let mut o = object.borrow_mut();
        o.set("ok", Value::Bool(ok));
        o.set("status", Value::Number(status as f64));
        o.set("url", Value::string(url.to_string()));
        let text = body.clone();
        o.set(
            "text",
            Value::Function(Rc::new(Function::Native(Box::new(
                move |it, _this, _args| {
                    let promise = it.new_promise();
                    it.resolve_promise(promise.clone(), Value::string(text.clone()))?;
                    Ok(Value::Promise(promise))
                },
            )))),
        );
        let source = body;
        o.set(
            "json",
            Value::Function(Rc::new(Function::Native(Box::new(
                move |it, _this, _args| {
                    let promise = it.new_promise();
                    let json_scope = it.global();
                    let json = {
                        let scope = json_scope.borrow();
                        scope.get("JSON")
                    };
                    let parse = match json {
                        Some(Value::Object(o)) => {
                            let object = o.borrow();
                            object.get("parse").map(|parse| parse.clone())
                        }
                        _ => None,
                    };
                    let parsed = match parse {
                        Some(parse) if matches!(parse, Value::Function(_)) => it
                            .invoke(
                                Value::Undefined,
                                parse.clone(),
                                vec![Value::string(source.clone())],
                            )
                            .and_then(|value| it.resolve_promise(promise.clone(), value)),
                        _ => Err(swiftforge_js::Error::new(
                            "NotSupportedError: this worker has no JSON.parse",
                        )),
                    };
                    if let Err(error) = parsed {
                        it.reject_promise(promise.clone(), Value::string(error.to_string()))?;
                    }
                    Ok(Value::Promise(promise))
                },
            )))),
        );
    }
    response
}
