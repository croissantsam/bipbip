//! The rects, the path builder and the fill/stroke/clip calls: the geometry a
//! page draws with, read from the drawing state.

use std::cell::RefCell;
use std::rc::Rc;

use crate::state::{Draw, PathOp};
use crate::*;

use super::num;

/// `clearRect`, `fillRect` and `strokeRect`, in that order.
pub(super) fn install_rects(
    o: &mut Object,
    surface: Rc<RefCell<CanvasSurface>>,
    state: Rc<RefCell<Draw>>,
) {
    // Geometry: rects, paths and arcs.
    for name in ["clearRect", "fillRect", "strokeRect"] {
        let (surf, st) = (surface.clone(), state.clone());
        let clear = name == "clearRect";
        let stroke = name == "strokeRect";
        o.set(
            name,
            native(move |_i, _t, a| {
                let (x, y, w, h) = (num(&a, 0), num(&a, 1), num(&a, 2), num(&a, 3));
                let d = st.borrow();
                let mut s = surf.borrow_mut();
                let drew = if stroke {
                    d.stroke_rect(&mut s.pixmap, x, y, w, h)
                } else {
                    d.fill_rect(&mut s.pixmap, x, y, w, h, clear)
                };
                if drew {
                    s.version += 1;
                }
                Ok(Value::Undefined)
            }),
        );
    }
}

/// The path builder: start, close, lines, curves, rect, arcs and ellipse.
pub(super) fn install_path(o: &mut Object, state: Rc<RefCell<Draw>>) {
    install_path_ops(o, state.clone());
    install_path_curves(o, state.clone());
    install_arcs(o, state);
}

fn install_path_ops(o: &mut Object, state: Rc<RefCell<Draw>>) {
    {
        let st = state.clone();
        o.set(
            "beginPath",
            native(move |_i, _t, _a| {
                let mut d = st.borrow_mut();
                d.ops.clear();
                d.current = None;
                d.start = None;
                Ok(Value::Undefined)
            }),
        );
    }
    {
        let st = state.clone();
        o.set(
            "closePath",
            native(move |_i, _t, _a| {
                let mut d = st.borrow_mut();
                d.ops.push(PathOp::Close);
                d.current = d.start;
                Ok(Value::Undefined)
            }),
        );
    }
    {
        let st = state.clone();
        o.set(
            "moveTo",
            native(move |_i, _t, a| {
                let (x, y) = (num(&a, 0), num(&a, 1));
                let mut d = st.borrow_mut();
                d.ops.push(PathOp::Move(x, y));
                d.current = Some((x, y));
                d.start = Some((x, y));
                Ok(Value::Undefined)
            }),
        );
    }
    {
        let st = state.clone();
        o.set(
            "lineTo",
            native(move |_i, _t, a| {
                let (x, y) = (num(&a, 0), num(&a, 1));
                st.borrow_mut().line_to(x, y);
                Ok(Value::Undefined)
            }),
        );
    }
}

fn install_path_curves(o: &mut Object, state: Rc<RefCell<Draw>>) {
    {
        let st = state.clone();
        o.set(
            "quadraticCurveTo",
            native(move |_i, _t, a| {
                let (cx, cy, x, y) = (num(&a, 0), num(&a, 1), num(&a, 2), num(&a, 3));
                let mut d = st.borrow_mut();
                if d.current.is_none() {
                    d.line_to(cx, cy);
                }
                d.ops.push(PathOp::Quad(cx, cy, x, y));
                d.current = Some((x, y));
                Ok(Value::Undefined)
            }),
        );
    }
    {
        let st = state.clone();
        o.set(
            "bezierCurveTo",
            native(move |_i, _t, a| {
                let (c1x, c1y) = (num(&a, 0), num(&a, 1));
                let (c2x, c2y) = (num(&a, 2), num(&a, 3));
                let (x, y) = (num(&a, 4), num(&a, 5));
                let mut d = st.borrow_mut();
                if d.current.is_none() {
                    d.line_to(c1x, c1y);
                }
                d.ops.push(PathOp::Cubic(c1x, c1y, c2x, c2y, x, y));
                d.current = Some((x, y));
                Ok(Value::Undefined)
            }),
        );
    }
    {
        let st = state.clone();
        o.set(
            "rect",
            native(move |_i, _t, a| {
                let (x, y, w, h) = (num(&a, 0), num(&a, 1), num(&a, 2), num(&a, 3));
                let mut d = st.borrow_mut();
                d.ops.push(PathOp::Move(x, y));
                d.ops.push(PathOp::Line(x + w, y));
                d.ops.push(PathOp::Line(x + w, y + h));
                d.ops.push(PathOp::Line(x, y + h));
                d.ops.push(PathOp::Close);
                d.current = Some((x, y));
                d.start = Some((x, y));
                Ok(Value::Undefined)
            }),
        );
    }
}

fn install_arcs(o: &mut Object, state: Rc<RefCell<Draw>>) {
    {
        let st = state.clone();
        o.set(
            "arc",
            native(move |_i, _t, a| {
                let (cx, cy, r) = (num(&a, 0), num(&a, 1), num(&a, 2));
                let start = num(&a, 3);
                let end = num(&a, 4);
                let ccw = matches!(a.get(5), Some(Value::Bool(true)));
                st.borrow_mut().arc(cx, cy, r, r, start, end, ccw);
                Ok(Value::Undefined)
            }),
        );
    }
    {
        let st = state.clone();
        o.set(
            "ellipse",
            native(move |_i, _t, a| {
                let (cx, cy) = (num(&a, 0), num(&a, 1));
                let (rx, ry) = (num(&a, 2), num(&a, 3));
                let rotation = num(&a, 4);
                let (start, end) = (num(&a, 5), num(&a, 6));
                let ccw = matches!(a.get(7), Some(Value::Bool(true)));
                // Rotation is folded into the sampled points, so the arc
                // geometry stays in the path's own space.
                let (cos, sin) = (rotation.cos(), rotation.sin());
                let mut guard = st.borrow_mut();
                let st = &mut *guard;
                let before = st.ops.len();
                st.arc(0.0, 0.0, rx, ry, start, end, ccw);
                rotate_points(&mut st.ops[before..], (cx, cy), (cos, sin));
                // The map moved every point, so the current point and the
                // subpath start must follow, or the next `lineTo` would
                // start from the unrotated geometry.
                let points = |ops: &[PathOp]| -> Vec<(f32, f32)> {
                    ops.iter()
                        .filter_map(|op| match op {
                            PathOp::Move(x, y) | PathOp::Line(x, y) => Some((*x, *y)),
                            _ => None,
                        })
                        .collect()
                };
                let mapped = points(&st.ops[before..]);
                st.current = mapped.last().copied();
                st.start = mapped.first().copied();
                Ok(Value::Undefined)
            }),
        );
    }
}

/// Move every sampled point of an arc by `cos`/`sin` around `(cx, cy)`.
fn rotate_points(ops: &mut [PathOp], (cx, cy): (f32, f32), (cos, sin): (f32, f32)) {
    let map = |x: f32, y: f32| (cx + x * cos - y * sin, cy + x * sin + y * cos);
    for op in ops.iter_mut() {
        match op {
            PathOp::Move(x, y) => {
                let (nx, ny) = map(*x, *y);
                *op = PathOp::Move(nx, ny);
            }
            PathOp::Line(x, y) => {
                let (nx, ny) = map(*x, *y);
                *op = PathOp::Line(nx, ny);
            }
            _ => {}
        }
    }
}

/// `fill`, `stroke` and `clip` on the path just built.
pub(super) fn install_paint(
    o: &mut Object,
    surface: Rc<RefCell<CanvasSurface>>,
    state: Rc<RefCell<Draw>>,
) {
    for name in ["fill", "stroke", "clip"] {
        let (surf, st) = (surface.clone(), state.clone());
        o.set(
            name,
            native(move |_i, _t, _a| {
                let mut s = surf.borrow_mut();
                let mut d = st.borrow_mut();
                let drew = match name {
                    "fill" => d.fill(&mut s.pixmap),
                    "stroke" => d.stroke(&mut s.pixmap),
                    _ => d.clip(&s.pixmap),
                };
                if drew {
                    s.version += 1;
                }
                Ok(Value::Undefined)
            }),
        );
    }
}
