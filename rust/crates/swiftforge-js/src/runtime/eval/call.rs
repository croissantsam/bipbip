//! Calls: `f(…)`, `o.m(…)`, `f?.(…)` and `new C(…)`.
//!
//! `Interpreter` methods split out of `runtime/eval.rs` for size (see
//! `docs/engineering/rust-guidelines.md`). The dispatch arms in `eval` call
//! them; every branch, in the same order, and every host fast path are
//! unchanged.

use crate::ast::*;
use crate::error::*;
use crate::value::*;
use crate::runtime::*;

impl<'a> Interpreter<'a> {

    /// `callee(args)`.
    pub(crate) fn eval_call(&mut self, callee: &Expr, args: &[Expr], line: u32, env: &Env) -> Result<Value> {
        self.last_call_line = line;
        self.last_call_offset = callee_offset(callee);
        if crate::debug_flag!("SF_DEBUG_CALL") {
            LAST_CALLEE.with(|c| *c.borrow_mut() = format!("{:?}", callee));
            CURRENT_CALLEE.with(|c| *c.borrow_mut() = Some(format!("{:?}", callee)));
        }
        // Optional chaining call: obj?.method(...) short-circuits to
        // undefined when obj is null/undefined.
        if let Expr::OptionalChain {
            object,
            property,
            computed,
        } = callee
        {
            let base = self.eval(object, env)?;
            if matches!(base, Value::Undefined | Value::Null) {
                return Ok(Value::Undefined);
            }
            let key = self.member_key(property, *computed, env)?;
            let mut argv = Vec::new();
            for a in args {
                self.eval_arg(a, env, &mut argv)?;
            }
            let f = self.get_member(&base, &key)?;
            if matches!(f, Value::Undefined | Value::Null) {
                return Ok(Value::Undefined);
            }
            return self.call_with_this(base, f, argv);
        }
        // Method call: obj.method(...) binds `this` to obj.
        if let Expr::Member {
            object,
            property,
            computed,
        } = callee
        {
            return self.eval_method_call(object, property, *computed, args, env);
        }
        let f = self.eval(callee, env)?;
        if matches!(f, Value::Undefined) && crate::debug_flag!("SF_DEBUG_UNDEF") {
            eprintln!("UNDEF-CALLEE argc={}", args.len());
        }
        let mut argv = Vec::new();
        for a in args {
            self.eval_arg(a, env, &mut argv)?;
        }
        // Direct `eval(src)`: only when the call is literally `eval(...)`
        // and the name still resolves to the built-in, so a binding that
        // shadows `eval` keeps its own behaviour.
        // The parser spells a resolved identifier `IdentAt`, a
        // scoping-time name `Ident`.
        if let Expr::Ident(name) | Expr::IdentAt(name, _) = callee {
            if name.as_str() == "eval" && self.is_builtin_eval(&f) {
                return self.eval_source_value(argv.into_iter().next(), env);
            }
        }
        self.call(f, argv)
    }

    /// `obj.method(args)`: `this` is `obj`, and a host node's
    /// `dispatchEvent`, `click` and `attachShadow` run on the host first.
    pub(crate) fn eval_method_call(
        &mut self,
        object: &Expr,
        property: &Expr,
        computed: bool,
        args: &[Expr],
        env: &Env,
    ) -> Result<Value> {
        let this = self.eval(object, env)?;
        let key = self.member_key(property, computed, env)?;
        if matches!(this, Value::Undefined) && crate::debug_flag!("SF_DEBUG_UNDEF") {
            eprintln!("UNDEF-OBJECT key={} objexpr={:?} line={}", key, object, self.last_call_line);
        }
        let mut argv = Vec::new();
        for a in args {
            self.eval_arg(a, env, &mut argv)?;
        }
        // dispatchEvent on a *host DOM node*: run the propagation
        // phases synchronously (capture, target, bubble), as the
        // host's own dispatch does. Plain JS objects (e.g. a
        // PageElement wrapper with its own dispatchEvent method)
        // must still use their JS method.
        if key == "dispatchEvent" && self.ctx.get_prop(&this, "__nodeId").is_some() {
            let ev = argv.first().cloned().unwrap_or(Value::Undefined);
            return self.dispatch_event(this, ev);
        }
        // `.click()` on a host node: run the host side effect
        // (checkbox toggle) and dispatch a real `click` event —
        // bubbling, cancelable, trusted, with the event methods a
        // listener expects — so `.click()` and a host click are
        // indistinguishable to the page.
        if key == "click" && self.ctx.get_prop(&this, "__nodeId").is_some() {
            let _ = self.ctx.call_method(&this, "click", argv.clone());
            let ev = self.ctx.make_event("click", true, true).unwrap_or_else(|| {
                let ev = Value::object();
                if let Value::Object(o) = &ev {
                    o.borrow_mut().set("type", Value::string("click"));
                    o.borrow_mut().set("bubbles", Value::Bool(true));
                    o.borrow_mut().set("cancelable", Value::Bool(true));
                    o.borrow_mut().set("isTrusted", Value::Bool(true));
                }
                ev
            });
            let _ = self.dispatch_event(this, ev);
            return Ok(Value::Undefined);
        }
        // attachShadow: expose the host shadow root as the
        // standard `shadowRoot` property too.
        if key == "attachShadow" && self.ctx.get_prop(&this, "__nodeId").is_some() {
            let r = self.ctx.call_method(&this, &key, argv.clone());
            if let Some(Ok(shadow)) = &r {
                let _ = self.set_member(&this, "shadowRoot", shadow.clone());
            }
            return r.unwrap_or(Ok(Value::Undefined));
        }
        // Host method fast path.
        if let Some(r) = self.ctx.call_method(&this, &key, argv.clone()) {
            // Passe 2: run queued mutation callbacks.
            self.drain_mutation_callbacks();
            return r;
        }
        let f = self.get_member(&this, &key)?;
        if key == "getDerivedStateFromError" && crate::debug_flag!("SF_DEBUG_GDSFE") {
            let arg = argv.first().cloned().unwrap_or(Value::Undefined);
            let stack = self.stack_trace(12);
            let desc = if let Value::Object(o) = &arg { let b = o.borrow(); format!("obj{{message={:?}}}", b.get("message").map(|m| m.to_string())) } else { arg.to_string() };
            eprintln!("GDSFE arg={} stack=[{}]", desc, stack);
        }
        if crate::debug_flag!("SF_DEBUG_CALL") { eprintln!("CALL key={} argc={} this_is_obj={}", key, argv.len(), matches!(this, Value::Object(_))); }
        if matches!(f, Value::Undefined) && crate::debug_flag!("SF_DEBUG_UNDEF") {
            self.debug_undef_member(&this, &key, argv.len());
        }
        self.call_with_this(this, f, argv)
    }

    /// `f?.(args)`: still a method call when the callee is a member, so `a` is
    /// `this`.
    pub(crate) fn eval_optional_call(&mut self, callee: &Expr, args: &[Expr], env: &Env) -> Result<Value> {
        // `a?.b?.(x)` is still a method call: `a` is `this`, exactly as
        // in `a.b(x)`. Without the receiver a host method (`?.(…)` on
        // `addEventListener`) or a class method sees `undefined`.
        if let Expr::Member { object, property, computed }
        | Expr::OptionalChain { object, property, computed } = callee
        {
            let this = self.eval(object, env)?;
            if matches!(this, Value::Undefined | Value::Null) {
                return Ok(Value::Undefined);
            }
            let key = self.member_key(property, *computed, env)?;
            let mut argv = Vec::new();
            for a in args {
                self.eval_arg(a, env, &mut argv)?;
            }
            if let Some(r) = self.ctx.call_method(&this, &key, argv.clone()) {
                self.drain_mutation_callbacks();
                return r;
            }
            let f = self.get_member(&this, &key)?;
            if matches!(f, Value::Undefined | Value::Null) {
                return Ok(Value::Undefined);
            }
            return self.call_with_this(this, f, argv);
        }
        let f = self.eval(callee, env)?;
        if matches!(f, Value::Undefined | Value::Null) {
            return Ok(Value::Undefined);
        }
        let mut argv = Vec::new();
        for a in args { self.eval_arg(a, env, &mut argv)?; }
        self.call(f, argv)
    }

    /// `new C(args)`.
    pub(crate) fn eval_new(&mut self, callee: &Expr, args: &[Expr], env: &Env) -> Result<Value> {
        let f = self.eval(callee, env)?;
        // `new C(...deps)` splices the array the way a call does:
        // Angular builds every service with `new Klass(...ju(deps))`,
        // and a spread read as one argument leaves the constructor
        // with no dependencies at all.
        let mut argv = Vec::new();
        for a in args {
            self.eval_arg(a, env, &mut argv)?;
        }
        self.construct(f, argv)
    }

    /// The `SF_DEBUG_UNDEF` trace for a member call that read `undefined`: it
    /// names the receiver's own keys and up to three prototype links.
    fn debug_undef_member(&self, this: &Value, key: &str, argc: usize) {
        let stack = self.stack_trace(6);
        let keys = if let Value::Object(o) = this { o.borrow().keys().join(",") } else { String::new() };
        // The prototype's own keys name the kind of object:
        // `add,size,has` is a Set, `constructor,next,return` an
        // iterator, and so on.
        let mut chain = Vec::new();
        let mut cur = match this {
            Value::Object(o) => o.borrow().proto.clone(),
            _ => None,
        };
        for _ in 0..3 {
            let Some(Value::Object(p)) = cur else { break };
            let b = p.borrow();
            let k = b.keys();
            if k.is_empty() {
                cur = b.proto.clone();
                continue;
            }
            chain.push(format!("[{}]", k.join(",")));
            cur = b.proto.clone();
        }
        eprintln!("UNDEF-MEMBER key={} this={} keys=[{}] proto={} argc={} line={} offset={} stack=[{}]", key, this.to_string(), keys, chain.join("<"), argc, self.last_call_line, self.last_call_offset, stack);
    }
}
