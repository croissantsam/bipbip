//! Assignment inside a generator body, where the target may need a
//! resumable right-hand side.

use super::*;
use super::detect::*;
use super::expr::*;

// ----- Assignment inside a generator body -----

pub(super) enum GTarget {
    Ident(String),
    Member(Value, String),
}

pub(super) fn resolve_gtarget(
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

pub(super) fn read_gtarget(interp: &mut Interpreter, t: &GTarget, env: &Env) -> std::result::Result<Value, Value> {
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

pub(super) fn write_gtarget(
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

pub(super) fn exec_assign_yieldable(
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
