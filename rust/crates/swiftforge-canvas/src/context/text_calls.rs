//! The text calls: `fillText`, `strokeText` and `measureText`. Both go through
//! the engine's shaper, so a canvas run and a page run of the same string
//! agree.

use std::cell::RefCell;
use std::rc::Rc;

use crate::state::Draw;
use crate::text;
use crate::*;

use super::num;

/// Install the text calls, in the order the object exposes them.
pub(super) fn install(
    o: &mut Object,
    surface: Rc<RefCell<CanvasSurface>>,
    state: Rc<RefCell<Draw>>,
) {
    install_draw(o, surface, state.clone());
    install_measure(o, state);
}

fn install_draw(
    o: &mut Object,
    surface: Rc<RefCell<CanvasSurface>>,
    state: Rc<RefCell<Draw>>,
) {
    for name in ["fillText", "strokeText"] {
        let (surf, st) = (surface.clone(), state.clone());
        let stroke = name == "strokeText";
        o.set(
            name,
            native(move |_i, _t, a| {
                let text = a.first().map(|v| v.to_string()).unwrap_or_default();
                let (x, y) = (num(&a, 1), num(&a, 2));
                let d = st.borrow();
                let paint = d.text_paint(stroke);
                let (font, align, baseline) = d.text_state();
                let font = text::parse_font(font);
                let (align, baseline) = (align.to_string(), baseline.to_string());
                let run = text::TextRun {
                    text: &text,
                    font: &font,
                    align: &align,
                    baseline: &baseline,
                };
                let mut s = surf.borrow_mut();
                if text::draw(&mut s.pixmap, &paint, &run, (x, y), stroke) {
                    s.version += 1;
                }
                Ok(Value::Undefined)
            }),
        );
    }
}

fn install_measure(o: &mut Object, state: Rc<RefCell<Draw>>) {
    o.set(
        "measureText",
        native(move |_i, _t, a| {
            let text = a.first().map(|v| v.to_string()).unwrap_or_default();
            let d = state.borrow();
            let (font, _, _) = d.text_state();
            let font = text::parse_font(font);
            drop(d);
            let (width, ascent, descent) = text::measure(&text, &font);
            let m = Value::object();
            {
                let mut b = m.as_object().borrow_mut();
                b.set("width", Value::Number(f64::from(width)));
                b.set("actualBoundingBoxLeft", Value::Number(0.0));
                b.set("actualBoundingBoxRight", Value::Number(f64::from(width)));
                b.set("actualBoundingBoxAscent", Value::Number(f64::from(ascent)));
                b.set("actualBoundingBoxDescent", Value::Number(f64::from(descent)));
                b.set("fontBoundingBoxAscent", Value::Number(f64::from(ascent)));
                b.set("fontBoundingBoxDescent", Value::Number(f64::from(descent)));
            }
            Ok(m)
        }),
    );
}
