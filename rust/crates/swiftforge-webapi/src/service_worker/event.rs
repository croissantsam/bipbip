//! The events a service worker's global scope dispatches, and the response a
//! `respondWith` names.
//!
//! `install` and `activate` are `ExtendableEvent`s: a handler may call
//! `waitUntil`, and the event is not done before its work is. `fetch` is a
//! `FetchEvent`: it carries the `request` and the one `respondWith` that
//! answers it. No handler calling `respondWith` is not an answer — the network
//! serves the request, as the spec says and as the difference between "no
//! worker" and "a worker that declined" requires (ADR 0058, D6).

use std::rc::Rc;

use swiftforge_js::value::PromiseState;
use swiftforge_js::{Function, Interpreter, Value};

/// A response a handler named with `respondWith`, as the page receives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Caught {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
}

/// What reading the event's `respondWith` promise found.
pub(crate) enum Outcome {
    /// No handler called `respondWith`: the network answers.
    AnsweredNone,
    /// The promise is still pending; the caller decides at its deadline.
    Pending,
    /// The worker answered: this is the response.
    Responded(Caught),
    /// `respondWith` rejected or named something that is not a response; the
    /// request fails, and the page reads its own error.
    Failed(String),
}

/// An `ExtendableEvent` of type `ty`, on `target`.
pub(crate) fn extendable_event(target: &Value, ty: &str) -> Value {
    let event = Value::object();
    {
        let mut e = event.as_object().borrow_mut();
        e.set("type", Value::string(ty.to_string()));
        e.set("target", target.clone());
        e.set("currentTarget", target.clone());
        e.set("bubbles", Value::Bool(false));
        e.set("cancelable", Value::Bool(false));
        e.set("isTrusted", Value::Bool(true));
    }
    // The promises a handler needs to finish before the event is done. This
    // service worker has one task queue, so they settle in the drain that
    // follows the dispatch; the list exists so `waitUntil` is real, not absent.
    let waiting = Value::array(Vec::new());
    event.as_object().borrow_mut().set(
        "waitUntil",
        Value::Function(Rc::new(Function::Native(Box::new(move |_it, _t, args| {
            if let (Some(promise), Value::Object(array)) = (args.first(), &waiting) {
                array.borrow_mut().elements.push(promise.clone());
            }
            Ok(Value::Undefined)
        })))),
    );
    event
}

/// A `FetchEvent` for `url`: its `request`, and the `respondWith` that answers.
pub(crate) fn fetch_event(target: &Value, url: &str, method: &str) -> Value {
    let event = extendable_event(target, "fetch");
    let request = Value::object();
    {
        let mut r = request.as_object().borrow_mut();
        r.set("url", Value::string(url.to_string()));
        r.set("method", Value::string(method.to_string()));
        r.set("mode", Value::string("same-origin"));
        r.set("destination", Value::string(""));
        r.set("headers", Value::object());
    }
    event.as_object().borrow_mut().set("request", request);

    let event_for_response = event.clone();
    event.as_object().borrow_mut().set(
        "respondWith",
        Value::Function(Rc::new(Function::Native(Box::new(move |it, _t, args| {
            let Some(value) = args.first() else {
                return Err(swiftforge_js::Error::new(
                    "TypeError: respondWith needs a response",
                ));
            };
            // The IDL takes a `Promise<Response>`, and WebIDL wraps a plain
            // `Response` in a resolved promise. `respondWith(new Response(..))`
            // is valid script, so it must not be a TypeError here.
            let value = match value {
                Value::Promise(_) => value.clone(),
                response => {
                    let promise = it.new_promise();
                    it.resolve_promise(promise.clone(), response.clone())?;
                    Value::Promise(promise)
                }
            };
            {
                let mut object = event_for_response.as_object().borrow_mut();
                if matches!(object.get("__sfResponse"), Some(Value::Promise(_))) {
                    return Err(swiftforge_js::Error::new(
                        "InvalidStateError: respondWith was already called",
                    ));
                }
                object.set("__sfResponse", value.clone());
            }
            Ok(Value::Undefined)
        })))),
    );
    event
}

/// What the event's `respondWith` promise says now.
pub(crate) fn outcome(it: &mut Interpreter, event: &Value) -> Outcome {
    let response = {
        let borrowed = event.as_object();
        let object = borrowed.borrow();
        match object.get("__sfResponse") {
            Some(Value::Promise(promise)) => promise.clone(),
            _ => return Outcome::AnsweredNone,
        }
    };
    let (state, value) = {
        let borrowed = response.borrow();
        (borrowed.state, borrowed.value.clone())
    };
    match state {
        PromiseState::Pending => Outcome::Pending,
        PromiseState::Rejected => Outcome::Failed(value.to_string()),
        PromiseState::Fulfilled => match read_response(it, &value) {
            Ok(caught) => Outcome::Responded(caught),
            Err(why) => Outcome::Failed(why),
        },
    }
}

/// The status, content type and bytes a response value carries.
///
/// Three shapes are real here: a `Response` the script built (`body` is its
/// string), a response `caches.match` answered (`text()` resolves to the stored
/// body), and a response the worker's own `fetch` answered (same shape). A
/// value that carries none of them is a `TypeError`, not an empty body.
fn read_response(it: &mut Interpreter, value: &Value) -> Result<Caught, String> {
    let Value::Object(object) = value else {
        return Err("TypeError: respondWith resolved with something that is not a Response".into());
    };
    let (status, body, text_fn, headers) = {
        let o = object.borrow();
        (
            o.get("status").map(|v| v.to_number()).unwrap_or(200.0) as u16,
            o.get("body").cloned(),
            o.get("text").cloned(),
            o.get("headers").cloned(),
        )
    };
    let content_type = content_type_of(it, headers.as_ref());
    if let Some(Value::String(text)) = body {
        return Ok(Caught {
            status,
            content_type,
            body: text.to_string().into_bytes(),
        });
    }
    if let Some(text_fn @ Value::Function(_)) = text_fn {
        let produced = it
            .invoke(value.clone(), text_fn, Vec::new())
            .map_err(|error| format!("TypeError: the response body could not be read ({error})"))?;
        if let Value::Promise(promise) = produced {
            let borrowed = promise.borrow();
            if borrowed.state == PromiseState::Fulfilled {
                return Ok(Caught {
                    status,
                    content_type,
                    body: borrowed.value.to_string().into_bytes(),
                });
            }
        }
    }
    Err("TypeError: the response has no readable body".to_string())
}

/// The `content-type` a response names: through `headers.get()`, through a
/// plain `{ 'content-type': … }` object, or the text default.
fn content_type_of(it: &mut Interpreter, headers: Option<&Value>) -> String {
    let Some(Value::Object(headers)) = headers else {
        return "text/plain;charset=UTF-8".to_string();
    };
    let (get, plain) = {
        let h = headers.borrow();
        (
            h.get("get").cloned(),
            h.get("content-type").cloned(),
        )
    };
    if let Some(get @ Value::Function(_)) = get {
        if let Ok(answer) = it.invoke(Value::Object(headers.clone()), get, vec![Value::string("content-type")])
        {
            if let Value::String(text) = answer {
                return text.to_string();
            }
        }
    }
    if let Some(Value::String(text)) = plain {
        return text.to_string();
    }
    "text/plain;charset=UTF-8".to_string()
}
