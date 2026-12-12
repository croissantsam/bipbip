//! Function calls and construction.
//!
//! Split out of runtime.rs. `Interpreter` methods; `pub(crate)` so sibling
//! submodules and the parent can call them. Access the parent's private free
//! helpers, thread_locals, and `Interpreter` fields via `use crate::runtime::*`.

use std::cell::RefCell;
use std::rc::Rc;
use crate::ast::*;
use crate::value::*;
use crate::runtime::*;

impl<'a> Interpreter<'a> {

    pub(crate)     fn call(&mut self, f: Value, args: Vec<Value>) -> Result<Value> {
        self.call_with_this(Value::Undefined, f, args)
    }

    /// The realm's global object: what a sloppy-mode call with no receiver
    /// uses as `this`. In a browser that is the page's or the frame's `window`.
    ///
    /// A bare interpreter's `globalThis` is a synthetic object (see
    /// `install_global_this`): it answers property reads and mirrors writes,
    /// but it is not a `this` value yet, because this engine does not inherit
    /// strict mode into a nested function. Saying so here keeps a strict
    /// function's `this` undefined, which is the one behaviour that is already
    /// right.
    pub(crate) fn global_this_value(&self) -> Value {
        {
            let g = self.global.borrow();
            if let Some(v) = g.get("window") {
                return v;
            }
            if let Some(v) = g.get("globalThis") {
                let synthetic = match &v {
                    Value::Object(o) => matches!(
                        o.borrow().get("__syntheticGlobal"),
                        Some(Value::Bool(true))
                    ),
                    _ => false,
                };
                if !synthetic {
                    return v;
                }
            }
        }
        self.ctx
            .get_global("globalThis")
            .or_else(|| self.ctx.get_global("window"))
            .unwrap_or(Value::Undefined)
    }

    pub(crate)     fn call_with_this(&mut self, this: Value, f: Value, args: Vec<Value>) -> Result<Value> {
        self.profile.calls += 1;
        // A sloppy function called with no receiver gets the global object as
        // `this`; a strict one keeps `undefined`. Bundles depend on this: this
        // app's webpack bootstrap publishes its runtime through `this`.
        if crate::debug_flag!("SF_DEBUG_WINTHIS") {
            let is_win = match &this {
                Value::Object(o) => matches!(o.borrow().get("__isWindow"), Some(Value::Bool(true))),
                _ => false,
            };
            if is_win {
                let kind = match &f {
                    Value::Function(func) => match func.as_ref() {
                        Function::User { name, params, .. } => format!("user {:?}/{}", name, params.len()),
                        Function::Bytecode { name, params, .. } => {
                            format!("bytecode {:?}/{}", name, params)
                        }
                        Function::Native(_) => "native".to_string(),
                        Function::Bound { .. } => "bound".to_string(),
                    },
                    other => format!("other {}", other.type_of()),
                };
                let stack = self.stack_trace(6);
                eprintln!("WINTHIS2 callee={} stack=[{}]", kind, stack);
            }
        }
        let this = match &f {
            Value::Function(func) if matches!(this, Value::Undefined | Value::Null) => {
                match func.as_ref() {
                    Function::User { strict: false, .. } => self.global_this_value(),
                    _ => this,
                }
            }
            _ => this,
        };
        // Host method on a non-function value?
        match &f {
            Value::Function(func) => match func.as_ref() {
                // Native functions recurse through Rust (`promise_then_chain`
                // resuming a coroutine, `Array.prototype.forEach` calling back)
                // and no user frame counts those. Refuse at the stack floor so a
                // run-away chain becomes the browser's RangeError, not an abort.
                Function::Native(nf) => nf(self, this, args),
                // A compiled body runs as one VM activation, in its own slots.
                // The walker counts it as a frame so a runaway recursion still
                // answers the browser's RangeError.
                Function::Bytecode {
                    chunk,
                    closure,
                    strict,
                    ..
                } => {
                    let this = if matches!(this, Value::Undefined | Value::Null) && !*strict {
                        self.global_this_value()
                    } else {
                        this
                    };
                    self.depth += 1;
                    if self.depth > MAX_DEPTH {
                        self.depth -= 1;
                        return Err(Error::new("RangeError: call stack exceeded"));
                    }
                    let r = self.invoke_bytecode(chunk.clone(), closure.clone(), this, args);
                    self.depth -= 1;
                    r
                }
                // A bound function: the bound `this` and leading arguments
                // apply, and the target runs as usual.
                Function::Bound { target, this: bound_this, args: bound_args } => {
                    let mut all = bound_args.clone();
                    all.extend(args);
                    let t = target.clone();
                    let bt = bound_this.clone();
                    self.call_with_this(bt, t, all)
                }
                // Calling a `function*` only builds the generator: parameters
                // are bound and declarations hoisted, but no body statement
                // runs until the first `.next()`.
                Function::User {
                    name,
                    params,
                    body,
                    closure,
                    this: bound_this,
                    async_,
                    generator: true,
                    ..
                } => {
                    if *async_ {
                        return Err(Error::new(
                            "TypeError: async generators are not supported",
                        ));
                    }
                    crate::runtime::generator::create_generator(
                        self,
                        name.clone(),
                        params.clone(),
                        body.clone(),
                        closure.clone(),
                        bound_this.clone().unwrap_or(this),
                        args,
                    )
                }
                Function::User {
                    name,
                    params,
                    body,
                    closure,
                    this: bound_this,
                    async_,
                    ..
                } => {
                    if crate::debug_flag!("SF_DEBUG_CALL") { eprintln!("USERCALL2 name={:?} async={:?} argc={} this={}", name, async_, params.len(), this.to_string()); }
                    // An async body runs as a coroutine, so `await` on a promise
                    // that settles later suspends it (and the caller keeps its
                    // promise) instead of blocking the interpreter forever.
                    if *async_ {
                        return crate::runtime::generator::create_coroutine(
                            self,
                            name.clone(),
                            params.clone(),
                            body.clone(),
                            closure.clone(),
                            bound_this.clone().unwrap_or(this),
                            args,
                        );
                    }
                    if name.as_deref() == Some("Oe") && crate::debug_flag!("SF_DEBUG_OE") {
                        match args.first() {
                            Some(Value::Object(o)) => {
                                let b = o.borrow();
                                let parts: Vec<String> = b.keys().iter().map(|k| format!("{}={}", k, b.get(k).map(|v| v.to_string()).unwrap_or_default())).collect();
                                eprintln!("OE props{{{}}}", parts.join(", "));
                            }
                            other => eprintln!("OE arg0={:?}", other.map(|v| v.to_string())),
                        }
                    }
                    if name.as_deref() == Some("Eo") && crate::debug_flag!("SF_DEBUG_ICON") {
                        let d3 = match args.get(3) { Some(Value::Object(o)) => { let b=o.borrow(); format!("obj[{}]", b.keys().join(",")) } other => format!("{:?}", other.map(|v| v.to_string())) };
                        let d4 = match args.get(4) { Some(Value::Object(o)) => { let b=o.borrow(); format!("obj[{}]", b.keys().join(",")) } other => format!("{:?}", other.map(|v| v.to_string())) };
                        eprintln!("EO props={} second={}", d3, d4);
                    }
                    if crate::debug_flag!("SF_DEBUG_ICON") && params.len() == 2 {
                        let d0 = match args.first() { Some(Value::Object(o)) => { let b=o.borrow(); format!("obj[{}]", b.keys().join(",")) } other => format!("{:?}", other.map(|v| v.to_string())) };
                        let d1 = match args.get(1) { Some(Value::Object(o)) => { let b=o.borrow(); format!("obj[{}]", b.keys().join(",")) } other => format!("{:?}", other.map(|v| v.to_string())) };
                        if d0.contains("iconNode") || d1.contains("iconNode") || d0 == "Some(\"function\")" {
                            eprintln!("ICON3 name={:?} arg0={} arg1={}", name, d0, d1);
                        }
                    }
                    if name.as_deref() == Some("getDerivedStateFromError") && crate::debug_flag!("SF_DEBUG_GDSFE") {
                        let arg = args.first().cloned().unwrap_or(Value::Undefined);
                        let stack = self.stack_trace(12);
                        let desc = if let Value::Object(o) = &arg { let b = o.borrow(); format!("obj{{message={:?}}}", b.get("message").map(|m| m.to_string())) } else { arg.to_string() };
                        eprintln!("GDSFE name={:?} arg={} stack=[{}]", name, desc, stack);
                    }
                    if let Some(watch) = debug_watch() {
                        if name.as_deref() == Some(watch.as_str()) {
                            let argv: Vec<String> = args
                                .iter()
                                .map(|v| match v {
                                    Value::Object(o) => {
                                        let b = o.borrow();
                                        format!("obj{{{}}}", b.keys().join(","))
                                    }
                                    other => other.to_string(),
                                })
                                .collect();
                            eprintln!("ENTER {watch} argc={} args=[{}]", args.len(), argv.join(", "));
                        }
                    }
                    self.depth += 1;
                    // Depth alone is not enough: in unoptimized builds a frame
                    // costs tens of kilobytes, so the native stack can run out
                    // before 256 calls. Budget the real stack as well.
                    if self.depth > MAX_DEPTH || crate::runtime::stack::below_floor(self.stack_floor) {
                        self.depth -= 1;
                        return Err(Error::new("RangeError: call stack exceeded"));
                    }
                    // A class constructor invoked with an existing host element
                    // as `this` (custom-element upgrade) needs the prototype
                    // link that `new` would normally install.
                    if let Value::Object(obj) = &this {
                        let is_host = obj.borrow().get("__nodeId").is_some();
                        let has_proto = obj.borrow().proto.is_some();
                        if is_host && !has_proto {
                            let proto = fn_proto_get_or_create(func);
                            obj.borrow_mut().proto = Some(proto);
                        }
                    }
                    let call_env = Scope::with_capacity(params.len(), Some(closure.clone()));
                    {
                        // One borrow for every parameter; the argument list is
                        // moved into the frame and only turned into an
                        // `arguments` array if something reads it.
                        let mut scope = call_env.borrow_mut();
                        for (i, p) in params.iter().enumerate() {
                            let v = args.get(i).cloned().unwrap_or(Value::Undefined);
                            scope.define(p.clone(), v);
                        }
                        scope.set_arguments(args);
                    }
                    let prev_this = self.this.replace(bound_this.clone().unwrap_or(this));
                    self.call_stack.push((name.clone(), self.current_module_rc.clone()));
                    let result = self.exec_body(body, &call_env);
                    if let Ok(Completion::Throw(v)) = &result {
                        if crate::debug_flag!("SF_DEBUG_THROW") {
                            let stack = self.stack_trace(10);
                            let desc = match v {
                                Value::Object(o) => {
                                    let b = o.borrow();
                                    let msg = b.get("message").map(|m| m.to_string()).unwrap_or_default();
                                    format!("obj{{message={msg:?} keys=[{}]}}", b.keys().join(","))
                                }
                                other => other.to_string(),
                            };
                            eprintln!("THROW name={:?} async={} off={} value={} stack=[{}]", name, async_, self.last_call_offset, desc, stack);
                        }
                    }
                    self.call_stack.pop();
                    self.this = prev_this;
                    self.depth -= 1;
                    // A call that returns drops its frame; if the frame was only
                    // kept alive by a function it binds (the classic cycle),
                    // reclaim it here instead of leaking it until the next
                    // script ends. Cheap when nothing is due.
                    self.gc_safepoint();
                    let value = match result? {
                        Completion::Return(v) => v,
                        Completion::Throw(v) => {
                            if *async_ {
                                let p = self.new_promise();
                                self.reject_promise(p.clone(), v)?;
                                return Ok(Value::Promise(p));
                            }
                            return Err(self.throw_to_error(v));
                        }
                        Completion::Normal | Completion::Break(_) | Completion::Continue(_) => Value::Undefined,
                    };
                    if crate::debug_flag!("SF_DEBUG_RETUNDEF") {
                        if matches!(value, Value::Undefined) && !*async_ {
                            let stack = self.stack_trace(6);
                            eprintln!("RETUNDEF name={:?} off={} stack=[{}]", name, self.last_call_offset, stack);
                        }
                    }
                    if let Some(watch) = debug_watch() {
                        if name.as_deref() == Some(watch.as_str()) {
                            let desc = match &value {
                                Value::Promise(p) => format!("Promise(state={:?})", p.borrow().state),
                                Value::Object(o) => format!("obj{{{}}}", o.borrow().keys().join(",")),
                                other => other.to_string(),
                            };
                            eprintln!("RETURN {watch} async={} value={}", async_, desc);
                        }
                    }
                    if *async_ {
                        // M4: async runs synchronously; wrap the result in a
                        // fulfilled promise (await of pending is not suspended).
                        let p = self.new_promise();
                        self.resolve_promise(p.clone(), value)?;
                        Ok(Value::Promise(p))
                    } else {
                        Ok(value)
                    }
                }
            },
            _ => {
                // Proxy: the `apply` trap decides; with no trap, call the target.
                if let Some((target, handler)) = crate::runtime::proxy::proxy_of(&f) {
                    if let Some(trap) = self.proxy_trap(&handler, "apply")? {
                        return self.invoke(
                            Value::Undefined,
                            trap,
                            vec![target, this.clone(), Value::array(args.clone())],
                        );
                    }
                    return self.call_with_this(this, target, args);
                }
                if let Value::Object(o) = &f {
                    let trap = o.borrow().get("__call").cloned();
                    if let Some(t) = trap {
                        return self.call_with_this(this, t, args);
                    }
                }
                let module = self.current_module.clone().or_else(|| self.last_module.clone()).unwrap_or_default();
                let line = self.last_call_line;
                let off = self.last_call_offset;
                let stack = {
                    let depth = crate::debug_num!("SF_STACK_DEPTH", 8) as usize;
                    self.stack_trace(depth as usize)
                };
                if crate::debug_flag!("SF_DEBUG_CALL") {
                    let ce = CURRENT_CALLEE.with(|c| c.borrow().clone()).unwrap_or_else(|| LAST_CALLEE.with(|c| c.borrow().clone()));
                    let stack = self.stack_trace(12);
                    eprintln!("NOTFN f={:?} off={} line={} callee={} stack=[{}]", f, off, line, ce, stack);
                }
                // Maybe a host object with a call trap; otherwise error.
                Err(Error::new(format!(
                    "TypeError: {} is not a function (module {} line {} offset {} stack [{}])",
                    f.to_string(),
                    module,
                    line,
                    off,
                    stack
                )))
            }
        }
    }

    pub(crate)     fn construct(&mut self, f: Value, args: Vec<Value>) -> Result<Value> {
        self.construct_with_new_target(f, args, None)
    }

    /// `Reflect.construct(target, args, newTarget)` builds the instance from
    /// `newTarget.prototype`, not from `target.prototype`. Babel's
    /// `_createSuper` re-enters the parent constructor this way, so ignoring
    /// the third argument gave the instance the *parent's* prototype and the
    /// subclass lost its own methods (`render` among them).
    pub(crate)     fn construct_with_new_target(
        &mut self,
        f: Value,
        args: Vec<Value>,
        new_target: Option<Value>,
    ) -> Result<Value> {
        // Proxy: the `construct` trap decides; with no trap, construct the
        // target with the same arguments.
        if let Some((target, handler)) = crate::runtime::proxy::proxy_of(&f) {
            if let Some(trap) = self.proxy_trap(&handler, "construct")? {
                return self.invoke(Value::Undefined, trap, vec![target, Value::array(args)]);
            }
            return self.construct_with_new_target(target, args, new_target);
        }
        // `new` on a bound function constructs the target: the bound `this` is
        // ignored, and the instance's prototype is the target's.
        if let Value::Function(func) = &f {
            if let Function::Bound { target, args: bound_args, .. } = func.as_ref() {
                let mut all = bound_args.clone();
                all.extend(args);
                let t = target.clone();
                return self.construct_with_new_target(t, all, new_target);
            }
        }
        // `new` on a user function: fresh `this` object linked to the
        // constructor's `.prototype` (prototype chain for methods).
        if let Value::Function(func) = &f {
            if let Function::User { generator: true, .. } = func.as_ref() {
                // A generator function is not a constructor; `new g()` throws
                // in JS instead of handing back a generator object.
                return Err(type_error("generator is not a constructor"));
            }
            if matches!(
                func.as_ref(),
                Function::User { .. } | Function::Bytecode { .. }
            ) {
                // The instance's prototype comes from `newTarget` when
                // `Reflect.construct` gave one, else from the constructor.
                let proto = match &new_target {
                    Some(Value::Function(nt)) => fn_proto_get_or_create(nt),
                    _ => fn_proto_get_or_create(func),
                };
                let obj = match &proto {
                    Value::Object(p) => match p.borrow().get("__customTag") {
                        Some(Value::String(tag)) => {
                            self.ctx.create_element(&tag).unwrap_or_else(Value::object)
                        }
                        _ => Value::object(),
                    },
                    _ => Value::object(),
                };
                // Ensure prototype exists so methods assigned inside the
                // constructor body (and class methods) are visible on `this`.
                if let Value::Object(oo) = &obj {
                    oo.borrow_mut().proto = Some(proto.clone());
                }
                let prev_new_target = std::mem::replace(
                    &mut self.new_target,
                    Some(new_target.clone().unwrap_or_else(|| f.clone())),
                );
                let r = self.call_with_this(obj.clone(), f, args);
                self.new_target = prev_new_target;
                let r = r?;
                // A constructor that returns any object wins over `this`; a
                // function is an object too (`new Function(...)` answers the
                // compiled function, not an instance of `Function`).
                return Ok(match r {
                    Value::Object(_) | Value::Promise(_) | Value::Function(_) => r,
                    _ => obj,
                });
            }
        }
        // Native constructor (e.g. new Date()): create a fresh `this` object so
        // the constructor can distinguish `new` from a plain call and so the
        // result follows the [[Construct]] rule (use the returned object, else
        // the freshly created one).
        let obj = Value::object();
        if let (Some(Value::Function(nt)), Value::Object(o)) = (&new_target, &obj) {
            o.borrow_mut().proto = Some(fn_proto_get_or_create(nt));
        }
        let wrapper = self.wrapper_kind(&f);
        let previous_construct = std::mem::replace(&mut self.native_construct, true);
        let r = self.call_with_this(obj.clone(), f, args);
        self.native_construct = previous_construct;
        let r = r?;
        Ok(match r {
            Value::Object(_) | Value::Promise(_) | Value::Function(_) => r,
            // `new Number(2)` / `new String('x')` / `new Boolean(true)`: a
            // wrapper constructor answered a primitive, so the object it was
            // handed becomes the wrapper, with that primitive boxed in it and
            // its class giving it the constructor's prototype. A plain call
            // passes no receiver, so `Number.call(o, 2)` leaves `o` alone.
            prim => match wrapper {
                Some(kind) => {
                    if let Value::Object(o) = &obj {
                        let mut o = o.borrow_mut();
                        o.class = kind.name().to_string();
                        o.boxed = Some(prim);
                    }
                    obj
                }
                None => obj,
            },
        })
    }
}
