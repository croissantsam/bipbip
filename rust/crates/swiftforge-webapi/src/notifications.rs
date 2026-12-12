//! `Notification`: one prompt per origin, then one delivery per notification.
//!
//! The renderer cannot post a notification itself (ADR 0010). The constructor
//! raises the prompt, and a granted notification is handed to the browser once,
//! through [`PermissionHost::deliver_notification`]. The origin's answer is
//! remembered, so a page that shows ten notifications asks once and delivers
//! ten — a prompt per notification would train the user to click away.
//!
//! What a notification looks like, and whether the OS shows it at all, is the
//! shell's business. The engine reports the title and the body and nothing else.

use std::rc::Rc;

use swiftforge_js::{Function, Interpreter, Value};

use crate::context::WebState;
use crate::permissions::{
    ask, state_of, PermissionDecision, PermissionKind, Result, Settle,
};

/// Install the `Notification` constructor on the global object.
pub(crate) fn install(interp: &mut dyn swiftforge_js::NativeHost, state: &Rc<WebState>) {
    let ctor_state = state.clone();
    let shown_state = state.clone();
    let constructor = Value::Function(Rc::new(Function::Native(Box::new(
        move |it: &mut dyn swiftforge_js::NativeHost, _this: Value, args: Vec<Value>| {
            let title = args.first().map(|v| v.to_string()).unwrap_or_default();
            let body = options_field(args.get(1), "body");
            let notification = build(&title, &body);

            // The prompt carries the text to show, so a shell can display what
            // the page wants to say before the user decides.
            let detail = if body.is_empty() {
                title.clone()
            } else {
                format!("{title}\n{body}")
            };
            let target = notification.clone();
            let settle_state = shown_state.clone();
            let settle: Settle =
                Box::new(move |it: &mut dyn swiftforge_js::NativeHost, decision: &PermissionDecision| {
                    refresh_permission(it, &settle_state);
                    if !decision.granted {
                        return fire(it, &target, "onerror");
                    }
                    if let Some(host) = settle_state.permissions.borrow().host() {
                        // One delivery per notification, and only after a grant.
                        host.deliver_notification(&title, &body);
                    }
                    fire(it, &target, "onshow")
                });
            ask(&ctor_state, PermissionKind::Notifications, &detail, settle);
            Ok(notification)
        },
    ))));

    // `Notification.permission`: the origin's answer, so feature detection can
    // branch before anything asks. A function keeps its statics in the
    // interpreter's function table, not in an object.
    let permission = Value::string(state_of(&state, PermissionKind::Notifications));
    let _ = interp.set_function_property(&constructor, "permission", permission);

    let request_state = state.clone();
    let request = Value::Function(Rc::new(Function::Native(Box::new(
        move |it: &mut dyn swiftforge_js::NativeHost, _this: Value, args: Vec<Value>| {
            // The optional callback form: `requestPermission(cb)`.
            let callback = args.first().cloned().unwrap_or(Value::Null);
            let promise = it.new_promise();
            let settle_promise = promise.clone();
            let settle_state = request_state.clone();
            let settle: Settle =
                Box::new(move |it: &mut dyn swiftforge_js::NativeHost, decision: &PermissionDecision| {
                    let answer = if decision.granted {
                        "granted"
                    } else {
                        "denied"
                    };
                    refresh_permission(it, &settle_state);
                    if matches!(callback, Value::Function(_)) {
                        it.invoke(
                            Value::Undefined,
                            callback.clone(),
                            vec![Value::string(answer)],
                        )?;
                    }
                    it.resolve_promise(settle_promise, Value::string(answer))
                });
            ask(&request_state, PermissionKind::Notifications, "", settle);
            Ok(Value::Promise(promise))
        },
    ))));
    let _ = interp.set_function_property(&constructor, "requestPermission", request);

    interp
        .global()
        .borrow_mut()
        .define("Notification".to_string(), constructor);
}

/// The notification object the page gets back.
fn build(title: &str, body: &str) -> Value {
    let notification = Value::object();
    {
        let mut n = notification.as_object().borrow_mut();
        n.set("title", Value::string(title.to_string()));
        n.set("body", Value::string(body.to_string()));
        n.set("dir", Value::string("auto".to_string()));
        n.set("tag", Value::string(""));
        n.set("onclick", Value::Null);
        n.set("onshow", Value::Null);
        n.set("onerror", Value::Null);
        n.set("onclose", Value::Null);
        n.set(
            "close",
            Value::Function(Rc::new(Function::Native(Box::new(
                |_it: &mut dyn swiftforge_js::NativeHost, _this: Value, _args: Vec<Value>| Ok(Value::Undefined),
            )))),
        );
    }
    notification
}

/// One field of the options object, when the page passed one.
fn options_field(options: Option<&Value>, name: &str) -> String {
    match options.and_then(|options| match options {
        Value::Object(o) => o.borrow().get(name).cloned(),
        _ => None,
    }) {
        Some(value) => value.to_string(),
        None => String::new(),
    }
}

/// Invoke one notification event handler when the page set one.
fn fire(it: &mut dyn swiftforge_js::NativeHost, notification: &Value, handler: &str) -> Result<()> {
    let callback = notification.as_object().borrow().get(handler).cloned();
    let Some(Value::Function(callback)) = callback else {
        return Ok(());
    };
    let event = Value::object();
    {
        let mut e = event.as_object().borrow_mut();
        e.set("type", Value::string(handler.trim_start_matches("on").to_string()));
        e.set("target", notification.clone());
    }
    it.invoke(notification.clone(), Value::Function(callback), vec![event])
        .map(|_| ())
}

/// `Notification.permission` follows the origin's answer, so a page that reads
/// it after the prompt sees the new value.
fn refresh_permission(it: &mut dyn swiftforge_js::NativeHost, state: &Rc<WebState>) {
    let constructor = it.global().borrow().get("Notification");
    let Some(constructor) = constructor else {
        return;
    };
    let _ = it.set_function_property(
        &constructor,
        "permission",
        Value::string(state_of(state, PermissionKind::Notifications)),
    );
}
