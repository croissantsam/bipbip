//! The 2D context object a page draws with: property defaults, the path and
//! transform methods, `drawImage`, text and the pixel buffers.
//!
//! `context_2d` builds the object, writes its default style and then calls one
//! installer per family in the order the object exposes them, so a property
//! enumeration of the context is unchanged by the split.

use std::cell::RefCell;
use std::rc::Rc;

use crate::state::Draw;
use crate::*;

mod draw_image;
mod gradients;
mod pattern_calls;
mod paths;
mod pixels;
mod text_calls;
mod transform;

fn num(args: &[Value], i: usize) -> f32 {
    args.get(i).map(|v| v.to_number() as f32).unwrap_or(0.0)
}

/// Build the 2D context object. `canvas` is the element it draws into, and
/// `surface` its backing store. The object is the single context for that
/// element: `getContext("2d")` twice answers the same object.
pub fn context_2d(
    canvas: Value,
    surface: Rc<RefCell<CanvasSurface>>,
    canvases: SharedCanvases,
    nodes: Rc<dyn NodeAccess>,
) -> Value {
    let obj = Rc::new(RefCell::new(Object::new("CanvasRenderingContext2D")));
    let value = Value::Object(obj.clone());
    let state = Rc::new(RefCell::new(Draw::new()));
    let stack: Rc<RefCell<Vec<(Draw, Vec<(String, Value)>)>>> = Rc::new(RefCell::new(Vec::new()));
    let weak = Rc::downgrade(&obj);

    {
        let mut o = obj.borrow_mut();
        set_defaults(&mut o, canvas, &state);
        paths::install_rects(&mut o, surface.clone(), state.clone());
        paths::install_path(&mut o, state.clone());
        paths::install_paint(&mut o, surface.clone(), state.clone());
        transform::install(&mut o, state.clone(), stack, weak);
        pixels::install(&mut o, surface.clone());
        draw_image::install(
            &mut o,
            surface.clone(),
            state.clone(),
            draw_image::Sources {
                canvases: canvases.clone(),
                nodes: nodes.clone(),
            },
        );
        text_calls::install(&mut o, surface, state.clone());
        gradients::install(&mut o);
        pattern_calls::install(&mut o, draw_image::Sources { canvases, nodes });
    }

    value
}

/// The style a fresh context starts with, and the hook that keeps the Rust
/// drawing state in step with a write to one of these properties.
fn set_defaults(o: &mut Object, canvas: Value, state: &Rc<RefCell<Draw>>) {
    o.set("canvas", canvas);
    o.set("fillStyle", Value::string("#000000"));
    o.set("strokeStyle", Value::string("#000000"));
    o.set("lineWidth", Value::Number(1.0));
    o.set("lineCap", Value::string("butt"));
    o.set("lineJoin", Value::string("miter"));
    o.set("miterLimit", Value::Number(10.0));
    o.set("font", Value::string("10px sans-serif"));
    o.set("textAlign", Value::string("start"));
    o.set("textBaseline", Value::string("alphabetic"));
    o.set("globalAlpha", Value::Number(1.0));
    o.set("globalCompositeOperation", Value::string("source-over"));
    o.set("imageSmoothingEnabled", Value::Bool(true));
    o.set("shadowBlur", Value::Number(0.0));
    o.set("shadowColor", Value::string("rgba(0, 0, 0, 0)"));
    o.set("shadowOffsetX", Value::Number(0.0));
    o.set("shadowOffsetY", Value::Number(0.0));

    // Every property write lands in the drawing state as well: the drawing
    // methods read Rust state, so a write the hook does not see would be
    // invisible to them.
    let hooked = state.clone();
    o.set_assign_hook(Rc::new(move |key, value| {
        hooked.borrow_mut().set_prop(key, value);
    }));
}
