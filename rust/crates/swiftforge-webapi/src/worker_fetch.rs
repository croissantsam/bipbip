//! `fetch` inside a worker, under the document's own policy.
//!
//! A worker must not be a way around the page's rules. The request goes through
//! the same decisions the page's own `fetch` makes, with the same helpers
//! (`context/install/fetch_policy.rs`): mixed content is refused, `connect-src`
//! refuses the destination before any request leaves, a non-simple cross-origin
//! request is preflighted, and a cross-origin response is readable only when it
//! carries a matching `Access-Control-Allow-Origin`. Tests:
//! `a_worker_fetch_follows_the_same_cors_policy_as_the_page` and
//! `a_worker_fetch_obeys_the_page_connect_src`.
//!
//! The worker runs on its own thread and cannot borrow the page's `RefCell`s, so
//! [`FetchPolicy`] is a plain snapshot taken when the worker starts. It carries
//! no handle to the page: the thread owns its copy.

use std::rc::Rc;

use swiftforge_js::{Function, Value};

use crate::context::install::fetch_policy::{
    cors_allows, fetch_init, is_cross_origin, preflight_refusal, unsafe_request_headers,
};
use crate::context::resolve_against;

/// The document's fetch policy, copied for the worker's thread.
pub(crate) struct FetchPolicy {
    /// The document's origin. `None` for a mirror or an opaque document, which
    /// is not policed, as for the page's own `fetch`.
    pub origin: Option<swiftforge_origin::Origin>,
    /// The document's `connect-src`, when it has one.
    pub connect: Option<swiftforge_net::csp::ConnectPolicy>,
    /// The document's URL: the mixed-content rule and the base a `connect-src`
    /// source matches against.
    pub document_url: String,
}

impl FetchPolicy {
    /// One request, and the answer the worker may read. `Err` says why the
    /// request was refused; the worker's `fetch` turns it into a rejected
    /// promise and never into a body.
    fn request(
        &self,
        url: &str,
        method: swiftforge_net::Method,
        body: Option<Vec<u8>>,
        headers: Vec<(String, String)>,
        file_root: &str,
    ) -> Result<(u16, bool, String, String), String> {
        // An https document may not reach http, whatever its policy says.
        if swiftforge_origin::is_mixed_content(&self.document_url, url) {
            return Err("mixed content".to_string());
        }
        // `connect-src`: a refused destination is never contacted at all.
        if let Some(connect) = &self.connect {
            if !connect.allows_url(url, &self.document_url) {
                return Err("connect-src".to_string());
            }
        }
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            // The document mirror: a read, never a network request.
            let fetcher = swiftforge_net::FileFetcher::new(file_root);
            let path = url.trim_start_matches("file://");
            return match swiftforge_net::Fetcher::fetch(
                &fetcher,
                path,
                swiftforge_net::RedirectPolicy::default(),
            ) {
                Ok(response) => Ok((200, true, response.into_resource().text(), url.to_string())),
                Err(_) => Ok((404, false, String::new(), url.to_string())),
            };
        }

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
            match swiftforge_net::Fetcher::fetch_request(&fetcher, &preflight) {
                Ok(response) => {
                    if let Some(why) = preflight_refusal(
                        &response,
                        self.origin.as_ref(),
                        &method,
                        &unsafe_headers,
                    ) {
                        return Err(format!("CORS preflight: {why}"));
                    }
                }
                Err(error) => return Err(format!("CORS preflight failed: {error}")),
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
        let response = swiftforge_net::Fetcher::fetch_request(&fetcher, &request)
            .map_err(|error| format!("the request failed: {error}"))?;
        // A cross-origin response is readable only when it says so.
        if !cors_allows(self.origin.as_ref(), &response.url, &response.headers) {
            return Err("CORS: no matching Access-Control-Allow-Origin".to_string());
        }
        let status = response.status;
        let final_url = response.url.clone();
        let body = response.into_resource().text();
        Ok((status, (200..300).contains(&status), body, final_url))
    }
}

/// Install `fetch` on a worker's global object. The promise settles before the
/// handler returns: a worker has one task queue, and this one runs the request
/// to the end rather than suspending on it.
pub(crate) fn install_fetch(
    global: &swiftforge_js::runtime::Env,
    script_url: &str,
    file_root: &str,
    policy: FetchPolicy,
) {
    let base = script_url.to_string();
    let root = file_root.to_string();
    let fetch = Value::Function(Rc::new(Function::Native(Box::new(
        move |it, _this, args| {
            let raw = args.first().map(|v| v.to_string()).unwrap_or_default();
            let url = resolve_against(&base, &raw);
            let (method, body, headers) = fetch_init(args.get(1));
            let promise = it.new_promise();
            match policy.request(&url, method, body, headers, &root) {
                Ok((status, ok, body, final_url)) => {
                    let response = response(status, ok, body, &final_url);
                    it.resolve_promise(promise.clone(), response)?;
                }
                Err(why) => {
                    it.reject_promise(
                        promise.clone(),
                        Value::string(format!("TypeError: Failed to fetch (blocked by {why})")),
                    )?;
                }
            }
            Ok(Value::Promise(promise))
        },
    ))));
    global.borrow_mut().define("fetch".to_string(), fetch);
}

/// The response object a worker's `fetch` resolves with. The body is already in
/// memory, so `text()` and `json()` settle at once.
fn response(status: u16, ok: bool, body: String, url: &str) -> Value {
    let response = Value::object();
    {
        let object = response.as_object().clone();
        let mut o = object.borrow_mut();
        o.set("ok", Value::Bool(ok));
        o.set("status", Value::Number(status as f64));
        o.set(
            "statusText",
            Value::string(if ok { "OK" } else { "Error" }),
        );
        o.set("url", Value::string(url.to_string()));
        o.set("redirected", Value::Bool(false));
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
