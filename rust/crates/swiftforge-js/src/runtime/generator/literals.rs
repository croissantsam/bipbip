//! Array and object literals inside a generator body.

use super::*;
use super::expr::*;

pub(super) fn eval_array(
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

pub(super) fn eval_object(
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

pub(super) fn set_object_literal_prop(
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

