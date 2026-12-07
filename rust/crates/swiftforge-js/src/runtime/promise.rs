//! Promise / microtask machinery.
//!
//! Split out of runtime.rs. `Interpreter` methods; `pub(crate)` so sibling
//! submodules and the parent can call them. Access the parent's private free
//! helpers, thread_locals, and `Interpreter` fields via `use crate::runtime::*`.

use std::cell::RefCell;
use std::rc::Rc;
use crate::ast::*;
use crate::error::*;
use crate::value::*;
use crate::runtime::*;

thread_local! {
    /// Monotonic id for await-debugging (SF_DEBUG_AWAIT).
    static AWAIT_ID: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

impl<'a> Interpreter<'a> {

    pub fn drain_microtasks(&mut self) -> Result<()> {
        // Bounded to avoid infinite microtask loops.
        let mut guard = 0;
        while !self.microtasks.is_empty() {
            guard += 1;
            if guard > 1_000_000 {
                return Err(Error::new("microtask limit exceeded"));
            }
            let task = self.microtasks.pop_front().expect("non-empty");
            task(self)?;
        }
        // A drained queue is a safepoint: the reactions and their values are
        // gone, so whatever they were the last reference to can be collected.
        self.gc_safepoint();
        Ok(())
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
        self.notify(promise)
    }

    pub(crate)     fn attach_reaction(
        &mut self,
        promise: Rc<RefCell<Promise>>,
        on_fulfilled: Value,
        on_rejected: Value,
    ) {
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
            _ => Ok(Value::Undefined),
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
