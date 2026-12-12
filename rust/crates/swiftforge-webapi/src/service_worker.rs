//! `navigator.serviceWorker`: registrations, their scope, and what controls the
//! document.
//!
//! The registry is not this module's (ADR 0058, D5): the process that hosts the
//! page owns it. This module is the page's proxy over the host installed for it
//! — a browser passes the store it owns, a renderer a host that asks the browser
//! over its pipe — so a registration outlives the document that made it. A page
//! with no host is refused, because nothing could answer for the scope.
//!
//! The script runs. When a registration activates, this process starts the
//! worker's own realm on a thread (`service_worker/runtime.rs`): the script is
//! fetched and run, `install` and `activate` dispatch, and a request the worker
//! controls is offered to its `fetch` event before the network, so a
//! `respondWith` answers it. The limits are named there: the worker is per
//! document in this step, and `postMessage`, push and Background Sync are
//! absent rather than no-ops.
//!
//! One limit is about this module itself:
//!
//! - `controller` is computed when it is read (the document URL is not known
//!   when the globals are installed), so two reads build two wrapper objects.
//!   The state behind them is the host's, one per origin.

use std::rc::Rc;

use swiftforge_js::{Function, Interpreter, Value};
use swiftforge_origin::Origin;

use crate::context::{resolve_against, WebState};

mod event;
mod host;
pub(crate) mod runtime;
pub use host::{
    clear_host, set_host, ServiceWorkerHost, ServiceWorkerStore, WorkerRecord,
};
use host::{installed, page_message};

/// What a page reads when nothing owns its registrations.
const NO_HOST: &str =
    "SecurityError: this page has no service worker host, so no registration can be answered";

fn require_origin(state: &Rc<WebState>) -> Result<Origin, String> {
    match state.document_origin.borrow().clone() {
        Some(origin) if !origin.is_opaque() => Ok(origin),
        Some(_) => Err("SecurityError: an opaque origin cannot register a worker".to_string()),
        None => Err("SecurityError: no document origin".to_string()),
    }
}

fn reject(it: &mut dyn swiftforge_js::NativeHost, why: String) -> swiftforge_js::Result<Value> {
    let promise = it.new_promise();
    it.reject_promise(promise.clone(), Value::string(why))?;
    Ok(Value::Promise(promise))
}

fn resolve(it: &mut dyn swiftforge_js::NativeHost, value: Value) -> swiftforge_js::Result<Value> {
    let promise = it.new_promise();
    it.resolve_promise(promise.clone(), value)?;
    Ok(Value::Promise(promise))
}

/// The `ServiceWorker` object a registration reports.
fn worker_object(state: &Rc<WebState>, script_url: &str, scope: &str) -> Value {
    let worker = Value::object();
    let mut b = worker.as_object().borrow_mut();
    b.set("scriptURL", Value::string(script_url.to_string()));
    b.set("scope", Value::string(scope.to_string()));
    b.set("state", Value::string("activated"));
    drop(b);
    // `controller.postMessage(data)`: the worker hears a `message` event.
    let st = state.clone();
    let post_state = st.clone();
    worker.as_object().borrow_mut().set(
        "postMessage",
        Value::Function(Rc::new(Function::Native(Box::new(move |_it, _this, args| {
            let data = args.first().cloned().unwrap_or(Value::Undefined);
            post_to_worker(&post_state, &data).map_err(swiftforge_js::Error::new)?;
            Ok(Value::Undefined)
        })))),
    );
    worker
}

/// A `ServiceWorkerRegistration`.
fn make_registration(
    state: &Rc<WebState>,
    script_url: &str,
    scope: &str,
    active: bool,
) -> Value {
    let registration = Value::object();
    {
        let mut b = registration.as_object().borrow_mut();
        b.set("scope", Value::string(scope.to_string()));
        b.set("updateViaCache", Value::string("imports"));
        b.set(
            "installing",
            if active {
                Value::Null
            } else {
                worker_object(state, script_url, scope)
            },
        );
        b.set("waiting", Value::Null);
        b.set(
            "active",
            if active {
                worker_object(state, script_url, scope)
            } else {
                Value::Null
            },
        );
    }
    let st = state.clone();
    registration.as_object().borrow_mut().set(
        "unregister",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, _a| {
            let Some(host) = installed(&st) else {
                return reject(it, NO_HOST.to_string());
            };
            let origin = match require_origin(&st) {
                Ok(origin) => origin,
                Err(why) => return reject(it, why),
            };
            // A host that cannot answer is not a removal that failed: the page
            // must see the failure, not `false`.
            match host.unregister(&origin) {
                Ok(removed) => {
                    // The realm goes with the registration: a later request
                    // must not be answered by a worker that no longer exists.
                    runtime::note_unregistered(&origin);
                    resolve(it, Value::Bool(removed))
                }
                Err(why) => reject(it, why),
            }
        })))),
    );
    registration
}

/// Record whether the browser answers controlled requests from worker host
/// processes of its own (ADR 0058, D2). While it does, this process starts no
/// realm: the worker has one copy, in the host.
pub fn set_hosted(hosted: bool) {
    runtime::set_hosted(hosted);
}

/// The document a running worker answers for `url`, when one controls it.
///
/// The renderer asks this when the browser wants a navigation's bytes: a worker
/// that cached its own document serves the reload with no network (ADR 0058,
/// D6). A navigation never starts a worker, so `None` means the browser loads
/// from the network as usual.
pub fn controlled_document(url: &str) -> Option<(String, Vec<u8>)> {
    runtime::document_for(url).map(|caught| (caught.content_type, caught.body))
}

/// The answer a running worker gives a controlled request, for a browser that
/// offered it before the network (ADR 0058, D6).
///
/// `Some(Ok)` is `respondWith`'s response; `Some(Err)` is a handler that threw,
/// and the request fails; `None` means no worker answered (no registration
/// covers the URL, no realm runs, or the handler declined), and the browser
/// uses the network as usual.
pub fn controlled_fetch(url: &str, method: &str) -> Option<Result<(u16, String, Vec<u8>), String>> {
    match runtime::fetch_for(url, method)? {
        runtime::Answer::Responded(caught) => {
            Some(Ok((caught.status, caught.content_type, caught.body)))
        }
        runtime::Answer::Failed(reason) => Some(Err(reason)),
        runtime::Answer::Fallback | runtime::Answer::Timeout => None,
    }
}

/// Deliver every message the page's service worker posted. The event-loop pump
/// calls this after its timers, so a message reaches the page at the next task
/// and never from the worker's thread.
pub(crate) fn poll(
    interp: &mut dyn swiftforge_js::NativeHost,
    state: &Rc<WebState>,
) -> swiftforge_js::Result<()> {
    let Some(inbox) = runtime::inbox_for(&state.page_url.borrow()) else {
        return Ok(());
    };
    let messages: Vec<crate::worker::Plain> =
        std::mem::take(&mut *inbox.lock().unwrap_or_else(|e| e.into_inner()));
    if messages.is_empty() {
        return Ok(());
    }
    let target = state.service_worker_target.borrow().clone();
    let Some(target) = target else {
        return Ok(());
    };
    for plain in messages {
        let event = crate::messaging::message_event(
            &target,
            "message",
            crate::worker::decode(&plain),
            "",
        );
        crate::messaging::dispatch_object(interp, &target, "message", event)?;
    }
    Ok(())
}

/// `controller.postMessage(data)`: copy the value into plain form and hand it to
/// the worker's thread. A controller that is not running starts here, as the
/// fetch path starts it.
fn post_to_worker(state: &Rc<WebState>, data: &Value) -> Result<(), String> {
    let plain = crate::worker::encode(data, 0)
        .map_err(|e| format!("DataCloneError: {e}"))?;
    let page = state.page_url.borrow().clone();
    let policy = crate::worker_fetch::FetchPolicy {
        origin: state.document_origin.borrow().clone(),
        connect: state.connect_policy.borrow().clone(),
        document_url: page.clone(),
        referrer: state.referrer_policy.borrow().unwrap_or_default(),
        file_root: state.mirror_root.borrow().clone(),
    };
    let fetcher = state.fetcher.borrow().clone();
    let worker = runtime::controller_for(&page, policy, fetcher)
        .ok_or_else(|| "InvalidStateError: no running service worker controls this document".to_string())?;
    worker.post_message(plain);
    Ok(())
}

/// The registration this origin already has, for `getRegistration()`.
///
/// An `Err` is the host's failure, not an empty registry: the page rejects
/// instead of being told it has no registration.
fn existing_registration(state: &Rc<WebState>) -> Result<Option<(String, String, bool)>, String> {
    let origin = require_origin(state)?;
    let Some(host) = installed(state) else {
        return Err(NO_HOST.to_string());
    };
    let registration = host.registration(&origin)?;
    Ok(registration.map(|record| {
        let active = record.activated();
        (record.script_url, record.scope, active)
    }))
}

/// Install `navigator.serviceWorker` on `navigator`.
pub fn install(interp: &mut dyn swiftforge_js::NativeHost, state: &Rc<WebState>, navigator: &Value) {
    let service_worker = Value::object();
    // `ready` settles with the first registration that activates, and stays
    // pending until one does, as in a browser.
    let ready = interp.new_promise();
    let ready_value = Value::Promise(ready.clone());

    // register(scriptURL, {scope})
    let st = state.clone();
    let ready_for_register = ready_value.clone();
    service_worker.as_object().borrow_mut().set(
        "register",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            let page = st.page_url.borrow().clone();
            let raw = args.first().map(|v| v.to_string()).unwrap_or_default();
            if raw.is_empty() {
                return reject(it, "TypeError: a script URL is required".to_string());
            }
            let script = resolve_against(&page, &raw);
            let scope_arg = match args.get(1) {
                Some(Value::Object(o)) => o.borrow().get("scope").map(|v| v.to_string()),
                _ => None,
            };
            let scope = scope_arg.map(|s| resolve_against(&page, &s));
            let origin = match require_origin(&st) {
                Ok(origin) => origin,
                Err(why) => return reject(it, why),
            };
            // The registry is the host's, so the answer here is the one a
            // browser gave; this module never decides a scope itself.
            let Some(host) = installed(&st) else {
                return reject(it, NO_HOST.to_string());
            };
            let registered = host.register(&origin, &script, scope.as_deref());
            let (script_url, scope_url) = match registered {
                Ok(record) => (record.script_url, record.scope),
                Err(why) => return reject(it, why),
            };
            let registration = make_registration(&st, &script_url, &scope_url, false);
            // The install has nothing to run, so it completes as the next
            // task: this is a real state change in the host, not a flag that
            // says a worker exists.
            let target = registration.clone();
            let script_for_task = script_url.clone();
            let scope_for_task = scope_url.clone();
            let registered_origin = origin.clone();
            let host_for_task = host.clone();
            let state_for_task = st.clone();
            let ready = ready_for_register.clone();
            let task = Value::Function(Rc::new(Function::Native(Box::new(
                move |it, _t, _a| {
                    // A host that cannot activate leaves the registration where
                    // it was and says so; calling it active would be a lie.
                    if let Err(why) = host_for_task.activate(&registered_origin) {
                        state_for_task.console.borrow_mut().push(format!(
                            "ServiceWorker: the registration was not activated ({why})"
                        ));
                        return Ok(Value::Undefined);
                    }
                    // The registration is recorded in this process, so the
                    // worker's realm can start on the first request it must
                    // answer and outlive this document (ADR 0058, D1/D2/D6).
                    runtime::note_registration(&script_for_task, &scope_for_task);
                    // A page that has a fetcher (a renderer asks the browser)
                    // runs the worker now, so its install can cache a document
                    // before the reload that needs it. An in-process page with
                    // no fetcher starts it on the first request it controls.
                    if let Some(fetcher) = state_for_task.fetcher.borrow().clone() {
                        let policy = crate::worker_fetch::FetchPolicy {
                            origin: state_for_task.document_origin.borrow().clone(),
                            connect: state_for_task.connect_policy.borrow().clone(),
                            document_url: state_for_task.page_url.borrow().clone(),
                            referrer: state_for_task.referrer_policy.borrow().unwrap_or_default(),
                            file_root: state_for_task.mirror_root.borrow().clone(),
                        };
                        runtime::start_registered(&script_for_task, policy, fetcher);
                    }
                    let worker = worker_object(&state_for_task, &script_for_task, &scope_for_task);
                    {
                        let mut b = target.as_object().borrow_mut();
                        b.set("installing", Value::Null);
                        b.set("active", worker);
                    }
                    if let Value::Promise(p) = &ready {
                        it.resolve_promise(p.clone(), target.clone())?;
                    }
                    Ok(Value::Undefined)
                },
            ))));
            st.timers.borrow_mut().schedule(0.0, None, task);
            resolve(it, registration)
        })))),
    );

    // getRegistration() -> the origin's registration, or undefined.
    let st = state.clone();
    service_worker.as_object().borrow_mut().set(
        "getRegistration",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, _a| {
            match existing_registration(&st) {
                Ok(Some((script, scope, active))) => {
                    resolve(it, make_registration(&st, &script, &scope, active))
                }
                Ok(None) => resolve(it, Value::Undefined),
                Err(why) => reject(it, why),
            }
        })))),
    );

    // `controller`: the activated worker whose scope covers this document, or
    // null. Computed on read because the document URL is not known yet when
    // the globals are installed.
    let st = state.clone();
    let controller = Value::Function(Rc::new(Function::Native(Box::new(move |_it, _t, _a| {
        let Ok(origin) = require_origin(&st) else {
            return Ok(Value::Null);
        };
        let Some(host) = installed(&st) else {
            return Ok(Value::Null);
        };
        let page = st.page_url.borrow().clone();
        Ok(match host.controller_for(&origin, &page) {
            Ok(Some(record)) => worker_object(&st, &record.script_url, &record.scope),
            Ok(None) => Value::Null,
            // The property cannot throw, so the failure goes to the console: a
            // browser that never answered must not read as `no controller`.
            Err(why) => {
                st.console.borrow_mut().push(format!(
                    "ServiceWorker: the controller could not be read ({why})"
                ));
                Value::Null
            }
        })
    }))));
    service_worker
        .as_object()
        .borrow_mut()
        .set_accessor("controller", controller);
    // A worker's `postMessage` arrives on this object, at the page's next task.
    crate::messaging::install_event_target(&service_worker);
    service_worker
        .as_object()
        .borrow_mut()
        .set("onmessage", Value::Null);
    *state.service_worker_target.borrow_mut() = Some(service_worker.clone());
    service_worker
        .as_object()
        .borrow_mut()
        .set("ready", ready_value);
    service_worker
        .as_object()
        .borrow_mut()
        .set("type", Value::string("serviceworker"));

    navigator
        .as_object()
        .borrow_mut()
        .set("serviceWorker", service_worker);
}
