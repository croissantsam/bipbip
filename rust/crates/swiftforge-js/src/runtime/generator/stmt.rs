//! Statement execution, including `try`/`finally` and the abrupt
//! completions that unwind through it.

use super::*;
use super::expr::*;
use super::loops::*;

// ----- Statement execution -----

pub(super) fn exec_body(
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

pub(super) fn exec_stmt(interp: &mut Interpreter, stmt: &Stmt, env: &Env, k: GenSK, h: GenH) -> GenFlow {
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
pub(super) fn exec_noscope(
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

pub(super) fn define_decl(env: &Env, name: &str, kind: VarKind, v: Value) {
    if kind == VarKind::Var {
        let mut e = env.borrow_mut();
        if !e.assign(name, v.clone()) {
            e.define(name.to_string(), v);
        }
    } else {
        env.borrow_mut().define(name.to_string(), v);
    }
}

pub(super) fn exec_try(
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
pub(super) fn run_finally(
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
