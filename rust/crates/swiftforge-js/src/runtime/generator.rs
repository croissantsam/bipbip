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

mod assign;
mod detect;
mod drive;
mod expr;
mod literals;
mod loops;
mod stmt;

use drive::*;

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
