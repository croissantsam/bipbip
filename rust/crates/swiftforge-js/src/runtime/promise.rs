//! Promise / microtask machinery.
//!
//! Split out of runtime.rs. `Interpreter` methods; `pub(crate)` so sibling
//! submodules and the parent can call them. Access the parent's private free
//! helpers, thread_locals, and `Interpreter` fields via `use crate::runtime::*`.
thread_local! {
    /// Promises that rejected with no handler attached, checked again when the
    /// microtask queue drains.
    static UNHANDLED: std::cell::RefCell<Vec<Rc<RefCell<Promise>>>> =
        std::cell::RefCell::new(Vec::new());
}


use std::cell::RefCell;
use std::rc::Rc;
use crate::ast::*;
use crate::value::*;
use crate::runtime::*;

thread_local! {
    /// Monotonic id for await-debugging (SF_DEBUG_AWAIT).
    static AWAIT_ID: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

impl<'a> Interpreter<'a> {

    /// The current JavaScript call depth: zero at the host boundary, between
    /// tasks.
    pub fn call_depth(&self) -> usize {
        self.depth
    }

    pub fn drain_microtasks(&mut self) -> Result<()> {
        // Bounded to avoid infinite microtask loops.
        let mut guard = 0;
        // A throw out of a microtask has no script left to catch it: the host is
        // told, the queue keeps draining (as a browser does), and the first
        // error is still returned to a caller that asked for it.
        let mut first_err: Option<Error> = None;
        while !self.microtasks.is_empty() {
            guard += 1;
            if guard > 1_000_000 {
                return Err(Error::new("microtask limit exceeded"));
            }
            // A host that draws frames gives the queue a real-time slice, so a
            // chain that resumes and awaits again does not hold the frame: the
            // rest of it runs at the frames after this one.
            if let Some(deadline) = self.microtask_deadline {
                if std::time::Instant::now() >= deadline {
                    break;
                }
            }
            let task = self.microtasks.pop_front().expect("non-empty");
            if let Err(e) = task(self) {
                self.ctx.report_error(&e.to_string());
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
        }
        // A drained queue is a safepoint: the reactions and their values are
        // gone, so whatever they were the last reference to can be collected.
        self.gc_safepoint();
        // The host may have deferred work for this point (custom elements that
        // a render inserted). It drains again itself; the flag keeps that one
        // level from re-entering this call forever.
        if !self.settling_host {
            self.settling_host = true;
            let ctx = self.ctx;
            ctx.settle_host(self);
            self.settling_host = false;
        }
        self.report_unhandled_rejections();
        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    /// Tell the host about rejections nothing ever handled, once each, at the
    /// point the queue drains. A browser reports these to the console and to
    /// `unhandledrejection`; a silent drop is how an app's failed bootstrap
    /// used to look like a page that simply never renders.
    fn report_unhandled_rejections(&mut self) {
        let pending = UNHANDLED.with(|u| std::mem::take(&mut *u.borrow_mut()));
        for p in pending {
            let message = {
                let mut b = p.borrow_mut();
                if b.state != PromiseState::Rejected || b.reported || !b.reactions.is_empty() {
                    continue;
                }
                b.reported = true;
                describe_reason(&b.value)
            };
            self.ctx.report_error(&format!("Uncaught (in promise) {message}"));
        }
    }

    pub(crate)     fn enqueue(&mut self, task: Microtask) {
        self.microtasks.push_back(task);
    }

    pub fn new_promise(&self) -> Rc<RefCell<Promise>> {
        crate::runtime::gc::promise(Promise::pending())
    }

    pub fn resolve_promise(&mut self, promise: Rc<RefCell<Promise>>, value: Value) -> Result<()> {
        // Already settled?
        if promise.borrow().state != PromiseState::Pending {
            return Ok(());
        }
        // Adopt a thenable. Register a reaction on the inner promise so the
        // adoption resumes when it settles — checking once in a microtask left
        // async functions that `return anotherPromise` pending forever.
        if let Value::Promise(inner) = &value {
            let inner = inner.clone();
            if Rc::ptr_eq(&promise, &inner) {
                // Self-resolution; reject with a TypeError-like error.
                promise.borrow_mut().state = PromiseState::Rejected;
                promise.borrow_mut().value = Value::string("TypeError: chained cycle");
                return self.notify(promise);
            }
            let (state, val) = {
                let p = inner.borrow();
                (p.state, p.value.clone())
            };
            match state {
                PromiseState::Fulfilled => return self.resolve_promise(promise, val),
                PromiseState::Rejected => {
                    promise.borrow_mut().state = PromiseState::Rejected;
                    promise.borrow_mut().value = val;
                    if promise.borrow().reactions.is_empty() {
                        UNHANDLED.with(|u| u.borrow_mut().push(promise.clone()));
                    }
                    return self.notify(promise);
                }
                PromiseState::Pending => {
                    let p_ok = promise.clone();
                    let on_fulfilled = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                        move |it, _t, a| {
                            let v = a.first().cloned().unwrap_or(Value::Undefined);
                            it.resolve_promise(p_ok.clone(), v).map(|_| Value::Undefined)
                        },
                    ))));
                    let p_err = promise.clone();
                    let on_rejected = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                        move |it, _t, a| {
                            let v = a.first().cloned().unwrap_or(Value::Undefined);
                            it.reject_promise(p_err.clone(), v).map(|_| Value::Undefined)
                        },
                    ))));
                    inner
                        .borrow_mut()
                        .reactions
                        .push((on_fulfilled, on_rejected, None));
                }
            }
            return Ok(());
        }
        promise.borrow_mut().state = PromiseState::Fulfilled;
        promise.borrow_mut().value = value;
        self.notify(promise)
    }

    pub fn reject_promise(&mut self, promise: Rc<RefCell<Promise>>, value: Value) -> Result<()> {
        if promise.borrow().state != PromiseState::Pending {
            return Ok(());
        }
        if crate::debug_flag!("SF_DEBUG_REJECT") && matches!(value, Value::Undefined | Value::Null) {
            let stack = self.stack_trace(12);
            eprintln!("REJECT value={} stack=[{}]", value.to_string(), stack);
        }
        promise.borrow_mut().state = PromiseState::Rejected;
        promise.borrow_mut().value = value;
        if promise.borrow().reactions.is_empty() {
            UNHANDLED.with(|u| u.borrow_mut().push(promise.clone()));
        }
        self.notify(promise)
    }

    pub(crate)     fn attach_reaction(
        &mut self,
        promise: Rc<RefCell<Promise>>,
        on_fulfilled: Value,
        on_rejected: Value,
    ) {
        promise.borrow_mut().reported = true;
        let (state, value) = {
            let p = promise.borrow();
            (p.state, p.value.clone())
        };
        match state {
            PromiseState::Pending => promise
                .borrow_mut()
                .reactions
                .push((on_fulfilled, on_rejected, None)),
            PromiseState::Fulfilled | PromiseState::Rejected => {
                let handler = if state == PromiseState::Fulfilled {
                    on_fulfilled
                } else {
                    on_rejected
                };
                self.enqueue(Box::new(move |it| {
                    it.invoke(Value::Undefined, handler, vec![value])?;
                    Ok(())
                }));
            }
        }
    }

    pub(crate)     fn notify(&mut self, promise: Rc<RefCell<Promise>>) -> Result<()> {
        let (state, value, reactions) = {
            let mut p = promise.borrow_mut();
            (
                p.state,
                p.value.clone(),
                std::mem::take(&mut p.reactions),
            )
        };
        for (on_fulfilled, on_rejected, chained) in reactions {
            let handler = match state {
                PromiseState::Fulfilled => on_fulfilled,
                PromiseState::Rejected => on_rejected,
                PromiseState::Pending => continue,
            };
            let value = value.clone();
            self.enqueue(Box::new(move |it| {
                // Settle the chained promise (if any) based on the handler.
                let chained = chained.clone().filter(|c| matches!(c, Value::Promise(_)));
                if matches!(handler, Value::Undefined) {
                    // Pass-through: propagate settlement to chained.
                    if let Some(Value::Promise(ch)) = chained {
                        return match state {
                            PromiseState::Fulfilled => it.resolve_promise(ch, value),
                            PromiseState::Rejected => it.reject_promise(ch, value),
                            PromiseState::Pending => Ok(()),
                        };
                    }
                    return Ok(());
                }
                let target = chained.and_then(|c| match c {
                    Value::Promise(p) => Some(p),
                    _ => None,
                });
                match it.invoke(value.clone(), handler, vec![value]) {
                    Ok(result) => match target {
                        Some(ch) => it.resolve_promise(ch, result),
                        None => Ok(()),
                    },
                    Err(e) => {
                        let ev = it.take_error_value(&e);
                        match target {
                            Some(ch) => it.reject_promise(ch, ev),
                            None => Ok(()),
                        }
                    }
                }
            }));
        }
        Ok(())
    }

    pub(crate)     fn promise_member(&mut self, p: &Rc<RefCell<Promise>>, key: &str) -> Result<Value> {
        if let Some(v) = p.borrow().props.get(key) {
            return Ok(v.clone());
        }
        let p = p.clone();
        match key {
            "then" => Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                move |it, _this, args| {
                    let on_f = args.first().cloned().unwrap_or(Value::Undefined);
                    let on_r = args.get(1).cloned().unwrap_or(Value::Undefined);
                    let chained = it.new_promise();
                    it.promise_then_chain(p.clone(), on_f, on_r, chained.clone());
                    Ok(Value::Promise(chained))
                },
            ))))),
            "catch" => Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                move |it, _this, args| {
                    let on_r = args.first().cloned().unwrap_or(Value::Undefined);
                    let chained = it.new_promise();
                    it.promise_then_chain(p.clone(), Value::Undefined, on_r, chained.clone());
                    Ok(Value::Promise(chained))
                },
            ))))),
            // Promise.prototype.finally: call onFinally when the promise settles,
            // then settle the chained promise with the original outcome (unless
            // onFinally throws).
            "finally" => Ok(Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                move |it, _this, args| {
                    let on_finally = args.first().cloned().unwrap_or(Value::Undefined);
                    let chained = it.new_promise();
                    let p_clone = p.clone();
                    let chained_clone_f = chained.clone();
                    let chained_clone_r = chained.clone();
                    let on_finally_f = on_finally.clone();
                    let on_finally_r = on_finally;
                    let on_f = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                        move |it2, _t, args| {
                            let v = args.first().cloned().unwrap_or(Value::Undefined);
                            let result = it2.invoke(Value::Undefined, on_finally_f.clone(), Vec::new());
                            match result {
                                Ok(_) => { let _ = it2.resolve_promise(chained_clone_f.clone(), v); }
                                Err(e) => {
                                    let ev = it2.take_error_value(&e);
                                    let _ = it2.reject_promise(chained_clone_f.clone(), ev);
                                }
                            }
                            Ok(Value::Undefined)
                        },
                    ))));
                    let on_r = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
                        move |it2, _t, args| {
                            let v = args.first().cloned().unwrap_or(Value::Undefined);
                            let result = it2.invoke(Value::Undefined, on_finally_r.clone(), Vec::new());
                            match result {
                                Ok(_) => { let _ = it2.reject_promise(chained_clone_r.clone(), v); }
                                Err(e) => {
                                    let ev = it2.take_error_value(&e);
                                    let _ = it2.reject_promise(chained_clone_r.clone(), ev);
                                }
                            }
                            Ok(Value::Undefined)
                        },
                    ))));
                    it.promise_then_chain(p_clone, on_f, on_r, chained.clone());
                    Ok(Value::Promise(chained))
                },
            ))))),
            // Everything else (`constructor`, symbols) lives on the intrinsic
            // `Promise.prototype`.
            _ => {
                let Some(ctor) = self.global.borrow().get("Promise") else {
                    return Ok(Value::Undefined);
                };
                match self.ctor_prototype(&ctor) {
                    Some(proto) => self.get_member(&proto, key),
                    None => Ok(Value::Undefined),
                }
            }
        }
    }

    pub(crate)     fn promise_then_chain(
        &mut self,
        p: Rc<RefCell<Promise>>,
        on_f: Value,
        on_r: Value,
        chained: Rc<RefCell<Promise>>,
    ) {
        let state = p.borrow().state;
        let chained_val = Value::Promise(chained.clone());
        match state {
            PromiseState::Pending => {
                p.borrow_mut()
                    .reactions
                    .push((on_f, on_r, Some(chained_val)));
            }
            PromiseState::Fulfilled | PromiseState::Rejected => {
                let value = p.borrow().value.clone();
                let handler = if state == PromiseState::Fulfilled {
                    on_f
                } else {
                    on_r
                };
                self.enqueue(Box::new(move |it| {
                    it.run_reaction(state, handler, value, chained);
                    Ok(())
                }));
            }
        }
    }

    pub(crate)     fn run_reaction(&mut self, state: PromiseState, handler: Value, value: Value, chained: Rc<RefCell<Promise>>) {
        if matches!(handler, Value::Undefined) {
            // Pass-through: propagate value/rejection.
            match state {
                PromiseState::Fulfilled => { let _ = self.resolve_promise(chained, value); }
                PromiseState::Rejected => { let _ = self.reject_promise(chained, value); }
                PromiseState::Pending => {}
            }
            return;
        }
        match self.invoke(value.clone(), handler, vec![value]) {
            Ok(result) => {
                let _ = self.resolve_promise(chained, result);
            }
            Err(e) => {
                let ev = self.take_error_value(&e);
                let _ = self.reject_promise(chained, ev);
            }
        }
    }

    pub(crate)     fn await_value(&mut self, v: Value) -> Result<Value> {
        let dbg = crate::debug_flag!("SF_DEBUG_AWAIT");
        let await_id = if dbg {
            let id = AWAIT_ID.with(|c| {
                let n = c.get() + 1;
                c.set(n);
                n
            });
            if let Value::Promise(p) = &v {
                let stack = self.stack_trace(8);
                eprintln!("AWAIT#{id} enter state={:?} mod={:?} off={} stack=[{}]", p.borrow().state, self.current_module, self.last_call_offset, stack);
            }
            Some(id)
        } else {
            None
        };
        match v {
            Value::Promise(p) => {
                let mut guard = 0;
                // A `fetch` runs on a worker, so this loop may wait for real
                // work with no timer to pump. The bound is a page's patience,
                // not a request deadline: the transport has its own.
                let async_started = std::time::Instant::now();
                loop {
                    // Run only as many microtasks as this promise needs to
                    // settle. Draining the whole queue here executes unrelated
                    // continuations — React's scheduler among them — in the
                    // middle of a live JS stack, which re-enters their work
                    // loops ("Should not already be working", error #327).
                    let mut steps = 0u32;
                    while p.borrow().state == PromiseState::Pending
                        && !self.microtasks.is_empty()
                        && steps < 100_000
                    {
                        steps += 1;
                        let task = self.microtasks.pop_front().expect("non-empty");
                        task(self)?;
                    }
                    let state = p.borrow().state;
                    let inner = p.borrow().value.clone();
                    match state {
                        PromiseState::Fulfilled => {
                            if let Some(id) = await_id {
                                eprintln!("AWAIT#{id} fulfilled off={}", self.last_call_offset);
                            }
                            return Ok(inner);
                        }
                        PromiseState::Rejected => {
                            // Surface as a JS throw so the enclosing
                            // try/catch (Promise.race timeouts, etc.) works.
                            if let Some(id) = await_id {
                                let reason = if let Value::Object(o) = &inner {
                                    let b = o.borrow();
                                    b.get("message").map(|m| m.to_string()).unwrap_or_else(|| inner.to_string())
                                } else {
                                    inner.to_string()
                                };
                                eprintln!("AWAIT#{id} REJECTED reason={:?} mod={:?}", reason, self.current_module);
                            }
                            self.pending_throw = Some(inner);
                            return Ok(Value::Undefined);
                        }
                        PromiseState::Pending => {
                            guard += 1;
                            if guard > 100_000 {
                                if let Some(id) = await_id {
                                    eprintln!("AWAIT#{id} give-up (guard) off={}", self.last_call_offset);
                                }
                                return Ok(Value::Undefined);
                            }
                            // A host request settles without a timer: take
                            // whatever answered while this loop ran.
                            {
                                let ctx = self.ctx;
                                ctx.poll_async(self);
                                if p.borrow().state != PromiseState::Pending {
                                    continue;
                                }
                            }
                            // Drive the host loop (timers/rAF) to settle it.
                            match self.ctx.pump_event_loop() {
                                Some(cb) => {
                                    if let Err(e) = self.invoke(Value::Undefined, cb, Vec::new()) {
                                        // An uncaught error in a pumped timer/rAF
                                        // callback must not silently break the
                                        // await chain; surface it as a JS throw.
                                        if self.pending_throw.is_none() {
                                            self.pending_throw = Some(Value::string(e.to_string()));
                                        }
                                    }
                                }
                                None => {
                                    // A request still on a worker is not a
                                    // timer, but it is work: wait for it.
                                    if self.ctx.has_async_work()
                                        && async_started.elapsed()
                                            < std::time::Duration::from_secs(30)
                                    {
                                        // Sleep until the worker signals: no
                                        // polling while a fetch is in flight.
                                        self.ctx.wait_async(std::time::Duration::from_millis(250));
                                        continue;
                                    }
                                    if let Some(id) = await_id {
                                        eprintln!("AWAIT#{id} give-up (no events) off={}", self.last_call_offset);
                                    }
                                    return Ok(Value::Undefined);
                                }
                            }
                        }
                    }
                }
            }
            other => Ok(other),
        }
    }
}

/// The text of a rejection reason: an Error's stack, its message, or the value.
fn describe_reason(v: &Value) -> String {
    if let Value::Object(o) = v {
        let o = o.borrow();
        for key in ["stack", "message"] {
            if let Some(Value::String(s)) = o.get(key) {
                return s.to_string();
            }
        }
    }
    v.to_string()
}
