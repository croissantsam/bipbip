//! The generator object, its `prototype` and its `next`/`return`/`throw`.

use super::*;
use super::detect::*;
use super::stmt::*;

pub(super) fn drive_coroutine(
    interp: &mut Interpreter,
    gen: Value,
    promise: Rc<RefCell<Promise>>,
    step: Result<Value>,
) -> Result<Value> {
    let result = match step {
        Err(e) => {
            let value = interp.take_error_value(&e);
            let _ = interp.reject_promise(promise.clone(), value);
            return Ok(Value::Promise(promise));
        }
        Ok(result) => result,
    };
    let (done, value) = {
        let b = result.as_object().borrow();
        (
            matches!(b.get("done"), Some(Value::Bool(true))),
            b.get("value").cloned().unwrap_or(Value::Undefined),
        )
    };
    if done {
        let _ = interp.resolve_promise(promise.clone(), value);
        return Ok(Value::Promise(promise));
    }
    // A suspension carries the awaited value in `__await`.
    let awaited = match &value {
        Value::Object(o) => o.borrow().get("__await").cloned().unwrap_or(Value::Undefined),
        _ => Value::Undefined,
    };
    let awaited_promise = match awaited {
        Value::Promise(p) => p,
        other => {
            let p = interp.new_promise();
            let _ = interp.resolve_promise(p.clone(), other);
            p
        }
    };
    let g_ok = gen.clone();
    let p_ok = promise.clone();
    let on_ok = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
        move |it, _t, a| {
            let v = a.first().cloned().unwrap_or(Value::Undefined);
            it.drive_generator(g_ok.clone(), p_ok.clone(), "next", v)
        },
    ))));
    let g_err = gen.clone();
    let p_err = promise.clone();
    let on_err = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
        move |it, _t, a| {
            let v = a.first().cloned().unwrap_or(Value::Undefined);
            it.drive_generator(g_err.clone(), p_err.clone(), "throw", v)
        },
    ))));
    let chained = interp.new_promise();
    interp.promise_then_chain(awaited_promise, on_ok, on_err, chained);
    // The body suspends and the interpreter has no job queue of its own, so a
    // promise that a timer or an animation frame settles would never resume it
    // here. Pump the host loop between suspensions, as the blocking `await`
    // path always did: `pump_event_loop` answers `None` when nothing is due or
    // the document's allowance is spent, which ends the wait. The guard stops a
    // nested async call inside a pumped callback from pumping a second loop.
    if std::env::var_os("SF_TRACE_AWAIT").is_some() {
        eprintln!(
            "await: pump_host={} pumping={} pending={}",
            interp.pump_host_on_await,
            interp.pumping_async,
            promise.borrow().state == PromiseState::Pending
        );
    }
    if !interp.pumping_async && interp.pump_host_on_await {
        interp.pumping_async = true;
        let mut guard = 0u32;
        // A `fetch` on a worker settles without a timer; this loop waits for
        // it for as long as a page would.
        let async_started = std::time::Instant::now();
        loop {
            if promise.borrow().state != PromiseState::Pending {
                break;
            }
            let _ = interp.drain_microtasks();
            if promise.borrow().state != PromiseState::Pending {
                break;
            }
            {
                let ctx = interp.ctx;
                ctx.poll_async(interp);
            }
            if promise.borrow().state != PromiseState::Pending {
                break;
            }
            match interp.ctx.pump_event_loop() {
                Some(cb) => {
                    if let Err(e) = interp.invoke(Value::Undefined, cb, Vec::new()) {
                        if interp.pending_throw.is_none() {
                            interp.pending_throw = Some(Value::string(e.to_string()));
                        }
                    }
                    let _ = interp.drain_microtasks();
                }
                None => {
                    if interp.ctx.has_async_work()
                        && async_started.elapsed() < std::time::Duration::from_secs(30)
                    {
                        // Sleep until the worker signals: no polling while a
                        // fetch is in flight.
                        interp.ctx.wait_async(std::time::Duration::from_millis(250));
                        guard += 1;
                        if guard > 100_000 {
                            break;
                        }
                        continue;
                    }
                    break;
                }
            }
            guard += 1;
            if guard > 100_000 {
                break;
            }
        }
        interp.pumping_async = false;
    }
    Ok(Value::Promise(promise))
}

pub(super) fn native(
    f: impl Fn(&mut dyn crate::runtime::native::NativeHost, Value, Vec<Value>) -> Result<Value>
        + 'static,
) -> Value {
    Value::Function(crate::runtime::gc::function(Function::Native(Box::new(f))))
}

pub(super) fn generator_prototype() -> Value {
    let existing = PROTOTYPE.with(|p| p.borrow().clone());
    if let Some(v) = existing {
        return v;
    }
    let proto = Value::object();
    {
        let mut o = proto.as_object().borrow_mut();
        o.set("next", native(|i, this, args| i.resume_generator(&this, "next", args)));
        o.set("return", native(|i, this, args| i.resume_generator(&this, "return", args)));
        o.set("throw", native(|i, this, args| i.resume_generator(&this, "throw", args)));
        // `g[Symbol.iterator]()` is the generator itself, so a generator is
        // iterable even though `for..of` only walks arrays and strings today.
        let sym = well_known_symbol("Symbol.iterator");
        let key = to_property_key(&sym);
        o.set(&key, native(|_i, this, _args| Ok(this)));
    }
    PROTOTYPE.with(|p| *p.borrow_mut() = Some(proto.clone()));
    proto
}

pub(super) fn state_for(this: &Value) -> Option<Rc<RefCell<GeneratorState>>> {
    let uid = match this {
        Value::Object(o) => o.borrow().uid,
        _ => return None,
    };
    STATES.with(|s| s.borrow().get(&uid).cloned())
}

pub(super) fn iter_result(value: Value, done: bool) -> Value {
    let o = Value::object();
    {
        let mut o = o.as_object().borrow_mut();
        o.set("value", value);
        o.set("done", Value::Bool(done));
    }
    o
}

impl<'a> Interpreter<'a> {
    /// Resume a generator for a native callback: the two calls the `native()`
    /// closures here made before the host contract (ADR 0076). The generator
    /// itself stays in this crate; only the entry point moves to the contract.
    pub(crate) fn drive_generator(
        &mut self,
        gen: Value,
        promise: Rc<RefCell<Promise>>,
        method: &str,
        arg: Value,
    ) -> Result<Value> {
        let which = match method {
            "throw" => Method::Throw,
            "return" => Method::Return,
            _ => Method::Next,
        };
        let step = generator_method(self, &gen, which, vec![arg]);
        drive_coroutine(self, gen, promise, step)
    }

    /// `next`/`return`/`throw` on a generator object, through the contract.
    pub(crate) fn resume_generator(
        &mut self,
        this: &Value,
        method: &str,
        args: Vec<Value>,
    ) -> Result<Value> {
        let which = match method {
            "throw" => Method::Throw,
            "return" => Method::Return,
            _ => Method::Next,
        };
        generator_method(self, this, which, args)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Method {
    Next,
    Return,
    Throw,
}

pub(super) fn generator_method(
    interp: &mut Interpreter,
    this: &Value,
    which: Method,
    args: Vec<Value>,
) -> Result<Value> {
    let state = state_for(this)
        .ok_or_else(|| type_error("generator method called on a non-generator"))?;
    let arg = args.into_iter().next().unwrap_or(Value::Undefined);
    let (body, env, this_v, name, module, resume, start, async_driver) = {
        let mut s = state.borrow_mut();
        if s.running {
            return Err(type_error("generator is already running"));
        }
        if s.done {
            return match which {
                Method::Next => Ok(iter_result(Value::Undefined, true)),
                Method::Return => Ok(iter_result(arg, true)),
                Method::Throw => {
                    drop(s);
                    Err(interp.throw_to_error(arg))
                }
            };
        }
        if !s.started {
            match which {
                Method::Next => {}
                Method::Return => {
                    // A generator that never started has no body to unwind:
                    // it simply completes, without running a `finally`.
                    s.done = true;
                    return Ok(iter_result(arg, true));
                }
                Method::Throw => {
                    s.done = true;
                    drop(s);
                    return Err(interp.throw_to_error(arg));
                }
            }
        }
        let start = !s.started;
        s.started = true;
        s.running = true;
        (
            s.body.clone(),
            s.env.clone(),
            s.this.clone(),
            s.name.clone(),
            s.module.clone(),
            s.resume.take(),
            start,
            s.async_driver,
        )
    };

    let prev_this = interp.this.replace(this_v.unwrap_or(Value::Undefined));
    let prev_async = interp.await_suspends;
    interp.await_suspends = async_driver;
    interp.call_stack.push((name, module));
    let flow = if start {
        if async_driver || body_has_yield(&body) {
            let k: GenSK = Rc::new(|_i| GenFlow::Return(Value::Undefined));
            let h: GenH = Rc::new(|_i, f| f);
            exec_body(interp, body, 0, env, k, h)
        } else {
            // No suspension point at all: the ordinary evaluator has the exact
            // same semantics and does not pay the continuation stack per loop
            // iteration.
            match interp.exec_body(&body, &env) {
                Ok(Completion::Return(v)) => GenFlow::Return(v),
                Ok(Completion::Throw(v)) => GenFlow::Throw(v),
                Ok(_) => GenFlow::Return(Value::Undefined),
                Err(e) => {
                    let v = interp.take_error_value(&e);
                    GenFlow::Throw(v)
                }
            }
        }
    } else {
        let r = resume.expect("suspended generator without a continuation");
        let mode = match which {
            Method::Next => ResumeMode::Next(arg),
            Method::Throw => ResumeMode::Throw(arg),
            Method::Return => ResumeMode::Return(arg),
        };
        r(interp, mode)
    };
    interp.call_stack.pop();
    interp.this = prev_this;
    interp.await_suspends = prev_async;

    let mut s = state.borrow_mut();
    s.running = false;
    match flow {
        GenFlow::Yield(v, r) => {
            s.resume = Some(r);
            Ok(iter_result(v, false))
        }
        GenFlow::Return(v) => {
            s.done = true;
            Ok(iter_result(v, true))
        }
        GenFlow::Throw(v) => {
            s.done = true;
            drop(s);
            Err(interp.throw_to_error(v))
        }
        GenFlow::Break(_) | GenFlow::Continue(_) => {
            s.done = true;
            Err(Error::new(
                "SyntaxError: break/continue escaped a generator body",
            ))
        }
    }
}
