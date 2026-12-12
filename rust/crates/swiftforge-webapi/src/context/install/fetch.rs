//! A group of page globals, installed by `WebContext::install_globals`.\n//!
//! Split out of `context/install.rs` to keep every file under the size
//! limit (`AGENTS.md` rule 6). The code is the same; only where it lives
//! changed.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_js::{Function, Interpreter, Object, Value};
use swiftforge_net::{FetchError, FetchRequest, Fetcher, Method, Response};

use crate::context::WebContext;
use crate::fetch_async::Pending;
use super::fetch_policy::*;
use super::super::resolve_against;

impl WebContext {
    /// Installed by `install_globals`.
    pub(crate) fn install_fetch(&self, interp: &mut dyn swiftforge_js::NativeHost, global: &swiftforge_js::runtime::Env) {
        // fetch: a promise that a transport answers, on this thread or off it.
        let state = self.state.clone();
        // The document whose scripts get this `fetch`: a frame's relative
        // requests resolve against the frame's own URL, not the top page's.
        let fetch_doc = self.state.active_doc.get();
        let fetch_fn = Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            let url = args.first().map(|v| v.to_string()).unwrap_or_default();
            let state = state.clone();
            // Resolve relative specifiers against the document origin so
            // client-side RPCs (e.g. TanStack Start /_serverFn/...) hit the
            // real server that served the page.
            let resolved = {
                let page = if fetch_doc == 0 {
                    state.page_url.borrow().clone()
                } else {
                    state
                        .frames
                        .borrow()
                        .values()
                        .find(|f| f.doc_key == fetch_doc)
                        // The frame's normalized path (hash/query stripped,
                        // trailing slash kept) is its base for relative fetch.
                        .map(|f| f.src.clone())
                        .unwrap_or_default()
                };
                resolve_against(&page, &url)
            };
            if std::env::var("SF_DEBUG_FETCH").is_ok() {
                eprintln!("FETCH url={:?} resolved={:?}", url, resolved);
            }
            // Mixed content: an https document may not reach http, whatever its
            // policy says.
            let mixed = {
                let page = state.page_url.borrow().clone();
                swiftforge_origin::is_mixed_content(&page, &resolved)
            };
            if mixed {
                state.console.borrow_mut().push(format!(
                    "Mixed content: blocked {resolved} (loaded by an https document)"
                ));
            }
            // `connect-src`: a refused destination is never contacted at all.
            let refused_by_csp = {
                let policy = state.connect_policy.borrow().clone();
                match policy {
                    Some(policy) => {
                        let page = state.page_url.borrow().clone();
                        if policy.allows_url(&resolved, &page) {
                            false
                        } else {
                            state
                                .console
                                .borrow_mut()
                                .push(format!("CSP: fetch blocked by connect-src ({resolved})"));
                            true
                        }
                    }
                    None => false,
                }
            };
            // `fetch(url, init)`: the page picks a method, a body and a few
            // headers. Identity headers stay the engine's.
            let (method, body_bytes, script_headers) = fetch_init(args.get(1));
            // A request a registered worker controls goes to its `fetch` event
            // before the network (ADR 0058, D6). The worker starts here if it
            // has not run yet, and it belongs to the process, not to this
            // document, so a later document finds the same one. A worker that
            // declines, or is silent, leaves the request to the network.
            let policy = crate::worker_fetch::FetchPolicy {
                origin: state.document_origin.borrow().clone(),
                connect: state.connect_policy.borrow().clone(),
                document_url: state.page_url.borrow().clone(),
                referrer: state.referrer_policy.borrow().unwrap_or_default(),
                file_root: state.mirror_root.borrow().clone(),
            };
            let fetcher = state.fetcher.borrow().clone();
            if let Some(worker) =
                crate::service_worker::runtime::controller_for(&resolved, policy, fetcher)
            {
                if let Some(answer) = from_worker(it, &worker, &resolved, method.as_str(), &state)? {
                    return Ok(answer);
                }
            }
            let (status, text, ok, blocked) = if mixed {
                (0u16, String::new(), false, true)
            } else if refused_by_csp {
                (0u16, String::new(), false, true)
            } else if resolved.starts_with("http://") || resolved.starts_with("https://") {
                let origin = state.document_origin.borrow().clone();
                let unsafe_headers = unsafe_request_headers(&script_headers);
                // The request the page asked for, with the engine's identity
                // headers: page script cannot set those.
                let mut request = FetchRequest::new(resolved.clone(), method);
                if let Some(body) = body_bytes.clone() {
                    request.body = Some(body);
                    // A `content-type` the page set wins over the default.
                    if !script_headers
                        .iter()
                        .any(|(name, _)| name.eq_ignore_ascii_case("content-type"))
                    {
                        request.content_type = Some("text/plain;charset=UTF-8".to_string());
                    }
                }
                request.extra_headers.extend(script_headers.iter().cloned());
                if let Some(origin) = origin.clone() {
                    request = request.with_origin(origin);
                }
                if let Some(referrer) = swiftforge_origin::referrer_for_policy(
                    state.referrer_policy.borrow().unwrap_or_default(),
                    &state.page_url.borrow(),
                    &resolved,
                ) {
                    request = request.with_referer(referrer);
                }
                // CORS preflight: a non-simple method or header across origins
                // is asked for first, and the real request waits for it.
                let preflight = if is_cross_origin(origin.as_ref(), &resolved)
                    && (!method.is_simple() || !unsafe_headers.is_empty())
                {
                    let mut ask = FetchRequest::new(resolved.clone(), Method::Options);
                    if let Some(origin) = origin.clone() {
                        ask = ask.with_origin(origin);
                    }
                    ask.extra_headers.push((
                        "access-control-request-method".to_string(),
                        method.as_str().to_string(),
                    ));
                    if !unsafe_headers.is_empty() {
                        ask.extra_headers.push((
                            "access-control-request-headers".to_string(),
                            unsafe_headers.join(", "),
                        ));
                    }
                    Some(ask)
                } else {
                    None
                };
                // A transport the host made `Send + Sync` runs the request on
                // a worker: the promise is pending now, and the answer settles
                // it at a later task (ADR 0056, step 2).
                if let Some(dispatch) = state.fetch_dispatch.borrow().clone() {
                    let promise = it.new_promise();
                    let id = state.next_fetch_id.get();
                    state.next_fetch_id.set(id + 1);
                    state.pending_fetches.borrow_mut().insert(
                        id,
                        Pending {
                            promise: Value::Promise(promise.clone()),
                            url: url.clone(),
                        },
                    );
                    let done = state.fetch_done.clone();
                    let signal = state.fetch_signal.clone();
                    let origin = origin.clone();
                    let unsafe_headers = unsafe_headers.clone();
                    std::thread::spawn(move || {
                        let answer = network_answer(
                            &*dispatch,
                            &request,
                            preflight.as_ref(),
                            origin.as_ref(),
                            &method,
                            &unsafe_headers,
                        );
                        if let Ok(mut queue) = done.lock() {
                            queue.push((id, answer));
                        }
                        // Wake a blocking `await` that is sleeping on this page.
                        signal.notify();
                    });
                    return Ok(Value::Promise(promise));
                }
                // A host with no dispatch keeps the request on this thread.
                let fetcher = state
                    .fetcher
                    .borrow()
                    .clone()
                    .unwrap_or_else(|| Rc::new(swiftforge_net::UreqFetcher::new()));
                let answer = network_answer(
                    &|req: &FetchRequest| Fetcher::fetch_request(&*fetcher, req),
                    &request,
                    preflight.as_ref(),
                    origin.as_ref(),
                    &method,
                    &unsafe_headers,
                );
                if let Some(line) = answer.console.clone() {
                    state.console.borrow_mut().push(line);
                }
                (answer.status, answer.text, answer.ok, answer.blocked)
            } else {
                let root = state.mirror_root.borrow().clone();
                let fetcher = swiftforge_net::FileFetcher::new(&root);
                match swiftforge_net::Fetcher::fetch(
                    &fetcher,
                    &resolved,
                    swiftforge_net::RedirectPolicy::default(),
                ) {
                    Ok(resp) => {
                        let r = resp.into_resource();
                        (200u16, r.text(), true, false)
                    }
                    Err(_) => (404u16, String::new(), false, false),
                }
            };
            let promise = it.new_promise();
            if blocked {
                // A blocked fetch is a rejected promise, not an empty response:
                // a page must not be able to read a cross-origin body by
                // ignoring the status.
                it.reject_promise(promise.clone(), Value::string("TypeError: Failed to fetch"))?;
                return Ok(Value::Promise(promise));
            }
            let resp = crate::fetch_async::response_object(&url, status, ok, &text);
            it.resolve_promise(promise.clone(), resp)?;
            Ok(Value::Promise(promise))
        }))));
        global.borrow_mut().define("fetch".to_string(), fetch_fn);
    }
}

/// What a network request produced, in plain data, so a worker can build it
/// and the page's thread can push the console line.
///
/// CORS is decided here, once, for both paths: the rule cannot depend on which
/// thread made the request.
fn network_answer<D>(
    dispatch: &D,
    request: &FetchRequest,
    preflight: Option<&FetchRequest>,
    origin: Option<&swiftforge_origin::Origin>,
    method: &Method,
    unsafe_headers: &[String],
) -> crate::fetch_async::Answer
where
    D: Fn(&FetchRequest) -> Result<Response, FetchError> + ?Sized,
{
    if let Some(ask) = preflight {
        match dispatch(ask) {
            Ok(resp) => {
                if let Some(why) = preflight_refusal(&resp, origin, method, unsafe_headers) {
                    return crate::fetch_async::Answer {
                        status: 0,
                        text: String::new(),
                        ok: false,
                        blocked: true,
                        console: Some(format!(
                            "CORS: preflight for {} {} blocked ({why})",
                            method.as_str(),
                            request.url
                        )),
                    };
                }
            }
            Err(error) => {
                return crate::fetch_async::Answer {
                    status: 0,
                    text: String::new(),
                    ok: false,
                    blocked: true,
                    console: Some(format!(
                        "CORS: preflight for {} {} blocked (preflight failed: {error})",
                        method.as_str(),
                        request.url
                    )),
                };
            }
        }
    }
    match dispatch(request) {
        // CORS: a cross-origin response is readable only when it says so.
        // Same-origin responses need no header.
        Ok(resp) => {
            if cors_allows(origin, &resp.url, &resp.headers) {
                let r = resp.into_resource();
                crate::fetch_async::Answer {
                    status: 200,
                    text: r.text(),
                    ok: true,
                    blocked: false,
                    console: None,
                }
            } else {
                crate::fetch_async::Answer {
                    status: 0,
                    text: String::new(),
                    ok: false,
                    blocked: true,
                    console: Some(format!(
                        "CORS: fetch to {} blocked (no matching Access-Control-Allow-Origin)",
                        request.url
                    )),
                }
            }
        }
        Err(_) => crate::fetch_async::Answer {
            status: 404,
            text: String::new(),
            ok: false,
            blocked: false,
            console: None,
        },
    }
}

/// The page's answer when its service worker controlled `url`.
///
/// `None` means the worker declined or was silent: the caller makes the network
/// request, as the spec says it must. A `respondWith` that rejected is the
/// page's own `TypeError: Failed to fetch`, and the reason reaches the console.
fn from_worker(
    it: &mut dyn swiftforge_js::NativeHost,
    worker: &crate::service_worker::runtime::Runtime,
    url: &str,
    method: &str,
    state: &Rc<crate::context::WebState>,
) -> swiftforge_js::Result<Option<Value>> {
    use crate::service_worker::runtime::Answer;
    let answer = worker.fetch(url, method);
    for line in worker.take_logs() {
        state.console.borrow_mut().push(line);
    }
    match answer {
        Answer::Responded(caught) => {
            let text = String::from_utf8_lossy(&caught.body).to_string();
            let promise = it.new_promise();
            let response = Value::object();
            {
                let mut b = response.as_object().borrow_mut();
                b.set("ok", Value::Bool((200..300).contains(&caught.status)));
                b.set("status", Value::Number(caught.status as f64));
                b.set("url", Value::string(url.to_string()));
            }
            for method in ["text", "json"] {
                let body = text.clone();
                response.as_object().borrow_mut().set(
                    method,
                    Value::Function(Rc::new(Function::Native(Box::new(
                        move |interp, _t, _a| {
                            let p = interp.new_promise();
                            interp.resolve_promise(p.clone(), Value::string(body.clone()))?;
                            Ok(Value::Promise(p))
                        },
                    )))),
                );
            }
            it.resolve_promise(promise.clone(), response)?;
            Ok(Some(Value::Promise(promise)))
        }
        Answer::Failed(why) => {
            state.console.borrow_mut().push(format!(
                "ServiceWorker: the fetch event for {url} failed ({why})"
            ));
            let promise = it.new_promise();
            it.reject_promise(promise.clone(), Value::string("TypeError: Failed to fetch"))?;
            Ok(Some(Value::Promise(promise)))
        }
        // The worker was asked and declined, or missed its deadline: the
        // network answers, and that is not a fault.
        Answer::Fallback | Answer::Timeout => Ok(None),
    }
}
