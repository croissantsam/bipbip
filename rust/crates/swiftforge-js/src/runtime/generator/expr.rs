//! Expression evaluation, including the calls and literals that a `yield`
//! can appear in.

use super::*;
use super::assign::*;
use super::detect::*;
use super::literals::*;

// ----- Expression execution -----

pub(super) fn eval_yieldable(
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

pub(super) fn eval_member_key(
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

pub(super) fn eval_args(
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

pub(super) fn exec_call_yieldable(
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

pub(super) fn eval_template(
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
