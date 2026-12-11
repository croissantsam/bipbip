//! `performance` and the global animation-frame hooks, installed by
//! `WebContext::install_globals`. Split out of `context/install.rs` to keep
//! every file under the size limit (`AGENTS.md` rule 6). The code is the same;
//! only where it lives changed.

use std::rc::Rc;

use swiftforge_js::{Function, Value};

use crate::context::WebContext;

impl WebContext {
    /// `requestAnimationFrame` / `cancelAnimationFrame` as globals, on the same
    /// controllable clock as the `window` methods.
    pub(crate) fn install_raf_globals(&self, global: &swiftforge_js::runtime::Env) {
        let state = self.state.clone();
        global.borrow_mut().define(
            "requestAnimationFrame".to_string(),
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                move |_i, _t, args| {
                    let cb = args.first().cloned().unwrap_or(Value::Undefined);
                    let id = state.timers.borrow_mut().schedule_raf(cb);
                    Ok(Value::Number(id as f64))
                },
            )))),
        );
        let state = self.state.clone();
        global.borrow_mut().define(
            "cancelAnimationFrame".to_string(),
            Value::Function(Rc::new(swiftforge_js::Function::Native(Box::new(
                move |_i, _t, args| {
                    let id = args.first().map(|v| v.to_number()).unwrap_or(0.0) as u64;
                    state.timers.borrow_mut().cancel_raf(id);
                    Ok(Value::Undefined)
                },
            )))),
        );
    }

    /// `performance.now()` and the mark/measure surface. The clock is the
    /// document's own start, so a page's timings match the host's paint.
    pub(crate) fn install_performance(&self, global: &swiftforge_js::runtime::Env) {
        // performance.now() + mark/measure
        let state = self.state.clone();
        let state_now = state.clone();
        let perf = Value::object();
        perf.as_object().borrow_mut().set(
            "now",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                Ok(Value::Number(
                    state_now.perf_start.elapsed().as_secs_f64() * 1000.0,
                ))
            })))),
        );
        perf.as_object().borrow_mut().set(
            "mark",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                Ok(Value::Undefined)
            })))),
        );
        perf.as_object().borrow_mut().set(
            "measure",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                Ok(Value::Undefined)
            })))),
        );
        perf.as_object().borrow_mut().set(
            "clearMarks",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                Ok(Value::Undefined)
            })))),
        );
        perf.as_object().borrow_mut().set(
            "clearMeasures",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                Ok(Value::Undefined)
            })))),
        );
        perf.as_object().borrow_mut().set(
            "getEntries",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                Ok(Value::array(Vec::new()))
            })))),
        );
        perf.as_object().borrow_mut().set(
            "getEntriesByType",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                Ok(Value::array(Vec::new()))
            })))),
        );
        perf.as_object().borrow_mut().set(
            "getEntriesByName",
            Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
                Ok(Value::array(Vec::new()))
            })))),
        );
        perf.as_object().borrow_mut().set(
            "timeOrigin",
            Value::Number(state.perf_start.elapsed().as_secs_f64() * 1000.0),
        );
        global.borrow_mut().define("performance".to_string(), perf);
    }
}
