//! Expression evaluation.
//!
//! Split out of runtime.rs. `Interpreter` methods; `pub(crate)` so sibling
//! submodules and the parent can call them. Access the parent's private free
//! helpers, thread_locals, and `Interpreter` fields via `use crate::runtime::*`.

use std::cell::RefCell;
use std::rc::Rc;
use crate::ast::*;
use crate::value::*;
use crate::runtime::*;
use crate::runtime::objects::{operator_operands, unboxed};

/// The literal, function, operator and call families live in their own files.
/// The dispatch in `eval` is the whole of this file's control flow.
mod literals;
mod functions;
mod operators;
mod call;

impl<'a> Interpreter<'a> {

    pub(crate)     fn eval(&mut self, expr: &Expr, env: &Env) -> Result<Value> {
        self.tick()?;
        self.profile.evals += 1;
        match expr {
            Expr::Number(n) => Ok(Value::Number(*n)),
            Expr::BigInt(digits) => Ok(crate::runtime::bigint::literal(digits)),
            Expr::String(s) => Ok(Value::string(s.clone())),
            Expr::Bool(b) => Ok(Value::Bool(*b)),
            Expr::Null => Ok(Value::Null),
            Expr::Undefined => Ok(Value::Undefined),
            Expr::This => Ok(self.this.clone().unwrap_or(Value::Undefined)),
            Expr::Ident(name) => self.eval_ident(name, 0, env),
            Expr::IdentAt(name, off) => self.eval_ident(name, *off, env),
            Expr::Array(elems) => self.eval_array_literal(elems, env),
            Expr::Object(props) => self.eval_object_literal(props, env),
            Expr::Function {
                name,
                is_method,
                params,
                body,
                async_,
                generator,
            } => self.eval_function_expr(
                functions::FunctionLiteral {
                    name: name.as_ref(),
                    is_method: *is_method,
                    params,
                    body,
                    async_: *async_,
                    generator: *generator,
                },
                env,
            ),
            Expr::Arrow {
                params,
                body,
                async_,
            } => self.eval_arrow(params, body.as_ref(), *async_, env),
            // A generator body is run by the resumable executor in
            // `runtime/generator.rs`; reaching a `yield` here means it appears
            // in a function that is not a generator, which JS rejects.
            Expr::Yield(_) => Err(Error::new("SyntaxError: yield outside a generator")),
            Expr::Await(inner) => {
                let v = self.eval(inner, env)?;
                self.await_value(v)
            }
            Expr::Template(parts) => self.eval_template(parts, env),
            Expr::Spread(_) => Ok(Value::Undefined),
            Expr::Unary { op, expr } => self.eval_unary(*op, expr, env),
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
            Expr::Call { callee, args, line } => self.eval_call(callee, args, *line, env),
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
            Expr::OptionalCall { callee, args, .. } => self.eval_optional_call(callee, args, env),
            Expr::New { callee, args } => self.eval_new(callee, args, env),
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
                    apply_binary(bop, &cur, &rhs)?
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
