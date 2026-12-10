//! Resumable generators (`function*` / `yield`).
//!
//! A generator body runs in a continuation-passing interpreter: every
//! statement and expression continuation is a closure, so `yield` can hand a
//! value back to the caller and the continuation kept on the generator object
//! resumes exactly where the body stopped. Sub-expressions that contain no
//! `yield` still go through the normal evaluator, so operators, calls and
//! built-ins keep their one implementation.
//!
//! The lazy contract is real: calling a `function*` only builds the call frame
//! (parameters bound, declarations hoisted) and returns an object; the first
//! `.next()` is what starts the body.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use crate::ast::*;
use crate::error::{Error, Result};
use crate::runtime::*;
use crate::runtime::objects::{mark_regexp_literal, operator_operands, unboxed};
use crate::value::*;

/// What the caller hands back to a suspended generator.
pub(crate) enum ResumeMode {
    Next(Value),
    Throw(Value),
    Return(Value),
}

/// The continuation stored at a suspension point. One-shot: a resume either
/// suspends again (storing a fresh continuation) or completes.
pub(crate) type GenResume = Box<dyn FnOnce(&mut Interpreter, ResumeMode) -> GenFlow>;

/// How a generator body stopped: a suspension, or an abrupt completion that
/// unwinds towards the caller (and through any `finally` on the way).
pub(crate) enum GenFlow {
    Yield(Value, GenResume),
    Return(Value),
    Throw(Value),
    Break(Option<String>),
    Continue(Option<String>),
}

/// Normal continuation of an expression (receives its value).
type GenK = Rc<dyn Fn(&mut Interpreter, Value) -> GenFlow>;
/// Normal continuation of a statement.
type GenSK = Rc<dyn Fn(&mut Interpreter) -> GenFlow>;
/// Abrupt-completion handler (`return`/`throw`/`break`/`continue`).
type GenH = Rc<dyn Fn(&mut Interpreter, GenFlow) -> GenFlow>;
/// Continuation receiving an evaluated argument list.
type GenArgsK = Rc<dyn Fn(&mut Interpreter, Vec<Value>) -> GenFlow>;

pub(crate) struct GeneratorState {
    body: Rc<Vec<Stmt>>,
    env: Env,
    this: Option<Value>,
    name: Option<Rc<str>>,
    module: Option<Rc<str>>,
    started: bool,
    done: bool,
    running: bool,
    resume: Option<GenResume>,
    /// This body is an async function driven as a coroutine: each `await`
    /// suspends it instead of blocking the whole interpreter.
    async_driver: bool,
}

thread_local! {
    /// Generator objects are ordinary objects; their Rust state is keyed by the
    /// object's `uid` (stable, unlike an address the allocator can recycle).
    static STATES: RefCell<HashMap<u64, Rc<RefCell<GeneratorState>>>> =
        RefCell::new(HashMap::new());
    /// `Generator.prototype`, shared by every generator object.
    static PROTOTYPE: RefCell<Option<Value>> = RefCell::new(None);
}

/// Build the generator object for a call of a `function*`.
///
/// Parameters are bound and the body's `var`/function declarations are hoisted
/// now — calling a generator does run that much, as the spec requires — but no
/// statement of the body is executed until the first `.next()`.
/// Drive an async function body as a coroutine: each `await` suspends it and a
/// microtask resumes it when the awaited promise settles. This is what a real
/// `await` on a promise that only settles later needs — blocking the
/// interpreter there deadlocks, because the resolver runs after the call
/// returns.
pub(crate) fn create_coroutine(
    interp: &mut Interpreter,
    name: Option<Rc<str>>,
    params: Rc<Vec<String>>,
    body: Rc<Vec<Stmt>>,
    closure: Env,
    this: Value,
    args: Vec<Value>,
) -> Result<Value> {
    let gen = create_generator(interp, name, params, body, closure, this, args)?;
    if let Some(state) = state_for(&gen) {
        state.borrow_mut().async_driver = true;
    }
    let promise = interp.new_promise();
    let step = generator_method(interp, &gen, Method::Next, Vec::new());
    drive_coroutine(interp, gen, promise, step)
}

/// Resume a coroutine after each suspension until its body completes, then
/// settle the promise it returned.
fn drive_coroutine(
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
        move |it: &mut Interpreter, _t, a| {
            let v = a.first().cloned().unwrap_or(Value::Undefined);
            let step = generator_method(it, &g_ok, Method::Next, vec![v]);
            drive_coroutine(it, g_ok.clone(), p_ok.clone(), step)
        },
    ))));
    let g_err = gen.clone();
    let p_err = promise.clone();
    let on_err = Value::Function(crate::runtime::gc::function(Function::Native(Box::new(
        move |it: &mut Interpreter, _t, a| {
            let v = a.first().cloned().unwrap_or(Value::Undefined);
            let step = generator_method(it, &g_err, Method::Throw, vec![v]);
            drive_coroutine(it, g_err.clone(), p_err.clone(), step)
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
        loop {
            if promise.borrow().state != PromiseState::Pending {
                break;
            }
            let _ = interp.drain_microtasks();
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
                None => break,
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

pub(crate) fn create_generator(
    interp: &mut Interpreter,
    name: Option<Rc<str>>,
    params: Rc<Vec<String>>,
    body: Rc<Vec<Stmt>>,
    closure: Env,
    this: Value,
    args: Vec<Value>,
) -> Result<Value> {
    let env = Scope::with_capacity(params.len(), Some(closure));
    {
        let mut scope = env.borrow_mut();
        for (i, p) in params.iter().enumerate() {
            scope.define(p.clone(), args.get(i).cloned().unwrap_or(Value::Undefined));
        }
        scope.set_arguments(args);
    }
    interp.hoist(&body, &env);
    let state = GeneratorState {
        body,
        env,
        this: Some(this),
        name,
        module: interp.current_module_rc.clone(),
        started: false,
        done: false,
        running: false,
        resume: None,
        async_driver: false,
    };
    let obj = Value::Object(crate::runtime::gc::object(Object::new("Generator")));
    let uid = obj.as_object().borrow().uid;
    obj.as_object().borrow_mut().proto = Some(generator_prototype());
    STATES.with(|s| s.borrow_mut().insert(uid, Rc::new(RefCell::new(state))));
    Ok(obj)
}

fn native(
    f: impl Fn(&mut Interpreter, Value, Vec<Value>) -> Result<Value> + 'static,
) -> Value {
    Value::Function(crate::runtime::gc::function(Function::Native(Box::new(f))))
}

fn generator_prototype() -> Value {
    let existing = PROTOTYPE.with(|p| p.borrow().clone());
    if let Some(v) = existing {
        return v;
    }
    let proto = Value::object();
    {
        let mut o = proto.as_object().borrow_mut();
        o.set("next", native(|i, this, args| generator_method(i, &this, Method::Next, args)));
        o.set("return", native(|i, this, args| generator_method(i, &this, Method::Return, args)));
        o.set("throw", native(|i, this, args| generator_method(i, &this, Method::Throw, args)));
        // `g[Symbol.iterator]()` is the generator itself, so a generator is
        // iterable even though `for..of` only walks arrays and strings today.
        let sym = well_known_symbol("Symbol.iterator");
        let key = to_property_key(&sym);
        o.set(&key, native(|_i, this, _args| Ok(this)));
    }
    PROTOTYPE.with(|p| *p.borrow_mut() = Some(proto.clone()));
    proto
}

fn state_for(this: &Value) -> Option<Rc<RefCell<GeneratorState>>> {
    let uid = match this {
        Value::Object(o) => o.borrow().uid,
        _ => return None,
    };
    STATES.with(|s| s.borrow().get(&uid).cloned())
}

fn iter_result(value: Value, done: bool) -> Value {
    let o = Value::object();
    {
        let mut o = o.as_object().borrow_mut();
        o.set("value", value);
        o.set("done", Value::Bool(done));
    }
    o
}

#[derive(Clone, Copy, PartialEq)]
enum Method {
    Next,
    Return,
    Throw,
}

fn generator_method(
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

// ----- Statement execution -----

fn exec_body(
    interp: &mut Interpreter,
    body: Rc<Vec<Stmt>>,
    idx: usize,
    env: Env,
    k: GenSK,
    h: GenH,
) -> GenFlow {
    if idx >= body.len() {
        return k(interp);
    }
    let stmt = body[idx].clone();
    let env2 = env.clone();
    let k_rest = k.clone();
    let h_rest = h.clone();
    let k2 = Rc::new(move |it: &mut Interpreter| {
        exec_body(it, body.clone(), idx + 1, env2.clone(), k_rest.clone(), h_rest.clone())
    });
    exec_stmt(interp, &stmt, &env, k2, h)
}

fn exec_stmt(interp: &mut Interpreter, stmt: &Stmt, env: &Env, k: GenSK, h: GenH) -> GenFlow {
    match stmt {
        Stmt::Empty => k(interp),
        Stmt::Expr(e) => {
            let k2 = k.clone();
            eval_yieldable(
                interp,
                e,
                env,
                Rc::new(move |it: &mut Interpreter, v| {
                    it.set_last(v);
                    k2(it)
                }),
                h,
            )
        }
        Stmt::VarDecl { name, init, kind } => {
            let name = name.clone();
            let kind = *kind;
            let env2 = env.clone();
            match init {
                Some(e) => {
                    let k2 = k.clone();
                    eval_yieldable(
                        interp,
                        e,
                        env,
                        Rc::new(move |it: &mut Interpreter, v| {
                            define_decl(&env2, &name, kind, v);
                            k2(it)
                        }),
                        h,
                    )
                }
                None if kind == VarKind::Var => {
                    // `var x;` does not assign; the hoisted binding keeps its
                    // value (see `exec_stmt`).
                    k(interp)
                }
                None => {
                    define_decl(env, name.as_str(), kind, Value::Undefined);
                    k(interp)
                }
            }
        }
        Stmt::Return(e) => match e {
            Some(e) => {
                eval_yieldable(interp, e, env, Rc::new(|_it, v| GenFlow::Return(v)), h)
            }
            None => GenFlow::Return(Value::Undefined),
        },
        Stmt::Throw(e) => eval_yieldable(
            interp,
            e,
            env,
            Rc::new(|_it, v| GenFlow::Throw(v)),
            h,
        ),
        Stmt::Break(label) => h(interp, GenFlow::Break(label.clone())),
        Stmt::Continue(label) => h(interp, GenFlow::Continue(label.clone())),
        Stmt::Block(stmts) => {
            let body = Rc::new(stmts.clone());
            if Interpreter::block_needs_scope(stmts) {
                let scope = Scope::new(Some(env.clone()));
                exec_body(interp, body, 0, scope, k, h)
            } else {
                exec_body(interp, body, 0, env.clone(), k, h)
            }
        }
        Stmt::NoScopeBlock(stmts) => {
            exec_noscope(interp, Rc::new(stmts.clone()), 0, env.clone(), k, h)
        }
        Stmt::If {
            test,
            consequent,
            alternate,
        } => {
            let cons = Rc::new(consequent.as_ref().clone());
            let alt = alternate.as_ref().map(|a| Rc::new(a.as_ref().clone()));
            let env2 = env.clone();
            let k2 = k.clone();
            let h2 = h.clone();
            eval_yieldable(
                interp,
                test,
                env,
                Rc::new(move |it: &mut Interpreter, v| {
                    if v.is_truthy() {
                        exec_stmt(it, &cons, &env2, k2.clone(), h2.clone())
                    } else if let Some(alt) = &alt {
                        exec_stmt(it, alt, &env2, k2.clone(), h2.clone())
                    } else {
                        k2(it)
                    }
                }),
                h,
            )
        }
        Stmt::Labeled(label, body) => {
            if is_loop_stmt(body) {
                let guard = Rc::new(Cell::new(0));
                exec_loop(interp, body, env, Some(label.clone()), guard, k, h)
            } else {
                let label2 = label.clone();
                let k2 = k.clone();
                let h2 = h.clone();
                let h_body: GenH = Rc::new(move |it: &mut Interpreter, flow| match flow {
                    GenFlow::Break(Some(l)) if l == *label2 => k2(it),
                    other => h2(it, other),
                });
                exec_stmt(interp, body, env, k, h_body)
            }
        }
        Stmt::While { test, body } => {
            let guard = Rc::new(Cell::new(0));
            exec_loop(
                interp,
                stmt,
                env,
                None,
                guard,
                k,
                h,
            )
        }
        Stmt::DoWhile { .. } | Stmt::ForOf { .. } | Stmt::ForIn { .. } => {
            let guard = Rc::new(Cell::new(0));
            exec_loop(interp, stmt, env, None, guard, k, h)
        }
        // A `with` body in a generator runs against the enclosing scope (the
        // template compiler's output never yields).
        Stmt::With { body, .. } => exec_stmt(interp, body, env, k, h),
        Stmt::Switch { discriminant, cases } => {
            let cases = Rc::new(cases.clone());
            let env_for_switch = env.clone();
            let k2 = k.clone();
            let h2 = h.clone();
            eval_yieldable(
                interp,
                discriminant,
                env,
                Rc::new(move |it: &mut Interpreter, value| {
                    let mut start = None;
                    for (i, (label, _)) in cases.iter().enumerate() {
                        if let Some(e) = label {
                            match it.eval(e, &env_for_switch) {
                                Ok(v) if v.strict_eq(&value) => {
                                    start = Some(i);
                                    break;
                                }
                                Ok(_) => {}
                                Err(err) => {
                                    let v = it.take_error_value(&err);
                                    return h2(it, GenFlow::Throw(v));
                                }
                            }
                        }
                    }
                    if start.is_none() {
                        start = cases.iter().position(|(label, _)| label.is_none());
                    }
                    let Some(start) = start else { return k2(it) };
                    let flat: Vec<Stmt> = cases
                        .iter()
                        .skip(start)
                        .flat_map(|(_, body)| body.iter().cloned())
                        .collect();
                    let needs_scope = cases.iter().skip(start).any(|(_, body)| {
                        Interpreter::block_needs_scope(body)
                    });
                    let scope = if needs_scope {
                        Scope::new(Some(env_for_switch.clone()))
                    } else {
                        env_for_switch.clone()
                    };
                    let k3 = k2.clone();
                    let h3 = h2.clone();
                    let h_switch: GenH = Rc::new(move |it: &mut Interpreter, flow| match flow {
                        GenFlow::Break(None) => k3(it),
                        other => h3(it, other),
                    });
                    exec_body(it, Rc::new(flat), 0, scope, k2.clone(), h_switch)
                }),
                h,
            )
        }
        Stmt::Try {
            try_block,
            catch_param,
            catch_block,
            finally_block,
        } => {
            let try_block = Rc::new(try_block.clone());
            let catch_param = catch_param.clone();
            let catch_block = catch_block.as_ref().map(|b| Rc::new(b.clone()));
            let finally_block = finally_block.as_ref().map(|b| Rc::new(b.clone()));
            exec_try(
                interp,
                try_block,
                catch_param,
                catch_block,
                finally_block,
                env,
                k,
                h,
            )
        }
        Stmt::FunctionDecl {
            name,
            params,
            body,
            async_,
            generator,
        } => {
            // Hoisting already instantiated this declaration: keep that one
            // object, as `exec.rs` does for the plain path. The borrow of
            // `env` ends with this expression, so the continuation below can
            // take it again.
            let already_hoisted = match env.borrow().get(name) {
                Some(Value::Function(existing)) => match &*existing {
                    Function::User { body: b, closure: c, .. } => {
                        Rc::ptr_eq(b, body) && Rc::ptr_eq(c, env)
                    }
                    _ => false,
                },
                _ => false,
            };
            if already_hoisted {
                return k(interp);
            }
            let f = Value::Function(crate::runtime::gc::function(Function::User {
                name: Some(Rc::from(name.as_str())),
                params: params.clone(),
                body: body.clone(),
                closure: env.clone(),
                this: None,
                async_: *async_,
                generator: *generator,
                strict: crate::runtime::body_is_strict(body),
            }));
            env.borrow_mut().define(name.clone(), f);
            k(interp)
        }
        Stmt::Import { spec, bindings } => match interp.exec_import(spec, bindings, env) {
            Ok(()) => k(interp),
            Err(e) => {
                let v = interp.take_error_value(&e);
                h(interp, GenFlow::Throw(v))
            }
        },
        Stmt::Export(kind) => match interp.exec_export(kind, env) {
            Ok(()) => k(interp),
            Err(e) => {
                let v = interp.take_error_value(&e);
                h(interp, GenFlow::Throw(v))
            }
        },
    }
}

/// A `NoScopeBlock` is the parser's `for`-desugar wrapper: a `continue` in the
/// body must still run the update statements that follow it (they live after
/// the body in this same block), exactly like `exec.rs` does. Without this a
/// `for (…; i++)` loop whose body continues would never increment.
fn exec_noscope(
    interp: &mut Interpreter,
    stmts: Rc<Vec<Stmt>>,
    idx: usize,
    env: Env,
    k: GenSK,
    h: GenH,
) -> GenFlow {
    if idx >= stmts.len() {
        return k(interp);
    }
    let stmt = stmts[idx].clone();
    let env_next = env.clone();
    let k_rest = k.clone();
    let h_rest = h.clone();
    let stmts_next = stmts.clone();
    let k_next = Rc::new(move |it: &mut Interpreter| {
        exec_noscope(
            it,
            stmts_next.clone(),
            idx + 1,
            env_next.clone(),
            k_rest.clone(),
            h_rest.clone(),
        )
    });
    let stmts_skip = stmts.clone();
    let env_skip = env.clone();
    let h_stmt = {
        let h_stmt = h.clone();
        Rc::new(move |it: &mut Interpreter, flow: GenFlow| match flow {
            GenFlow::Continue(l) => {
                let l = l.clone();
                let h_pending = h_stmt.clone();
                let k_after = Rc::new(move |it: &mut Interpreter| {
                    h_pending(it, GenFlow::Continue(l.clone()))
                });
                exec_noscope(
                    it,
                    stmts_skip.clone(),
                    idx + 1,
                    env_skip.clone(),
                    k_after,
                    h_stmt.clone(),
                )
            }
            other => h_stmt(it, other),
        })
    };
    exec_stmt(interp, &stmt, &env, k_next, h_stmt)
}

fn define_decl(env: &Env, name: &str, kind: VarKind, v: Value) {
    if kind == VarKind::Var {
        let mut e = env.borrow_mut();
        if !e.assign(name, v.clone()) {
            e.define(name.to_string(), v);
        }
    } else {
        env.borrow_mut().define(name.to_string(), v);
    }
}

fn exec_loop(
    interp: &mut Interpreter,
    stmt: &Stmt,
    env: &Env,
    label: Option<String>,
    guard: Rc<Cell<u64>>,
    k: GenSK,
    h: GenH,
) -> GenFlow {
    match stmt {
        Stmt::While { test, body } => {
            let test = Rc::new(test.clone());
            let body = Rc::new(body.as_ref().clone());
            while_step(interp, test, body, env.clone(), label, guard, k, h)
        }
        Stmt::DoWhile { body, test } => {
            let test = Rc::new(test.clone());
            let body = Rc::new(body.as_ref().clone());
            dowhile_step(interp, test, body, env.clone(), label, guard, k, h)
        }
        Stmt::ForOf {
            var,
            kind,
            iterable,
            body,
        } => {
            let var = var.clone();
            let kind = *kind;
            let body = Rc::new(body.as_ref().clone());
            let env2 = env.clone();
            let label2 = label.clone();
            let guard2 = guard.clone();
            let k2 = k.clone();
            let h2 = h.clone();
            let k_iter: GenK = Rc::new(move |it: &mut Interpreter, value| {
                let items = crate::runtime::objects::spread_values(&value);
                forof_next(
                    it,
                    items,
                    0,
                    var.clone(),
                    kind,
                    body.clone(),
                    env2.clone(),
                    label2.clone(),
                    guard2.clone(),
                    k2.clone(),
                    h2.clone(),
                )
            });
            eval_yieldable(interp, iterable, env, k_iter, h)
        }
        Stmt::ForIn {
            var,
            kind,
            object,
            body,
        } => {
            let var = var.clone();
            let kind = *kind;
            let body = Rc::new(body.as_ref().clone());
            let env2 = env.clone();
            let label2 = label.clone();
            let guard2 = guard.clone();
            let k2 = k.clone();
            let h2 = h.clone();
            let k_obj: GenK = Rc::new(move |it: &mut Interpreter, value| {
                let keys: Vec<String> = match &value {
                    Value::Object(o) => {
                        let o = o.borrow();
                        if o.is_array {
                            (0..o.elements.len()).map(|i| i.to_string()).collect()
                        } else {
                            o.keys()
                                .into_iter()
                                .filter(|k| !k.starts_with(SYMBOL_KEY_PREFIX))
                                .collect()
                        }
                    }
                    _ => Vec::new(),
                };
                forin_next(
                    it,
                    keys,
                    0,
                    var.clone(),
                    kind,
                    body.clone(),
                    env2.clone(),
                    label2.clone(),
                    guard2.clone(),
                    k2.clone(),
                    h2.clone(),
                )
            });
            eval_yieldable(interp, object, env, k_obj, h)
        }
        // `for (…)` desugars to a wrapper block whose last statement is the
        // `while`; the label belongs to that loop, while the init/update
        // statements around it run in the wrapper's scope.
        Stmt::NoScopeBlock(stmts) | Stmt::Block(stmts)
            if matches!(stmts.last(), Some(Stmt::While { .. })) =>
        {
            let last = stmts.last().cloned().unwrap();
            let prefix: Vec<Stmt> = stmts[..stmts.len() - 1].to_vec();
            let scope = if matches!(stmt, Stmt::Block(_)) {
                Scope::new(Some(env.clone()))
            } else {
                env.clone()
            };
            let env2 = scope.clone();
            let label2 = label.clone();
            let guard2 = guard.clone();
            let k2 = k.clone();
            let h2 = h.clone();
            let k_prefix: GenSK = Rc::new(move |it: &mut Interpreter| {
                exec_loop(
                    it,
                    &last,
                    &env2,
                    label2.clone(),
                    guard2.clone(),
                    k2.clone(),
                    h2.clone(),
                )
            });
            exec_body(interp, Rc::new(prefix), 0, scope, k_prefix, h)
        }
        _ => k(interp),
    }
}

fn loop_tick(interp: &Interpreter, guard: &Cell<u64>) -> bool {
    let n = guard.get() + 1;
    guard.set(n);
    // Continuations recurse, so a loop that runs a long way without hitting a
    // `yield` grows the native stack. Stop before the process would crash.
    n <= 1_000_000 && !crate::runtime::stack::below_floor(interp.stack_floor)
}

fn while_step(
    interp: &mut Interpreter,
    test: Rc<Expr>,
    body: Rc<Stmt>,
    env: Env,
    label: Option<String>,
    guard: Rc<Cell<u64>>,
    k: GenSK,
    h: GenH,
) -> GenFlow {
    if !loop_tick(interp, &guard) {
        return h(
            interp,
            GenFlow::Throw(Value::string("RangeError: loop limit exceeded")),
        );
    }
    let test_eval = test.clone();
    let env2 = env.clone();
    let body2 = body.clone();
    let label2 = label.clone();
    let guard2 = guard.clone();
    let k_shared = k.clone();
    let h_shared = h.clone();
    let k_test: GenK = Rc::new(move |it: &mut Interpreter, v| {
        let k2 = k_shared.clone();
        let h2 = h_shared.clone();
        if !v.is_truthy() {
            return k2(it);
        }
        let test3 = test.clone();
        let body3 = body2.clone();
        let env3 = env2.clone();
        let label3 = label2.clone();
        let guard3 = guard2.clone();
        let k3 = k2.clone();
        let h3 = h2.clone();
        let body_body = body3.clone();
        let env_body = env3.clone();
        let k_body: GenSK = Rc::new(move |it: &mut Interpreter| {
            while_step(
                it,
                test3.clone(),
                body_body.clone(),
                env_body.clone(),
                label3.clone(),
                guard3.clone(),
                k3.clone(),
                h3.clone(),
            )
        });
        let test4 = test.clone();
        let body4 = body2.clone();
        let env4 = env2.clone();
        let label4 = label2.clone();
        let guard4 = guard2.clone();
        let k4 = k2.clone();
        let h4 = h2.clone();
        let h_loop: GenH = Rc::new(move |it: &mut Interpreter, flow| match flow {
            GenFlow::Break(None) => k4(it),
            GenFlow::Break(Some(l)) if label4.as_deref() == Some(l.as_str()) => k4(it),
            GenFlow::Continue(None) => while_step(
                it,
                test4.clone(),
                body4.clone(),
                env4.clone(),
                label4.clone(),
                guard4.clone(),
                k4.clone(),
                h4.clone(),
            ),
            GenFlow::Continue(Some(l)) if label4.as_deref() == Some(l.as_str()) => {
                while_step(
                    it,
                    test4.clone(),
                    body4.clone(),
                    env4.clone(),
                    label4.clone(),
                    guard4.clone(),
                    k4.clone(),
                    h4.clone(),
                )
            }
            other => h4(it, other),
        });
        exec_stmt(it, &body3, &env3, k_body, h_loop)
    });
    eval_yieldable(interp, &test_eval, &env, k_test, h)
}

fn dowhile_step(
    interp: &mut Interpreter,
    test: Rc<Expr>,
    body: Rc<Stmt>,
    env: Env,
    label: Option<String>,
    guard: Rc<Cell<u64>>,
    k: GenSK,
    h: GenH,
) -> GenFlow {
    if !loop_tick(interp, &guard) {
        return h(
            interp,
            GenFlow::Throw(Value::string("RangeError: loop limit exceeded")),
        );
    }
    let env2 = env.clone();
    let label2 = label.clone();
    let guard2 = guard.clone();
    let k2 = k.clone();
    let h2 = h.clone();
    let test2 = test.clone();
    let body2 = body.clone();
    let k_body: GenSK = Rc::new(move |it: &mut Interpreter| {
        dowhile_after(
            it,
            test2.clone(),
            body2.clone(),
            env2.clone(),
            label2.clone(),
            guard2.clone(),
            k2.clone(),
            h2.clone(),
        )
    });
    let body_exec = body.clone();
    let env_exec = env.clone();
    let test3 = test.clone();
    let body3 = body.clone();
    let env3 = env.clone();
    let label3 = label.clone();
    let guard3 = guard.clone();
    let k3 = k.clone();
    let h3 = h.clone();
    let h_loop: GenH = Rc::new(move |it: &mut Interpreter, flow| match flow {
        GenFlow::Break(None) => k3(it),
        GenFlow::Break(Some(l)) if label3.as_deref() == Some(l.as_str()) => k3(it),
        GenFlow::Continue(None) => dowhile_after(
            it,
            test3.clone(),
            body3.clone(),
            env3.clone(),
            label3.clone(),
            guard3.clone(),
            k3.clone(),
            h3.clone(),
        ),
        GenFlow::Continue(Some(l)) if label3.as_deref() == Some(l.as_str()) => dowhile_after(
            it,
            test3.clone(),
            body3.clone(),
            env3.clone(),
            label3.clone(),
            guard3.clone(),
            k3.clone(),
            h3.clone(),
        ),
        other => h3(it, other),
    });
    exec_stmt(interp, &body_exec, &env_exec, k_body, h_loop)
}

fn dowhile_after(
    interp: &mut Interpreter,
    test: Rc<Expr>,
    body: Rc<Stmt>,
    env: Env,
    label: Option<String>,
    guard: Rc<Cell<u64>>,
    k: GenSK,
    h: GenH,
) -> GenFlow {
    let test_eval = test.clone();
    let test_for_eval = test.clone();
    let env2 = env.clone();
    let body2 = body.clone();
    let label2 = label.clone();
    let guard2 = guard.clone();
    let k2 = k.clone();
    let h2 = h.clone();
    eval_yieldable(
        interp,
        &test_for_eval,
        &env,
        Rc::new(move |it: &mut Interpreter, v| {
            if v.is_truthy() {
                dowhile_step(
                    it,
                    test_eval.clone(),
                    body2.clone(),
                    env2.clone(),
                    label2.clone(),
                    guard2.clone(),
                    k2.clone(),
                    h2.clone(),
                )
            } else {
                k2(it)
            }
        }),
        h,
    )
}

fn forof_next(
    interp: &mut Interpreter,
    items: Vec<Value>,
    idx: usize,
    var: String,
    kind: Option<VarKind>,
    body: Rc<Stmt>,
    env: Env,
    label: Option<String>,
    guard: Rc<Cell<u64>>,
    k: GenSK,
    h: GenH,
) -> GenFlow {
    if idx >= items.len() {
        return k(interp);
    }
    if !loop_tick(interp, &guard) {
        return h(
            interp,
            GenFlow::Throw(Value::string("RangeError: loop limit exceeded")),
        );
    }
    let is_lexical = matches!(kind, Some(VarKind::Let | VarKind::Const));
    let target_env = if is_lexical {
        let scope = Scope::new(Some(env.clone()));
        scope
            .borrow_mut()
            .define(var.clone(), items[idx].clone());
        scope
    } else {
        if !env.borrow_mut().assign(&var, items[idx].clone()) {
            env.borrow_mut().define(var.clone(), items[idx].clone());
        }
        env.clone()
    };
    let env2 = env.clone();
    let body2 = body.clone();
    let label2 = label.clone();
    let guard2 = guard.clone();
    let k2 = k.clone();
    let h2 = h.clone();
    let items_body = items.clone();
    let var_body = var.clone();
    let k_body: GenSK = Rc::new(move |it: &mut Interpreter| {
        forof_next(
            it,
            items_body.clone(),
            idx + 1,
            var_body.clone(),
            kind,
            body2.clone(),
            env2.clone(),
            label2.clone(),
            guard2.clone(),
            k2.clone(),
            h2.clone(),
        )
    });
    let env3 = env.clone();
    let body3 = body.clone();
    let label3 = label.clone();
    let guard3 = guard.clone();
    let k3 = k.clone();
    let h3 = h.clone();
    let items_loop = items.clone();
    let var_loop = var.clone();
    let h_loop: GenH = Rc::new(move |it: &mut Interpreter, flow| {
        let restart = |it: &mut Interpreter| {
            forof_next(
                it,
                items_loop.clone(),
                idx + 1,
                var_loop.clone(),
                kind,
                body3.clone(),
                env3.clone(),
                label3.clone(),
                guard3.clone(),
                k3.clone(),
                h3.clone(),
            )
        };
        match flow {
            GenFlow::Break(None) => k3(it),
            GenFlow::Break(Some(l)) if label3.as_deref() == Some(l.as_str()) => k3(it),
            GenFlow::Continue(None) => restart(it),
            GenFlow::Continue(Some(l)) if label3.as_deref() == Some(l.as_str()) => restart(it),
            other => h3(it, other),
        }
    });
    exec_stmt(interp, &body, &target_env, k_body, h_loop)
}

fn forin_next(
    interp: &mut Interpreter,
    keys: Vec<String>,
    idx: usize,
    var: String,
    kind: Option<VarKind>,
    body: Rc<Stmt>,
    env: Env,
    label: Option<String>,
    guard: Rc<Cell<u64>>,
    k: GenSK,
    h: GenH,
) -> GenFlow {
    if idx >= keys.len() {
        return k(interp);
    }
    if !loop_tick(interp, &guard) {
        return h(
            interp,
            GenFlow::Throw(Value::string("RangeError: loop limit exceeded")),
        );
    }
    let value = Value::string(keys[idx].clone());
    let is_lexical = matches!(kind, Some(VarKind::Let | VarKind::Const));
    let target_env = if is_lexical {
        let scope = Scope::new(Some(env.clone()));
        scope.borrow_mut().define(var.clone(), value);
        scope
    } else {
        if !env.borrow_mut().assign(&var, value.clone()) {
            env.borrow_mut().define(var.clone(), value);
        }
        env.clone()
    };
    let env2 = env.clone();
    let body2 = body.clone();
    let label2 = label.clone();
    let guard2 = guard.clone();
    let k2 = k.clone();
    let h2 = h.clone();
    let keys_body = keys.clone();
    let var_body = var.clone();
    let k_body: GenSK = Rc::new(move |it: &mut Interpreter| {
        forin_next(
            it,
            keys_body.clone(),
            idx + 1,
            var_body.clone(),
            kind,
            body2.clone(),
            env2.clone(),
            label2.clone(),
            guard2.clone(),
            k2.clone(),
            h2.clone(),
        )
    });
    let env3 = env.clone();
    let body3 = body.clone();
    let label3 = label.clone();
    let guard3 = guard.clone();
    let k3 = k.clone();
    let h3 = h.clone();
    let keys_loop = keys.clone();
    let var_loop = var.clone();
    let h_loop: GenH = Rc::new(move |it: &mut Interpreter, flow| {
        let restart = |it: &mut Interpreter| {
            forin_next(
                it,
                keys_loop.clone(),
                idx + 1,
                var_loop.clone(),
                kind,
                body3.clone(),
                env3.clone(),
                label3.clone(),
                guard3.clone(),
                k3.clone(),
                h3.clone(),
            )
        };
        match flow {
            GenFlow::Break(None) => k3(it),
            GenFlow::Break(Some(l)) if label3.as_deref() == Some(l.as_str()) => k3(it),
            GenFlow::Continue(None) => restart(it),
            GenFlow::Continue(Some(l)) if label3.as_deref() == Some(l.as_str()) => restart(it),
            other => h3(it, other),
        }
    });
    exec_stmt(interp, &body, &target_env, k_body, h_loop)
}

fn exec_try(
    interp: &mut Interpreter,
    try_block: Rc<Vec<Stmt>>,
    catch_param: Option<String>,
    catch_block: Option<Rc<Vec<Stmt>>>,
    finally_block: Option<Rc<Vec<Stmt>>>,
    env: &Env,
    k: GenSK,
    h: GenH,
) -> GenFlow {
    let fb = finally_block.clone();
    let env_n = env.clone();
    let k_n = k.clone();
    let h_n = h.clone();
    let k_try: GenSK = Rc::new(move |it: &mut Interpreter| {
        run_finally(it, fb.clone(), env_n.clone(), None, k_n.clone(), h_n.clone())
    });

    let fb = finally_block.clone();
    let env_c = env.clone();
    let k_c = k.clone();
    let h_c = h.clone();
    let catch_param2 = catch_param.clone();
    let h_try: GenH = Rc::new(move |it: &mut Interpreter, flow| match flow {
        GenFlow::Throw(v) => {
            if let Some(cb) = catch_block.clone() {
                let scope = Scope::new(Some(env_c.clone()));
                if let Some(p) = &catch_param2 {
                    scope.borrow_mut().define(p.clone(), v.clone());
                }
                let fb2 = fb.clone();
                let env2 = env_c.clone();
                let k2 = k_c.clone();
                let h2 = h_c.clone();
                let k_catch: GenSK = Rc::new(move |it: &mut Interpreter| {
                    run_finally(
                        it,
                        fb2.clone(),
                        env2.clone(),
                        None,
                        k2.clone(),
                        h2.clone(),
                    )
                });
                let fb3 = fb.clone();
                let env3 = env_c.clone();
                let k3 = k_c.clone();
                let h3 = h_c.clone();
                let h_catch: GenH = Rc::new(move |it: &mut Interpreter, flow| {
                    run_finally(
                        it,
                        fb3.clone(),
                        env3.clone(),
                        Some(flow),
                        k3.clone(),
                        h3.clone(),
                    )
                });
                exec_body(it, cb, 0, scope, k_catch, h_catch)
            } else {
                run_finally(
                    it,
                    fb.clone(),
                    env_c.clone(),
                    Some(GenFlow::Throw(v)),
                    k_c.clone(),
                    h_c.clone(),
                )
            }
        }
        other => run_finally(
            it,
            fb.clone(),
            env_c.clone(),
            Some(other),
            k_c.clone(),
            h_c.clone(),
        ),
    });
    // The try block is a block: a `let`/`const` in it is scoped to the block.
    // A declaration sharing an outer name must shadow it, not overwrite it.
    let try_env = if Interpreter::block_needs_scope(&try_block) {
        Scope::new(Some(env.clone()))
    } else {
        env.clone()
    };
    exec_body(interp, try_block, 0, try_env, k_try, h_try)
}

/// Run a `finally` block, then deliver `pending` (None means the try completed
/// normally). A `return`/`throw`/`break`/`continue` raised by the `finally`
/// itself overrides the pending completion, as in JS.
fn run_finally(
    interp: &mut Interpreter,
    finally_block: Option<Rc<Vec<Stmt>>>,
    env: Env,
    pending: Option<GenFlow>,
    k: GenSK,
    h: GenH,
) -> GenFlow {
    let Some(fb) = finally_block else {
        return match pending {
            None => k(interp),
            Some(flow) => h(interp, flow),
        };
    };
    let pending = Rc::new(RefCell::new(pending));
    let h_pending = h.clone();
    let k_finally: GenSK = Rc::new(move |it: &mut Interpreter| match pending.borrow_mut().take() {
        None => k(it),
        Some(flow) => h_pending(it, flow),
    });
    let h_finally: GenH = Rc::new(move |it: &mut Interpreter, flow| h(it, flow));
    let fin_env = if Interpreter::block_needs_scope(&fb) {
        Scope::new(Some(env.clone()))
    } else {
        env.clone()
    };
    exec_body(interp, fb, 0, fin_env, k_finally, h_finally)
}

// ----- Expression execution -----

fn eval_yieldable(
    interp: &mut Interpreter,
    expr: &Expr,
    env: &Env,
    k: GenK,
    h: GenH,
) -> GenFlow {
    if !expr_has_yield(expr) {
        return match interp.eval(expr, env) {
            Ok(v) => {
                if let Some(pending) = interp.pending_throw.take() {
                    return h(interp, GenFlow::Throw(pending));
                }
                k(interp, v)
            }
            Err(e) => {
                let v = interp.take_error_value(&e);
                h(interp, GenFlow::Throw(v))
            }
        };
    }
    match expr {
        Expr::Yield(inner) => {
            let k2 = k.clone();
            let h2 = h.clone();
            let k_inner: GenK = Rc::new(move |_it: &mut Interpreter, yielded| {
                let k3 = k2.clone();
                let h3 = h2.clone();
                GenFlow::Yield(
                    yielded,
                    Box::new(move |it: &mut Interpreter, mode| match mode {
                        ResumeMode::Next(v) => k3(it, v),
                        ResumeMode::Throw(v) => h3(it, GenFlow::Throw(v)),
                        ResumeMode::Return(v) => h3(it, GenFlow::Return(v)),
                    }),
                )
            });
            eval_yieldable(interp, inner, env, k_inner, h)
        }
        Expr::Binary { op, left, right } => {
            let op = *op;
            let right = right.clone();
            let env2 = env.clone();
            let k2 = k.clone();
            let h2 = h.clone();
            let k_left: GenK = Rc::new(move |it: &mut Interpreter, l| {
                let right2 = right.clone();
                let env3 = env2.clone();
                let k3 = k2.clone();
                let h3 = h2.clone();
                let h_right = h3.clone();
                let k_right: GenK = Rc::new(move |it: &mut Interpreter, r| {
                    let v = match op {
                        BinaryOp::InstanceOf => Value::Bool(it.instanceof_value(&l, &r)),
                        BinaryOp::In => match it.property_key(&l).and_then(|k| it.property_in(&r, &k)) {
                            Ok(b) => Value::Bool(b),
                            Err(e) => {
                                let v = it.take_error_value(&e);
                                return h_right(it, GenFlow::Throw(v));
                            }
                        },
                        _ => match it.binary_values(op, &l, &r) {
                            Ok(v) => v,
                            Err(e) => {
                                let v = it.take_error_value(&e);
                                return h_right(it, GenFlow::Throw(v));
                            }
                        },
                    };
                    k3(it, v)
                });
                eval_yieldable(it, &right2, &env3, k_right, h3)
            });
            eval_yieldable(interp, left, env, k_left, h)
        }
        Expr::Logical { op, left, right } => {
            let op = *op;
            let right = right.clone();
            let env2 = env.clone();
            let k2 = k.clone();
            let h2 = h.clone();
            let k_left: GenK = Rc::new(move |it: &mut Interpreter, l| {
                let keep = match op {
                    LogicalOp::And => !l.is_truthy(),
                    LogicalOp::Or => l.is_truthy(),
                    LogicalOp::Coalesce => !matches!(l, Value::Undefined | Value::Null),
                };
                if keep {
                    k2(it, l)
                } else {
                    eval_yieldable(it, &right, &env2, k2.clone(), h2.clone())
                }
            });
            eval_yieldable(interp, left, env, k_left, h)
        }
        Expr::Comma(left, right) => {
            let right = right.clone();
            let env2 = env.clone();
            let k2 = k.clone();
            let h2 = h.clone();
            let k_left: GenK = Rc::new(move |it: &mut Interpreter, _v| {
                eval_yieldable(it, &right, &env2, k2.clone(), h2.clone())
            });
            eval_yieldable(interp, left, env, k_left, h)
        }
        Expr::Conditional {
            test,
            consequent,
            alternate,
        } => {
            let cons = consequent.clone();
            let alt = alternate.clone();
            let env2 = env.clone();
            let k2 = k.clone();
            let h2 = h.clone();
            eval_yieldable(
                interp,
                test,
                env,
                Rc::new(move |it: &mut Interpreter, v| {
                    if v.is_truthy() {
                        eval_yieldable(it, &cons, &env2, k2.clone(), h2.clone())
                    } else {
                        eval_yieldable(it, &alt, &env2, k2.clone(), h2.clone())
                    }
                }),
                h,
            )
        }
        Expr::Assign { op, target, value } => {
            exec_assign_yieldable(interp, *op, target, value, env, k, h)
        }
        Expr::Member {
            object,
            property,
            computed,
        } => {
            let property = property.clone();
            let computed = *computed;
            let env2 = env.clone();
            let k2 = k.clone();
            let h2 = h.clone();
            let k_obj: GenK = Rc::new(move |it: &mut Interpreter, o| {
                let k3 = k2.clone();
                let h3 = h2.clone();
                let h_key = h3.clone();
                eval_member_key(
                    it,
                    &property,
                    computed,
                    &env2,
                    Rc::new(move |it: &mut Interpreter, key| {
                        match it.get_member(&o, &key) {
                            Ok(v) => k3(it, v),
                            Err(e) => {
                                let v = it.take_error_value(&e);
                                h_key(it, GenFlow::Throw(v))
                            }
                        }
                    }),
                    h3.clone(),
                )
            });
            eval_yieldable(interp, object, env, k_obj, h)
        }
        Expr::OptionalChain {
            object,
            property,
            computed,
        } => {
            let property = property.clone();
            let computed = *computed;
            let env2 = env.clone();
            let k2 = k.clone();
            let h2 = h.clone();
            let k_obj: GenK = Rc::new(move |it: &mut Interpreter, o| {
                if matches!(o, Value::Undefined | Value::Null) {
                    return k2(it, Value::Undefined);
                }
                let k3 = k2.clone();
                let h3 = h2.clone();
                let h_key = h3.clone();
                eval_member_key(
                    it,
                    &property,
                    computed,
                    &env2,
                    Rc::new(move |it: &mut Interpreter, key| {
                        match it.get_member(&o, &key) {
                            Ok(v) => k3(it, v),
                            Err(e) => {
                                let v = it.take_error_value(&e);
                                h_key(it, GenFlow::Throw(v))
                            }
                        }
                    }),
                    h3.clone(),
                )
            });
            eval_yieldable(interp, object, env, k_obj, h)
        }
        Expr::Call {
            callee,
            args,
            line,
        } => exec_call_yieldable(interp, callee, args, *line, env, k, h),
        Expr::OptionalCall { callee, args, .. } => {
            let k2 = k.clone();
            let h2 = h.clone();
            let env2 = env.clone();
            let args = Rc::new(args.clone());
            let k_callee: GenK = Rc::new(move |it: &mut Interpreter, f| {
                if matches!(f, Value::Undefined | Value::Null) {
                    return k2(it, Value::Undefined);
                }
                let k3 = k2.clone();
                let h3 = h2.clone();
                let h_args = h3.clone();
                eval_args(
                    it,
                    args.clone(),
                    0,
                    Vec::new(),
                    &env2,
                    Rc::new(move |it: &mut Interpreter, argv| {
                        match it.call(f.clone(), argv) {
                            Ok(v) => k3(it, v),
                            Err(e) => {
                                let v = it.take_error_value(&e);
                                h_args(it, GenFlow::Throw(v))
                            }
                        }
                    }),
                    h3.clone(),
                )
            });
            eval_yieldable(interp, callee, env, k_callee, h)
        }
        Expr::New { callee, args } => {
            let k2 = k.clone();
            let h2 = h.clone();
            let env2 = env.clone();
            let args = Rc::new(args.clone());
            let k_callee: GenK = Rc::new(move |it: &mut Interpreter, f| {
                let k3 = k2.clone();
                let h3 = h2.clone();
                let h_args = h3.clone();
                eval_args(
                    it,
                    args.clone(),
                    0,
                    Vec::new(),
                    &env2,
                    Rc::new(move |it: &mut Interpreter, argv| match it.construct(f.clone(), argv) {
                        Ok(v) => k3(it, v),
                        Err(e) => {
                            let v = it.take_error_value(&e);
                            h_args(it, GenFlow::Throw(v))
                        }
                    }),
                    h3.clone(),
                )
            });
            eval_yieldable(interp, callee, env, k_callee, h)
        }
        Expr::Array(elems) => {
            let elems = Rc::new(elems.clone());
            eval_array(interp, elems, 0, Vec::new(), env, k, h)
        }
        Expr::Object(props) => {
            let props = Rc::new(props.clone());
            let obj = Value::object();
            eval_object(interp, obj, props, 0, env, k, h)
        }
        Expr::Template(parts) => {
            let parts = Rc::new(parts.clone());
            eval_template(interp, parts, 0, String::new(), env, k, h)
        }
        Expr::Unary { op, expr } => {
            let op = *op;
            let h2 = h.clone();
            eval_yieldable(
                interp,
                expr,
                env,
                Rc::new(move |it: &mut Interpreter, v| {
                    let v = match op {
                        UnaryOp::Neg | UnaryOp::Plus | UnaryOp::BitNot => unboxed(&v),
                        _ => v.clone(),
                    };
                    // ToPrimitive with the number hint first, as `+date` needs.
                    let v = match op {
                        UnaryOp::Neg | UnaryOp::Plus | UnaryOp::BitNot
                            if matches!(v, Value::Object(_) | Value::Function(_) | Value::Promise(_)) =>
                        {
                            match it.to_number_primitive(&v) {
                                Ok(v) => v,
                                Err(e) => {
                                    let v = it.take_error_value(&e);
                                    return h2(it, GenFlow::Throw(v));
                                }
                            }
                        }
                        _ => v,
                    };
                    match apply_unary(op, &v) {
                        Ok(v) => k(it, v),
                        Err(e) => {
                            let v = it.take_error_value(&e);
                            h2(it, GenFlow::Throw(v))
                        }
                    }
                }),
                h,
            )
        }
        Expr::Await(inner) => {
            let h2 = h.clone();
            // In an async function driven as a coroutine the awaited value
            // leaves as a suspension; the driver resumes with the settled
            // value (or throws the rejection here). Anywhere else `await`
            // keeps the blocking behavior.
            if interp.await_suspends {
                let k2 = k.clone();
                let h3 = h2.clone();
                return eval_yieldable(
                    interp,
                    inner,
                    env,
                    Rc::new(move |_it: &mut Interpreter, awaited| {
                        let k3 = k2.clone();
                        let h4 = h3.clone();
                        let marker = Value::object();
                        marker
                            .as_object()
                            .borrow_mut()
                            .set("__await", awaited);
                        // The generator machinery stores the resume closure;
                        // this is the same shape `yield` uses.
                        GenFlow::Yield(
                            marker,
                            Box::new(move |it: &mut Interpreter, mode| match mode {
                                ResumeMode::Next(v) => k3(it, v),
                                ResumeMode::Throw(v) => h4(it, GenFlow::Throw(v)),
                                ResumeMode::Return(v) => h4(it, GenFlow::Return(v)),
                            }),
                        )
                    }),
                    h2,
                );
            }
            eval_yieldable(
                interp,
                inner,
                env,
                Rc::new(move |it: &mut Interpreter, v| match it.await_value(v) {
                    Ok(v) => k(it, v),
                    Err(e) => {
                        let v = it.take_error_value(&e);
                        h2(it, GenFlow::Throw(v))
                    }
                }),
                h,
            )
        }
        Expr::Spread(inner) => eval_yieldable(interp, inner, env, k, h),
        // `yield` in a position this executor does not model must fail loudly
        // rather than be evaluated eagerly.
        _ => h(
            interp,
            GenFlow::Throw(Value::string(
                "SyntaxError: yield is not supported in this expression position",
            )),
        ),
    }
}

fn eval_member_key(
    interp: &mut Interpreter,
    property: &Expr,
    computed: bool,
    env: &Env,
    k: Rc<dyn Fn(&mut Interpreter, String) -> GenFlow>,
    h: GenH,
) -> GenFlow {
    if !expr_has_yield(property) {
        return match interp.member_key(property, computed, env) {
            Ok(key) => k(interp, key.into_owned()),
            Err(e) => {
                let v = interp.take_error_value(&e);
                h(interp, GenFlow::Throw(v))
            }
        };
    }
    let h_key = h.clone();
    eval_yieldable(
        interp,
        property,
        env,
        Rc::new(move |it: &mut Interpreter, v| match it.property_key(&v) {
            Ok(key) => k(it, key),
            Err(e) => {
                let thrown = it.take_error_value(&e);
                h_key(it, GenFlow::Throw(thrown))
            }
        }),
        h,
    )
}

fn eval_args(
    interp: &mut Interpreter,
    args: Rc<Vec<Expr>>,
    idx: usize,
    acc: Vec<Value>,
    env: &Env,
    k: GenArgsK,
    h: GenH,
) -> GenFlow {
    if idx >= args.len() {
        return k(interp, acc);
    }
    let arg = args[idx].clone();
    let env2 = env.clone();
    let args2 = args.clone();
    let k2 = k.clone();
    let h2 = h.clone();
    let k_arg: GenK = Rc::new(move |it: &mut Interpreter, v| {
        let mut acc2 = acc.clone();
        if let Expr::Spread(_) = arg {
            acc2.extend(crate::runtime::objects::spread_values(&v));
        } else {
            acc2.push(v);
        }
        eval_args(it, args2.clone(), idx + 1, acc2, &env2, k2.clone(), h2.clone())
    });
    eval_yieldable(interp, &args[idx], env, k_arg, h)
}

fn exec_call_yieldable(
    interp: &mut Interpreter,
    callee: &Expr,
    args: &[Expr],
    line: u32,
    env: &Env,
    k: GenK,
    h: GenH,
) -> GenFlow {
    interp.last_call_line = line;
    interp.last_call_offset = callee_offset(callee);
    let args = Rc::new(args.to_vec());
    // A method call binds `this`; the receiver is evaluated once, before the
    // arguments.
    if let Expr::Member {
        object,
        property,
        computed,
    } = callee
    {
        let property = property.clone();
        let computed = *computed;
        let env2 = env.clone();
        let k2 = k.clone();
        let h2 = h.clone();
        let k_obj: GenK = Rc::new(move |it: &mut Interpreter, this| {
            let key_h = h2.clone();
            let k3 = k2.clone();
            let h3 = h2.clone();
            let args3 = args.clone();
            let env3 = env2.clone();
            eval_member_key(
                it,
                &property,
                computed,
                &env2,
                Rc::new(move |it: &mut Interpreter, key| {
                    let k4 = k3.clone();
                    let h4 = h3.clone();
                    let this4 = this.clone();
                    let key4 = key.clone();
                    let args4 = args3.clone();
                    let h_args = h4.clone();
                    eval_args(
                        it,
                        args3.clone(),
                        0,
                        Vec::new(),
                        &env3,
                        Rc::new(move |it: &mut Interpreter, argv| {
                            if let Some(r) = it.ctx.call_method(&this4, &key4, argv.clone()) {
                                it.drain_mutation_callbacks();
                                return match r {
                                    Ok(v) => k4(it, v),
                                    Err(e) => {
                                        let v = it.take_error_value(&e);
                                        h_args(it, GenFlow::Throw(v))
                                    }
                                };
                            }
                            let f = match it.get_member(&this4, &key4) {
                                Ok(v) => v,
                                Err(e) => {
                                    let v = it.take_error_value(&e);
                                    return h_args(it, GenFlow::Throw(v));
                                }
                            };
                            let _ = args4;
                            match it.call_with_this(this4.clone(), f, argv) {
                                Ok(v) => k4(it, v),
                                Err(e) => {
                                    let v = it.take_error_value(&e);
                                    h_args(it, GenFlow::Throw(v))
                                }
                            }
                        }),
                        h4.clone(),
                    )
                }),
                key_h,
            )
        });
        return eval_yieldable(interp, object, env, k_obj, h);
    }

    let k2 = k.clone();
    let h2 = h.clone();
    let env2 = env.clone();
    let callee_is_eval = matches!(
        callee,
        Expr::Ident(n) | Expr::IdentAt(n, _) if n.as_str() == "eval"
    );
    let k_callee: GenK = Rc::new(move |it: &mut Interpreter, f| {
        let k3 = k2.clone();
        let h3 = h2.clone();
        let h_args = h3.clone();
        let env3 = env2.clone();
        eval_args(
            it,
            args.clone(),
            0,
            Vec::new(),
            &env2,
            Rc::new(move |it: &mut Interpreter, argv| {
                if callee_is_eval && it.is_builtin_eval(&f) {
                    return match it.eval_source_value(argv.into_iter().next(), &env3) {
                        Ok(v) => k3(it, v),
                        Err(e) => {
                            let v = it.take_error_value(&e);
                            h_args(it, GenFlow::Throw(v))
                        }
                    };
                }
                match it.call(f.clone(), argv) {
                    Ok(v) => k3(it, v),
                    Err(e) => {
                        let v = it.take_error_value(&e);
                        h_args(it, GenFlow::Throw(v))
                    }
                }
            }),
            h3.clone(),
        )
    });
    eval_yieldable(interp, callee, env, k_callee, h)
}

fn eval_array(
    interp: &mut Interpreter,
    elems: Rc<Vec<Option<Expr>>>,
    idx: usize,
    acc: Vec<Value>,
    env: &Env,
    k: GenK,
    h: GenH,
) -> GenFlow {
    if idx >= elems.len() {
        return k(interp, Value::array(acc));
    }
    let elem = elems[idx].clone();
    let env2 = env.clone();
    let elems2 = elems.clone();
    let k2 = k.clone();
    let h2 = h.clone();
    let k_elem: GenK = Rc::new(move |it: &mut Interpreter, v| {
        let mut acc2 = acc.clone();
        match &elem {
            Some(Expr::Spread(_)) => {
                acc2.extend(crate::runtime::objects::spread_values(&v));
            }
            Some(_) => acc2.push(v),
            None => acc2.push(Value::Undefined),
        }
        eval_array(
            it,
            elems2.clone(),
            idx + 1,
            acc2,
            &env2,
            k2.clone(),
            h2.clone(),
        )
    });
    match &elems[idx] {
        Some(Expr::Spread(inner)) => eval_yieldable(interp, inner, env, k_elem, h),
        Some(e) => eval_yieldable(interp, e, env, k_elem, h),
        None => k_elem(interp, Value::Undefined),
    }
}

fn eval_object(
    interp: &mut Interpreter,
    obj: Value,
    props: Rc<Vec<(String, Expr)>>,
    idx: usize,
    env: &Env,
    k: GenK,
    h: GenH,
) -> GenFlow {
    if idx >= props.len() {
        mark_regexp_literal(&obj);
        return k(interp, obj);
    }
    let (key, expr) = props[idx].clone();
    let obj2 = obj.clone();
    let props2 = props.clone();
    let env2 = env.clone();
    let k2 = k.clone();
    let h2 = h.clone();
    let k_prop: GenK = Rc::new(move |it: &mut Interpreter, val| {
        if let Err(e) = set_object_literal_prop(it, &obj2, &key, val) {
            let thrown = it.take_error_value(&e);
            return h2(it, GenFlow::Throw(thrown));
        }
        eval_object(
            it,
            obj2.clone(),
            props2.clone(),
            idx + 1,
            &env2,
            k2.clone(),
            h2.clone(),
        )
    });
    eval_yieldable(interp, &expr, env, k_prop, h)
}

fn set_object_literal_prop(
    it: &mut Interpreter,
    obj: &Value,
    key: &str,
    val: Value,
) -> Result<()> {
    // A computed or accessor key is the pair `[key, value]`. The key goes
    // through `ToPropertyKey` *before* the target is borrowed: that call runs
    // user code (`toString`), which may touch the object being built.
    if key == "\u{0}computed" || key == "\u{0}getter" || key == "\u{0}setter" {
        let Value::Object(pair) = &val else { return Ok(()) };
        let elems = pair.borrow().elements.clone();
        if elems.len() != 2 {
            return Ok(());
        }
        let k = it.property_key(&elems[0])?;
        let mut o = obj.as_object().borrow_mut();
        if key == "\u{0}getter" {
            o.set_accessor(&k, elems[1].clone());
        } else if key == "\u{0}setter" {
            o.set_setter(&k, elems[1].clone());
        } else {
            o.set(&k, elems[1].clone());
        }
        return Ok(());
    }
    let mut o = obj.as_object().borrow_mut();
    match key {
        "\u{0}spread" => {
            if let Value::Object(src) = &val {
                let src = src.borrow();
                for (sk, sv) in src.ordered() {
                    o.set(&sk, sv);
                }
                if src.is_array {
                    for (i, el) in src.elements.iter().enumerate() {
                        o.set(&i.to_string(), el.clone());
                    }
                }
            }
        }
        "__proto__" => {
            o.proto = if matches!(val, Value::Null | Value::Undefined) {
                None
            } else {
                Some(val)
            };
        }
        "\u{0}setter" => {}
        _ => o.set(key, val),
    }
    Ok(())
}

fn eval_template(
    interp: &mut Interpreter,
    parts: Rc<Vec<TemplatePart>>,
    idx: usize,
    acc: String,
    env: &Env,
    k: GenK,
    h: GenH,
) -> GenFlow {
    if idx >= parts.len() {
        return k(interp, Value::string(acc));
    }
    match &parts[idx] {
        TemplatePart::Literal(t) => {
            let mut acc2 = acc.clone();
            acc2.push_str(t);
            eval_template(interp, parts.clone(), idx + 1, acc2, env, k, h)
        }
        TemplatePart::Expr(e) => {
            let env2 = env.clone();
            let parts2 = parts.clone();
            let k2 = k.clone();
            let h2 = h.clone();
            eval_yieldable(
                interp,
                e,
                env,
                Rc::new(move |it: &mut Interpreter, v| {
                    let mut acc2 = acc.clone();
                    acc2.push_str(&v.to_string());
                    eval_template(
                        it,
                        parts2.clone(),
                        idx + 1,
                        acc2,
                        &env2,
                        k2.clone(),
                        h2.clone(),
                    )
                }),
                h,
            )
        }
    }
}

// ----- Assignment inside a generator body -----

enum GTarget {
    Ident(String),
    Member(Value, String),
}

fn resolve_gtarget(
    interp: &mut Interpreter,
    target: &Expr,
    env: &Env,
) -> std::result::Result<GTarget, Value> {
    if expr_has_yield(target) {
        return Err(Value::string(
            "SyntaxError: yield is not supported in an assignment target",
        ));
    }
    match target {
        Expr::Ident(name) | Expr::IdentAt(name, _) => Ok(GTarget::Ident(name.clone())),
        Expr::Member {
            object,
            property,
            computed,
        } => {
            let o = match interp.eval(object, env) {
                Ok(v) => v,
                Err(e) => return Err(interp.take_error_value(&e)),
            };
            let key = match interp.member_key(property, *computed, env) {
                Ok(k) => k.into_owned(),
                Err(e) => return Err(interp.take_error_value(&e)),
            };
            Ok(GTarget::Member(o, key))
        }
        _ => Err(Value::string("TypeError: invalid assignment target")),
    }
}

fn read_gtarget(interp: &mut Interpreter, t: &GTarget, env: &Env) -> std::result::Result<Value, Value> {
    match t {
        GTarget::Ident(name) => match interp.eval_ident(name, 0, env) {
            Ok(v) => Ok(v),
            Err(e) => Err(interp.take_error_value(&e)),
        },
        GTarget::Member(o, key) => match interp.get_member(o, key) {
            Ok(v) => Ok(v),
            Err(e) => Err(interp.take_error_value(&e)),
        },
    }
}

fn write_gtarget(
    interp: &mut Interpreter,
    t: &GTarget,
    v: Value,
    env: &Env,
) -> std::result::Result<(), Value> {
    match t {
        GTarget::Ident(name) => {
            if !env.borrow_mut().assign(name, v.clone()) {
                env.borrow_mut().define(name.clone(), v);
            }
            Ok(())
        }
        GTarget::Member(o, key) => match interp.set_member(o, key, v) {
            Ok(()) => Ok(()),
            Err(e) => Err(interp.take_error_value(&e)),
        },
    }
}

fn exec_assign_yieldable(
    interp: &mut Interpreter,
    op: AssignOp,
    target: &Expr,
    value: &Expr,
    env: &Env,
    k: GenK,
    h: GenH,
) -> GenFlow {
    let t = match resolve_gtarget(interp, target, env) {
        Ok(t) => Rc::new(t),
        Err(v) => return h(interp, GenFlow::Throw(v)),
    };
    let env2 = env.clone();
    let k2 = k.clone();
    let h2 = h.clone();
    match op {
        AssignOp::Assign => {
            eval_yieldable(
                interp,
                value,
                env,
                Rc::new(move |it: &mut Interpreter, v| {
                    match write_gtarget(it, &t, v.clone(), &env2) {
                        Ok(()) => k2(it, v),
                        Err(e) => h2(it, GenFlow::Throw(e)),
                    }
                }),
                h,
            )
        }
        AssignOp::Coalesce | AssignOp::Or | AssignOp::And => {
            let cur = match read_gtarget(interp, &t, env) {
                Ok(v) => v,
                Err(e) => return h(interp, GenFlow::Throw(e)),
            };
            let keep = match op {
                AssignOp::Coalesce => !matches!(cur, Value::Null | Value::Undefined),
                AssignOp::Or => cur.is_truthy(),
                _ => !cur.is_truthy(),
            };
            if keep {
                return k(interp, cur);
            }
            eval_yieldable(
                interp,
                value,
                env,
                Rc::new(move |it: &mut Interpreter, v| {
                    match write_gtarget(it, &t, v.clone(), &env2) {
                        Ok(()) => k2(it, v),
                        Err(e) => h2(it, GenFlow::Throw(e)),
                    }
                }),
                h,
            )
        }
        _ => {
            let cur = match read_gtarget(interp, &t, env) {
                Ok(v) => v,
                Err(e) => return h(interp, GenFlow::Throw(e)),
            };
            let bop = match op {
                AssignOp::Add => BinaryOp::Add,
                AssignOp::Sub => BinaryOp::Sub,
                AssignOp::Mul => BinaryOp::Mul,
                AssignOp::Div => BinaryOp::Div,
                AssignOp::Mod => BinaryOp::Mod,
                AssignOp::Xor => BinaryOp::BitXor,
                AssignOp::BitOr => BinaryOp::BitOr,
                AssignOp::BitAnd => BinaryOp::BitAnd,
                AssignOp::Shl => BinaryOp::Shl,
                AssignOp::Shr => BinaryOp::Shr,
                AssignOp::UShr => BinaryOp::UShr,
                _ => BinaryOp::Pow,
            };
            eval_yieldable(
                interp,
                value,
                env,
                Rc::new(move |it: &mut Interpreter, rhs| {
                    let computed = if bop == BinaryOp::Add {
                        it.add_values(&cur, &rhs)
                    } else {
                        it.binary_values(bop, &cur, &rhs)
                    };
                    let v = match computed {
                        Ok(v) => v,
                        Err(e) => {
                            let v = it.take_error_value(&e);
                            return h2(it, GenFlow::Throw(v));
                        }
                    };
                    match write_gtarget(it, &t, v.clone(), &env2) {
                        Ok(()) => k2(it, v),
                        Err(e) => h2(it, GenFlow::Throw(e)),
                    }
                }),
                h,
            )
        }
    }
}

// ----- Does an expression/statement contain a yield? -----
//
// Nested `function`/arrow bodies are their own execution contexts: a `yield`
// there belongs to another generator (or is a syntax error), never to the body
// being compiled, so the walk stops at those boundaries.

fn expr_has_yield(e: &Expr) -> bool {
    match e {
        Expr::Yield(_) => true,
        Expr::Function { .. } | Expr::Arrow { .. } => false,
        Expr::Number(_)
        | Expr::String(_)
        | Expr::Bool(_)
        | Expr::Null
        | Expr::Undefined
        | Expr::Ident(_)
        | Expr::IdentAt(_, _)
        | Expr::This => false,
        Expr::Array(elems) => elems
            .iter()
            .flatten()
            .any(|e| expr_has_yield(e)),
        Expr::Object(props) => props.iter().any(|(_, e)| expr_has_yield(e)),
        Expr::Unary { expr, .. } => expr_has_yield(expr),
        Expr::Update { expr, .. } => expr_has_yield(expr),
        Expr::Binary { left, right, .. } => expr_has_yield(left) || expr_has_yield(right),
        Expr::Logical { left, right, .. } => expr_has_yield(left) || expr_has_yield(right),
        Expr::Comma(l, r) => expr_has_yield(l) || expr_has_yield(r),
        Expr::Assign { target, value, .. } => expr_has_yield(target) || expr_has_yield(value),
        Expr::Conditional {
            test,
            consequent,
            alternate,
        } => expr_has_yield(test) || expr_has_yield(consequent) || expr_has_yield(alternate),
        Expr::Call { callee, args, .. } | Expr::OptionalCall { callee, args, .. } => {
            expr_has_yield(callee) || args.iter().any(expr_has_yield)
        }
        Expr::Member {
            object, property, ..
        }
        | Expr::OptionalChain {
            object, property, ..
        } => expr_has_yield(object) || expr_has_yield(property),
        Expr::New { callee, args } => expr_has_yield(callee) || args.iter().any(expr_has_yield),
        // `await` is a suspension point too: the coroutine driver must see it,
        // so an expression that contains one goes through this executor.
        Expr::Await(_) => true,
        Expr::Spread(inner) => expr_has_yield(inner),
        Expr::Template(parts) => parts.iter().any(|p| match p {
            TemplatePart::Literal(_) => false,
            TemplatePart::Expr(e) => expr_has_yield(e),
        }),
    }
}

fn stmt_has_yield(s: &Stmt) -> bool {
    match s {
        Stmt::Expr(e) | Stmt::Throw(e) | Stmt::Return(Some(e)) => expr_has_yield(e),
        Stmt::Return(None)
        | Stmt::Empty
        | Stmt::Break(_)
        | Stmt::Continue(_)
        | Stmt::Import { .. }
        | Stmt::Export(_)
        | Stmt::FunctionDecl { .. } => false,
        Stmt::VarDecl { init, .. } => init.as_ref().map(expr_has_yield).unwrap_or(false),
        Stmt::If {
            test,
            consequent,
            alternate,
        } => {
            expr_has_yield(test)
                || stmt_has_yield(consequent)
                || alternate.as_ref().map(|a| stmt_has_yield(a)).unwrap_or(false)
        }
        Stmt::While { test, body } | Stmt::DoWhile { body, test } => {
            expr_has_yield(test) || stmt_has_yield(body)
        }
        Stmt::With { object, body } => expr_has_yield(object) || stmt_has_yield(body),
        Stmt::Switch { discriminant, cases } => {
            expr_has_yield(discriminant)
                || cases.iter().any(|(label, body)| {
                    label.as_ref().map(expr_has_yield).unwrap_or(false)
                        || body.iter().any(stmt_has_yield)
                })
        }
        Stmt::ForOf {
            iterable, body, ..
        }
        | Stmt::ForIn {
            object: iterable,
            body,
            ..
        } => expr_has_yield(iterable) || stmt_has_yield(body),
        Stmt::Block(body) | Stmt::NoScopeBlock(body) => body.iter().any(stmt_has_yield),
        Stmt::Labeled(_, body) => stmt_has_yield(body),
        Stmt::Try {
            try_block,
            catch_block,
            finally_block,
            ..
        } => {
            try_block.iter().any(stmt_has_yield)
                || catch_block
                    .as_ref()
                    .map(|b| b.iter().any(stmt_has_yield))
                    .unwrap_or(false)
                || finally_block
                    .as_ref()
                    .map(|b| b.iter().any(stmt_has_yield))
                    .unwrap_or(false)
        }
    }
}

fn body_has_yield(body: &[Stmt]) -> bool {
    body.iter().any(stmt_has_yield)
}
