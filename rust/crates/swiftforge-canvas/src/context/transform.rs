//! The transform stack and `save`/`restore`: the matrix a draw is applied
//! with, and the snapshot of the style and the matrix.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use crate::state::{Draw, SAVED_PROPS};
use crate::*;

use super::num;

/// Install the transforms, then `save` and `restore`, in the order the object
/// exposes them.
pub(super) fn install(
    o: &mut Object,
    state: Rc<RefCell<Draw>>,
    stack: Rc<RefCell<Vec<(Draw, Vec<(String, Value)>)>>>,
    weak: Weak<RefCell<Object>>,
) {
    install_ops(o, state.clone());
    install_matrix(o, state.clone());
    install_save(o, state.clone(), stack.clone(), weak.clone());
    install_restore(o, state, stack, weak);
}

fn install_ops(o: &mut Object, state: Rc<RefCell<Draw>>) {
    {
        let st = state.clone();
        o.set(
            "translate",
            native(move |_i, _t, a| {
                let (x, y) = (num(&a, 0), num(&a, 1));
                st.borrow_mut().concat([1.0, 0.0, 0.0, 1.0, x, y]);
                Ok(Value::Undefined)
            }),
        );
    }
    {
        let st = state.clone();
        o.set(
            "scale",
            native(move |_i, _t, a| {
                let (x, y) = (num(&a, 0), num(&a, 1));
                st.borrow_mut().concat([x, 0.0, 0.0, y, 0.0, 0.0]);
                Ok(Value::Undefined)
            }),
        );
    }
    {
        let st = state.clone();
        o.set(
            "rotate",
            native(move |_i, _t, a| {
                let angle = num(&a, 0);
                let (cos, sin) = (angle.cos(), angle.sin());
                st.borrow_mut().concat([cos, sin, -sin, cos, 0.0, 0.0]);
                Ok(Value::Undefined)
            }),
        );
    }
}

fn install_matrix(o: &mut Object, state: Rc<RefCell<Draw>>) {
    {
        let st = state.clone();
        o.set(
            "transform",
            native(move |_i, _t, a| {
                let m = [num(&a, 0), num(&a, 1), num(&a, 2), num(&a, 3), num(&a, 4), num(&a, 5)];
                st.borrow_mut().concat(m);
                Ok(Value::Undefined)
            }),
        );
    }
    {
        let st = state.clone();
        o.set(
            "setTransform",
            native(move |_i, _t, a| {
                let m = [num(&a, 0), num(&a, 1), num(&a, 2), num(&a, 3), num(&a, 4), num(&a, 5)];
                st.borrow_mut().transform = m;
                Ok(Value::Undefined)
            }),
        );
    }
    {
        let st = state.clone();
        o.set(
            "resetTransform",
            native(move |_i, _t, _a| {
                st.borrow_mut().transform = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
                Ok(Value::Undefined)
            }),
        );
    }
}

fn install_save(
    o: &mut Object,
    state: Rc<RefCell<Draw>>,
    stack: Rc<RefCell<Vec<(Draw, Vec<(String, Value)>)>>>,
    weak: Weak<RefCell<Object>>,
) {
    o.set(
        "save",
        native(move |_i, _t, _a| {
            // The style lives on the object as data properties, so a
            // snapshot is what puts `fillStyle` back on `restore`.
            let props: Vec<(String, Value)> = match weak.upgrade() {
                Some(o) => {
                    let b = o.borrow();
                    SAVED_PROPS
                        .iter()
                        .filter_map(|k| b.get(k).map(|v| ((*k).to_string(), v.clone())))
                        .collect()
                }
                None => Vec::new(),
            };
            stack.borrow_mut().push((state.borrow().clone(), props));
            Ok(Value::Undefined)
        }),
    );
}

fn install_restore(
    o: &mut Object,
    state: Rc<RefCell<Draw>>,
    stack: Rc<RefCell<Vec<(Draw, Vec<(String, Value)>)>>>,
    weak: Weak<RefCell<Object>>,
) {
    o.set(
        "restore",
        native(move |_i, _t, _a| {
            let Some((draw, props)) = stack.borrow_mut().pop() else {
                return Ok(Value::Undefined);
            };
            *state.borrow_mut() = draw;
            // Property reads (`fillStyle`) come from the object, so the
            // restored style has to be written back into it too. The
            // hook on that write keeps the Rust state in step.
            if let Some(o) = weak.upgrade() {
                let mut b = o.borrow_mut();
                for (k, v) in props {
                    b.set(&k, v);
                }
            }
            Ok(Value::Undefined)
        }),
    );
}
