//! Expression evaluation.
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
use crate::runtime::objects::{mark_regexp_literal, operator_operands, unboxed};

impl<'a> Interpreter<'a> {

    pub(crate)     fn eval(&mut self, expr: &Expr, env: &Env) -> Result<Value> {
        self.tick()?;
        self.profile.evals += 1;
        match expr {
            Expr::Number(n) => Ok(Value::Number(*n)),
            Expr::String(s) => Ok(Value::string(s.clone())),
            Expr::Bool(b) => Ok(Value::Bool(*b)),
            Expr::Null => Ok(Value::Null),
            Expr::Undefined => Ok(Value::Undefined),
            Expr::This => Ok(self.this.clone().unwrap_or(Value::Undefined)),
            Expr::Ident(name) => self.eval_ident(name, 0, env),
            Expr::IdentAt(name, off) => self.eval_ident(name, *off, env),
            Expr::Array(elems) => {
                let mut out = Vec::new();
                for e in elems {
                    match e {
                        Some(Expr::Spread(inner)) => {
                            let v = self.eval(inner, env)?;
                            out.extend(crate::runtime::objects::spread_values(&v));
                        }
                        Some(e) => out.push(self.eval(e, env)?),
                        None => out.push(Value::Undefined),
                    }
                }
                Ok(Value::array(out))
            }
            Expr::Object(props) => {
                let obj = Value::object();
                for (k, v) in props {
                    let val = self.eval(v, env)?;
                    if k == "\u{0}spread" {
                        // Object spread: merge source properties.
                        if let Value::Object(src) = &val {
                            let src = src.borrow();
                            let mut dst = obj.as_object().borrow_mut();
                            for (sk, sv) in src.ordered() {
                                dst.set(&sk, sv);
                            }
                            if src.is_array {
                                for (i, el) in src.elements.iter().enumerate() {
                                    dst.set(&i.to_string(), el.clone());
                                }
                            }
                        }
                    } else if k == "\u{0}computed" {
                        if let Value::Object(pair) = &val {
                            let elems = pair.borrow().elements.clone();
                            if elems.len() == 2 {
                                let key = self.property_key(&elems[0])?;
                                obj.as_object().borrow_mut().set(&key, elems[1].clone());
                            }
                        }
                    } else if k == "__proto__" {
                        obj.as_object().borrow_mut().proto = if matches!(val, Value::Null | Value::Undefined) { None } else { Some(val) };
                    } else if k == "\u{0}getter" || k == "\u{0}setter" {
                        // Accessor sentinel: val is [key, fn].
                        if let Value::Object(pair) = &val {
                            let elems = pair.borrow().elements.clone();
                            if elems.len() == 2 {
                                let key = self.property_key(&elems[0])?;
                                let mut o = obj.as_object().borrow_mut();
                                if k == "\u{0}getter" {
                                    o.set_accessor(&key, elems[1].clone());
                                } else {
                                    o.set_setter(&key, elems[1].clone());
                                }
                            }
                        }
                    } else {
                        obj.as_object().borrow_mut().set(k, val);
                    }
                }
                mark_regexp_literal(&obj);
                Ok(obj)
            }
            Expr::Function {
                name,
                is_method,
                params,
                body,
                async_,
                generator,
            } => {
                // A named function expression binds its own name in a scope
                // between the function and its closure: `(function f() {
                // return f; })` can call itself and the name is not visible
                // outside. A declaration (`Stmt::FunctionDecl`) defines the
                // name where it is declared instead, so only this path adds
                // the extra scope.
                // A method is not a named function expression: `{ c() {
                // return c; } }` reads the enclosing `c`. Binding the method
                // name in a scope of its own made the minified Svelte bundle's
                // `let c` unreachable from inside its own method `c()`, so a
                // todo item appended a *function* instead of its `<div>`.
                let closure = match name {
                    Some(n) if !*is_method => {
                        let scope = Scope::new(Some(env.clone()));
                        scope
                            .borrow_mut()
                            .define(n.clone(), Value::Undefined);
                        scope
                    }
                    Some(_) | None => env.clone(),
                };
                let f = Value::Function(crate::runtime::gc::function(Function::User {
                    name: name.as_ref().map(|n| std::rc::Rc::from(n.as_str())),
                    params: std::rc::Rc::new(params.clone()),
                    body: Rc::new(body.clone()),
                    closure: closure.clone(),
                    // Regular function expressions have dynamic `this`
                    // (determined by the call site), like declarations. Only
                    // arrows capture lexical `this`.
                    this: None,
                    async_: *async_,
                    generator: *generator,
                    strict: crate::runtime::body_is_strict(&body),
                }));
                if let Some(n) = name {
                    if !*is_method {
                        closure.borrow_mut().define(n.clone(), f.clone());
                    }
                }
                Ok(f)
            }
            Expr::Arrow {
                params,
                body,
                async_,
            } => {
                let body_stmts = match body.as_ref() {
                    ArrowBody::Expr(e) => vec![Stmt::Return(Some(e.clone()))],
                    ArrowBody::Block(b) => b.clone(),
                };
                Ok(Value::Function(crate::runtime::gc::function(Function::User {
                    name: None,
                    params: std::rc::Rc::new(params.clone()),
                    body: Rc::new(body_stmts),
                    closure: env.clone(),
                    this: self.this.clone(),
                    async_: *async_,
                    generator: false,
                    // An arrow never rebinds `this`; the flag is unused.
                    strict: true,
                })))
            }
            // A generator body is run by the resumable executor in
            // `runtime/generator.rs`; reaching a `yield` here means it appears
            // in a function that is not a generator, which JS rejects.
            Expr::Yield(_) => Err(Error::new("SyntaxError: yield outside a generator")),
            Expr::Await(inner) => {
                let v = self.eval(inner, env)?;
                self.await_value(v)
            }
            Expr::Template(parts) => {
                let mut s = String::new();
                for part in parts {
                    match part {
                        TemplatePart::Literal(t) => s.push_str(t),
                        TemplatePart::Expr(e) => {
                            let v = self.eval(e, env)?;
                            s.push_str(&self.to_primitive(&v, true)?.to_string());
                        }
                    }
                }
                Ok(Value::string(s))
            }
            Expr::Spread(_) => Ok(Value::Undefined),
            Expr::Unary { op, expr } => {
                // typeof must not throw on undefined identifiers.
                if *op == UnaryOp::Typeof {
                    let v = match expr.as_ref() {
                        Expr::Ident(name) | Expr::IdentAt(name, _) => env
                            .borrow()
                            .get(name)
                            .or_else(|| self.ctx.get_global(name))
                            .unwrap_or(Value::Undefined),
                        other => self.eval(other, env)?,
                    };
                    return Ok(Value::string(v.type_of()));
                }
                // `delete obj.prop` / `delete obj[key]` must actually remove
                // the property; deleting anything else is a no-op returning true.
                if *op == UnaryOp::Delete {
                    if let Expr::Member { object, property, computed } = expr.as_ref() {
                        let o = self.eval(object, env)?;
                        let key = self.member_key(property, *computed, env)?;
                        self.delete_property(&o, &key)?;
                        return Ok(Value::Bool(true));
                    }
                    return Ok(Value::Bool(true));
                }
                let v = self.eval(expr, env)?;
                // `-new Number(2)` is `-2`: numeric unary operators unbox a
                // wrapper, while `!`/`typeof` must still see the object.
                if matches!(op, UnaryOp::Neg | UnaryOp::Plus | UnaryOp::BitNot) {
                    let v = unboxed(&v);
                    // Numeric unary operators run ToPrimitive with the number
                    // hint first: `+new Date(...)` is its time value, not NaN.
                    let v = match &v {
                        Value::Object(_) | Value::Function(_) | Value::Promise(_) => {
                            self.to_number_primitive(&v)?
                        }
                        _ => v,
                    };
                    apply_unary(*op, &v)
                } else {
                    apply_unary(*op, &v)
                }
            }
            Expr::Update { op, prefix, expr } => self.eval_update(*op, *prefix, expr, env),
            Expr::Binary { op, left, right } => {
                let l = self.eval(left, env)?;
                let r = self.eval(right, env)?;
                if *op == BinaryOp::InstanceOf {
                    return Ok(Value::Bool(self.instanceof_value(&l, &r)));
                }
                if *op == BinaryOp::In {
                    let key = self.property_key(&l)?;
                    return Ok(Value::Bool(self.property_in(&r, &key)?));
                }
                if *op == BinaryOp::Add {
                    return self.add_values(&l, &r);
                }
                self.binary_values(*op, &l, &r)
            }
            Expr::Comma(left, right) => {
                self.eval(left, env)?;
                self.eval(right, env)
            }
            Expr::Logical { op, left, right } => {
                let l = self.eval(left, env)?;
                match op {
                    LogicalOp::And => {
                        if l.is_truthy() {
                            self.eval(right, env)
                        } else {
                            Ok(l)
                        }
                    }
                    LogicalOp::Or => {
                        if l.is_truthy() {
                            Ok(l)
                        } else {
                            self.eval(right, env)
                        }
                    }
                    LogicalOp::Coalesce => {
                        if matches!(l, Value::Undefined | Value::Null) {
                            self.eval(right, env)
                        } else {
                            Ok(l)
                        }
                    }
                }
            }
            Expr::Assign { op, target, value } => self.eval_assign(*op, target, value, env),
            Expr::Conditional {
                test,
                consequent,
                alternate,
            } => {
                if self.eval(test, env)?.is_truthy() {
                    self.eval(consequent, env)
                } else {
                    self.eval(alternate, env)
                }
            }
            Expr::Call { callee, args, line } => {
                self.last_call_line = *line;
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
                } = callee.as_ref()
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
                } = callee.as_ref()
                {
                    let this = self.eval(object, env)?;
                    let key = self.member_key(property, *computed, env)?;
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
                        let stack = self.stack_trace(6);
                        let keys = if let Value::Object(o) = &this { o.borrow().keys().join(",") } else { String::new() };
                        // The prototype's own keys name the kind of object:
                        // `add,size,has` is a Set, `constructor,next,return` an
                        // iterator, and so on.
                        let mut chain = Vec::new();
                        let mut cur = match &this {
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
                        eprintln!("UNDEF-MEMBER key={} this={} keys=[{}] proto={} argc={} line={} offset={} stack=[{}]", key, this.to_string(), keys, chain.join("<"), argv.len(), self.last_call_line, self.last_call_offset, stack);
                    }
                    return self.call_with_this(this, f, argv);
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
                if let Expr::Ident(name) | Expr::IdentAt(name, _) = callee.as_ref() {
                    if name.as_str() == "eval" && self.is_builtin_eval(&f) {
                        return self.eval_source_value(argv.into_iter().next(), env);
                    }
                }
                self.call(f, argv)
            }
            Expr::Member {
                object,
                property,
                computed,
            } => {
                let o = self.eval(object, env)?;
                let key = self.member_key(property, *computed, env)?;
                self.get_member(&o, &key)
            }
            Expr::OptionalChain {
                object,
                property,
                computed,
            } => {
                let o = self.eval(object, env)?;
                if matches!(o, Value::Undefined | Value::Null) {
                    return Ok(Value::Undefined);
                }
                let key = self.member_key(property, *computed, env)?;
                let v = self.get_member(&o, &key);
                v
            }
            Expr::OptionalCall { callee, args, .. } => {
                // `a?.b?.(x)` is still a method call: `a` is `this`, exactly as
                // in `a.b(x)`. Without the receiver a host method (`?.(…)` on
                // `addEventListener`) or a class method sees `undefined`.
                if let Expr::Member { object, property, computed }
                | Expr::OptionalChain { object, property, computed } = callee.as_ref()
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
            Expr::New { callee, args } => {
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
        }
    }

    pub(crate)     fn eval_ident(&mut self, name: &str, off: usize, env: &Env) -> Result<Value> {
        if let Some(v) = env.borrow().get(name) {
            return Ok(v);
        }
        // `new.target` is a meta-property, not a variable: the constructor of
        // the `new` call in progress (the whole `super()` chain sees it), and
        // `undefined` outside one.
        if name == "new.target" {
            return Ok(self.new_target.clone().unwrap_or(Value::Undefined));
        }
        if let Some(v) = self.ctx.get_global(name) {
            return Ok(v);
        }
        // `window` is the global object: a property set on it is also a global
        // binding (browser semantics).
        if let Some(win) = self.global.borrow().get("window") {
            if let Value::Object(wo) = &win {
                if let Some(v) = wo.borrow().get(name) {
                    return Ok(v.clone());
                }
            }
        }
        if off > 0 {
            Err(Error::new(format!("ReferenceError: {name} is not defined (offset {off})")))
        } else {
            Err(Error::new(format!("ReferenceError: {name} is not defined")))
        }
    }

    pub(crate)     fn eval_arg(&mut self, a: &Expr, env: &Env, out: &mut Vec<Value>) -> Result<()> {
        if let Expr::Spread(inner) = a {
            let v = self.eval(inner, env)?;
            out.extend(crate::runtime::objects::spread_values(&v));
        } else {
            out.push(self.eval(a, env)?);
        }
        Ok(())
    }

    pub(crate)     fn member_key<'k>(
        &mut self,
        property: &'k Expr,
        computed: bool,
        env: &Env,
    ) -> Result<std::borrow::Cow<'k, str>> {
        if computed {
            let p = self.eval(property, env)?;
            Ok(std::borrow::Cow::Owned(self.property_key(&p)?))
        } else {
            match property {
                // Borrow the AST's own property name: member access must not
                // allocate, it is the single most frequent expression.
                Expr::String(s) => Ok(std::borrow::Cow::Borrowed(s.as_str())),
                _ => Ok(std::borrow::Cow::Owned(self.eval(property, env)?.to_string())),
            }
        }
    }

    pub(crate)     fn eval_update(&mut self, op: UpdateOp, prefix: bool, target: &Expr, env: &Env) -> Result<Value> {
        let t = self.resolve_target(target, env)?;
        // `n++` on a wrapper is `ToNumber(ToPrimitive(n))`, as in JS.
        let cur = self.read_target(&t, env)?;
        let n = unboxed(&cur).to_number();
        let new = match op {
            UpdateOp::Inc => n + 1.0,
            UpdateOp::Dec => n - 1.0,
        };
        self.write_target(&t, Value::Number(new), env)?;
        Ok(if prefix { Value::Number(new) } else { Value::Number(n) })
    }

    pub(crate)     fn instanceof_value(&self, l: &Value, r: &Value) -> bool {
        let target = self.ctor_prototype(r).unwrap_or_else(|| r.clone());
        // An array is known by its class, not by the realm's `Array.prototype`:
        // a callback defined in a frame may run on the parent interpreter,
        // whose `Array.prototype` is a different object, and the identity walk
        // below would then say an array is not an Array.
        if let Value::Object(o) = l {
            if o.borrow().is_array {
                if let Value::Object(t) = &target {
                    if t.borrow().get("__arrayInterface").is_some() {
                        return true;
                    }
                }
            }
        }
        // A DOM node wrapper's prototype chain is the engine's wrapper class,
        // not `Element.prototype`, so `node instanceof Element`/`Node` would
        // be false. The interface prototypes carry markers, so the answer does
        // not depend on which realm's `Element` the script used.
        if let Value::Object(o) = l {
            let (is_node, is_element) = {
                let b = o.borrow();
                (b.get("__nodeId").is_some(), b.get("__tag").is_some())
            };
            if is_node {
                if let Value::Object(t) = &target {
                    let b = t.borrow();
                    if b.get("__domNodeInterface").is_some()
                        || (is_element && b.get("__domElementInterface").is_some())
                    {
                        return true;
                    }
                }
            }
        }
        // A function value is an object too: its chain starts at its parent
        // class (when it has one) and continues through `Function.prototype`,
        // so `f instanceof Function` and `f instanceof Object` hold. Without
        // this, Angular's DI reads a class provider as "not a function" and
        // throws NG0204 for every service with a constructor argument.
        let mut cur = match l {
            Value::Object(obj) => self.prototype_of(obj),
            // A promise is not an object value in this engine, but it has the
            // intrinsic `Promise.prototype` in its chain.
            Value::Promise(_) => {
                let Some(ctor) = self.global.borrow().get("Promise") else {
                    return false;
                };
                match self.ctor_prototype(&ctor) {
                    Some(p) => p,
                    None => return false,
                }
            }
            Value::Function(f) => match super::proto::fn_static_parent(f) {
                Some(parent) => parent,
                None => match self.function_prototype() {
                    Some(p) => p,
                    None => return false,
                },
            },
            _ => return false,
        };
        for _ in 0..1000 {
            if cur.strict_eq(&target) { return true; }
            cur = match cur {
                Value::Object(p) => self.prototype_of(&p),
                Value::Function(f) => match super::proto::fn_static_parent(&f) {
                    Some(parent) => parent,
                    None => match self.function_prototype() {
                        Some(p) => p,
                        None => return false,
                    },
                },
                _ => return false,
            };
        }
        false
    }

    /// Resolve an assignment target once. A member target's object expression
    /// and computed key are evaluated here, before the right-hand side, so they
    /// run once — as in JS — instead of once to read and once to store.
    fn resolve_target<'t>(&mut self, target: &'t Expr, env: &Env) -> Result<AssignTarget<'t>> {
        match target {
            Expr::Ident(name) => Ok(AssignTarget::Ident(name, 0)),
            Expr::IdentAt(name, off) => Ok(AssignTarget::Ident(name, *off)),
            Expr::Member {
                object,
                property,
                computed,
            } => {
                let o = self.eval(object, env)?;
                let key = self.member_key(property, *computed, env)?;
                Ok(AssignTarget::Member(o, key))
            }
            _ => Err(Error::new("Invalid assignment target")),
        }
    }

    fn read_target(&mut self, t: &AssignTarget<'_>, env: &Env) -> Result<Value> {
        match t {
            AssignTarget::Ident(name, off) => self.eval_ident(name, *off, env),
            AssignTarget::Member(o, key) => self.get_member(o, key),
        }
    }

    fn write_target(&mut self, t: &AssignTarget<'_>, v: Value, env: &Env) -> Result<()> {
        match t {
            AssignTarget::Ident(name, _) => {
                if !env.borrow_mut().assign(name, v.clone()) {
                    // Define on global if missing (sloppy mode).
                    env.borrow_mut().define(name.to_string(), v);
                }
                Ok(())
            }
            AssignTarget::Member(o, key) => self.set_member(o, key, v),
        }
    }

    pub(crate)     fn eval_assign(&mut self, op: AssignOp, target: &Expr, value: &Expr, env: &Env) -> Result<Value> {
        let t = self.resolve_target(target, env)?;
        let new = match op {
            AssignOp::Assign => self.eval(value, env)?,
            // `||=`/`&&=`/`??=` read the target and usually keep its value,
            // skipping the right-hand side entirely; only otherwise is the
            // right-hand side evaluated and stored.
            AssignOp::Coalesce | AssignOp::Or | AssignOp::And => {
                let cur = self.read_target(&t, env)?;
                let keep = match op {
                    AssignOp::Coalesce => !matches!(cur, Value::Null | Value::Undefined),
                    AssignOp::Or => cur.is_truthy(),
                    _ => !cur.is_truthy(),
                };
                if keep {
                    return Ok(cur);
                }
                self.eval(value, env)?
            }
            _ => {
                let rhs = self.eval(value, env)?;
                let cur = self.read_target(&t, env)?;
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
                if bop == BinaryOp::Add {
                    self.add_values(&cur, &rhs)?
                } else {
                    let (cur, rhs) = operator_operands(bop, &cur, &rhs);
                    apply_binary(bop, &cur, &rhs)
                }
            }
        };
        self.write_target(&t, new.clone(), env)?;
        Ok(new)
    }
}

/// A resolved assignment target: a binding, or a member whose object expression
/// and key are already evaluated.
enum AssignTarget<'t> {
    Ident(&'t str, usize),
    Member(Value, std::borrow::Cow<'t, str>),
}
