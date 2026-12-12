//! `navigator.geolocation`: a fix the host measured, behind the permission
//! prompt in [`crate::permissions`].
//!
//! The renderer has no location source of its own (ADR 0010): it asks, and the
//! browser answers with a fix — or with a refusal, which never touches the
//! device at all.
//!
//! A watch asks once. The engine has no continuous position source, and
//! pretending to poll one would report a fix nobody measured; `watchPosition`
//! therefore delivers one position and then stays quiet until a host can push
//! new fixes. That is a gap, not a shortcut: it is stated here and in the
//! stream's report.

use std::rc::Rc;

use swiftforge_js::{Function, Interpreter, Value};

use crate::context::WebState;
use crate::permissions::{
    ask, Result, Settle, PermissionDecision, PermissionKind,
};

/// Install `navigator.geolocation`.
pub(crate) fn install(navigator: &Value, state: &Rc<WebState>) {
    let geolocation = Value::object();

    let st = state.clone();
    geolocation.as_object().borrow_mut().set(
        "getCurrentPosition",
        Value::Function(Rc::new(Function::Native(Box::new(
            move |_it: &mut dyn swiftforge_js::NativeHost, _this: Value, args: Vec<Value>| {
                request(&st, &args);
                Ok(Value::Undefined)
            },
        )))),
    );

    let st = state.clone();
    geolocation.as_object().borrow_mut().set(
        "watchPosition",
        Value::Function(Rc::new(Function::Native(Box::new(
            move |_it: &mut dyn swiftforge_js::NativeHost, _this: Value, args: Vec<Value>| {
                // One fix, then quiet: see this module's header.
                request(&st, &args);
                Ok(Value::Number(1.0))
            },
        )))),
    );

    geolocation.as_object().borrow_mut().set(
        "clearWatch",
        Value::Function(Rc::new(Function::Native(Box::new(
            |_it: &mut dyn swiftforge_js::NativeHost, _this: Value, _args: Vec<Value>| Ok(Value::Undefined),
        )))),
    );

    navigator
        .as_object()
        .borrow_mut()
        .set("geolocation", geolocation);
}

/// Turn a `getCurrentPosition`/`watchPosition` call into a permission request.
fn request(state: &Rc<WebState>, args: &[Value]) {
    let on_success = args.first().cloned().unwrap_or(Value::Null);
    let on_error = args.get(1).cloned().unwrap_or(Value::Null);
    let started = state.perf_start.elapsed().as_millis() as f64;
    let settle: Settle = Box::new(move |it: &mut dyn swiftforge_js::NativeHost, decision: &PermissionDecision| {
        match (decision.granted, decision.position) {
            (true, Some(fix)) => call(it, on_success, vec![position_object(fix, started)]),
            // Allowed, but no fix to report: the page must hear "unavailable",
            // not "denied" — the user said yes and the device had nothing.
            (true, None) => call(
                it,
                on_error,
                vec![error_object(
                    2,
                    "position unavailable: the browser has no fix to report",
                )],
            ),
            (false, _) => {
                let message = if decision.message.is_empty() {
                    "the user denied the position request".to_string()
                } else {
                    decision.message.clone()
                };
                call(it, on_error, vec![error_object(1, &message)])
            }
        }
    });
    ask(state, PermissionKind::Geolocation, "", settle);
}

/// Invoke a page callback when it is a function; a watched page that passed
/// only one callback is not an error.
fn call(it: &mut dyn swiftforge_js::NativeHost, callback: Value, args: Vec<Value>) -> Result<()> {
    if matches!(callback, Value::Function(_)) {
        it.invoke(Value::Undefined, callback, args)?;
    }
    Ok(())
}

/// A `GeolocationPosition`: `coords` plus the time the fix was taken.
fn position_object(fix: crate::permissions::HostPosition, timestamp: f64) -> Value {
    let coords = Value::object();
    {
        let mut c = coords.as_object().borrow_mut();
        c.set("latitude", Value::Number(fix.latitude));
        c.set("longitude", Value::Number(fix.longitude));
        c.set("accuracy", Value::Number(fix.accuracy));
        // The host reports no heading, altitude or speed; a browser reports
        // `null` for what the device cannot measure.
        c.set("altitude", Value::Null);
        c.set("altitudeAccuracy", Value::Null);
        c.set("heading", Value::Null);
        c.set("speed", Value::Null);
    }
    let position = Value::object();
    {
        let mut p = position.as_object().borrow_mut();
        p.set("coords", coords);
        p.set("timestamp", Value::Number(timestamp));
    }
    position
}

/// A `GeolocationPositionError`: the code a page branches on, and the message.
fn error_object(code: i64, message: &str) -> Value {
    let error = Value::object();
    {
        let mut e = error.as_object().borrow_mut();
        e.set("code", Value::Number(code as f64));
        e.set("message", Value::string(message.to_string()));
        // The constants live on the error itself, as a browser defines them.
        e.set("PERMISSION_DENIED", Value::Number(1.0));
        e.set("POSITION_UNAVAILABLE", Value::Number(2.0));
        e.set("TIMEOUT", Value::Number(3.0));
    }
    error
}
