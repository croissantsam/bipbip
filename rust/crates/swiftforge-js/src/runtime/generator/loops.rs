//! Loop bodies, one resumable step each: `for`, `while`, `do..while`,
//! `for..of` and `for..in`.

use super::*;
use super::expr::*;
use super::stmt::*;

pub(super) fn exec_loop(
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

pub(super) fn loop_tick(interp: &Interpreter, guard: &Cell<u64>) -> bool {
    let n = guard.get() + 1;
    guard.set(n);
    // Continuations recurse, so a loop that runs a long way without hitting a
    // `yield` grows the native stack. Stop before the process would crash.
    n <= 1_000_000 && !crate::runtime::stack::below_floor(interp.stack_floor)
}

pub(super) fn while_step(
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

pub(super) fn dowhile_step(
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

pub(super) fn dowhile_after(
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

pub(super) fn forof_next(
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

pub(super) fn forin_next(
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
