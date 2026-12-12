//! `navigator.clipboard`: the host's clipboard, behind the permission prompt.
//!
//! A read is granted with the text the host had on the clipboard, so the page
//! never reaches the pasteboard itself. A write carries its text in the prompt's
//! [`PermissionRequest::detail`]: a host that allows it stores that text, and a
//! host that refuses stores nothing.
//!
//! Only the two async methods a page actually uses are here — `readText` and
//! `writeText`. The rich `read`/`write` forms (`ClipboardItem`, images) are not
//! implemented, and a page that calls them gets `undefined` from this object,
//! which is the same `TypeError` a browser without them raises.

use std::rc::Rc;

use swiftforge_js::{Function, Interpreter, Value};

use crate::context::WebState;
use crate::permissions::{ask, PermissionDecision, PermissionKind, Settle};

/// Install `navigator.clipboard`.
pub(crate) fn install(navigator: &Value, state: &Rc<WebState>) {
    let clipboard = Value::object();

    let st = state.clone();
    clipboard.as_object().borrow_mut().set(
        "readText",
        Value::Function(Rc::new(Function::Native(Box::new(
            move |it: &mut dyn swiftforge_js::NativeHost, _this: Value, _args: Vec<Value>| {
                let promise = it.new_promise();
                let settle_promise = promise.clone();
                let settle: Settle =
                    Box::new(move |it: &mut dyn swiftforge_js::NativeHost, decision: &PermissionDecision| {
                        if decision.granted {
                            // Granted, but a host with nothing to read is an
                            // empty clipboard, not a refusal.
                            let text = decision.text.clone().unwrap_or_default();
                            return it.resolve_promise(settle_promise, Value::string(text));
                        }
                        it.reject_promise(
                            settle_promise,
                            Value::string(format!(
                                "NotAllowedError: {}",
                                refusal(&decision.message)
                            )),
                        )
                    });
                ask(&st, PermissionKind::ClipboardRead, "", settle);
                Ok(Value::Promise(promise))
            },
        )))),
    );

    let st = state.clone();
    clipboard.as_object().borrow_mut().set(
        "writeText",
        Value::Function(Rc::new(Function::Native(Box::new(
            move |it: &mut dyn swiftforge_js::NativeHost, _this: Value, args: Vec<Value>| {
                let text = args.first().map(|v| v.to_string()).unwrap_or_default();
                let promise = it.new_promise();
                let settle_promise = promise.clone();
                let written = text.clone();
                let settle: Settle =
                    Box::new(move |it: &mut dyn swiftforge_js::NativeHost, decision: &PermissionDecision| {
                        if decision.granted {
                            return it.resolve_promise(settle_promise, Value::Undefined);
                        }
                        it.reject_promise(
                            settle_promise,
                            Value::string(format!(
                                "NotAllowedError: {}",
                                refusal(&decision.message)
                            )),
                        )
                    });
                // The text travels in the prompt so the host can store it when
                // it allows the write; the engine keeps no clipboard.
                ask(&st, PermissionKind::ClipboardWrite, &written, settle);
                Ok(Value::Promise(promise))
            },
        )))),
    );

    navigator
        .as_object()
        .borrow_mut()
        .set("clipboard", clipboard);
}

/// The message a refused clipboard call rejects with.
fn refusal(message: &str) -> &str {
    if message.is_empty() {
        "the user denied clipboard access"
    } else {
        message
    }
}
