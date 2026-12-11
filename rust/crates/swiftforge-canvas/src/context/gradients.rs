//! The gradient factories and the line-dash stubs. A gradient keeps its own
//! stops, so `fillStyle = g` holds a reference and a stop added afterwards is
//! part of the next fill.

use crate::gradient;
use crate::*;

use super::num;

/// Install the gradients, then `setLineDash` and `getLineDash`, in order.
pub(super) fn install(o: &mut Object) {
    for (name, kind) in [
        ("createLinearGradient", "linear"),
        ("createRadialGradient", "radial"),
    ] {
        o.set(
            name,
            native(move |_i, _t, a| {
                // Stored as `x0, y0, x1, y1, r0, r1`; the radial call passes
                // `x0, y0, r0, x1, y1, r1`, so two arguments swap.
                let coords = if kind == "radial" {
                    [
                        num(&a, 0),
                        num(&a, 1),
                        num(&a, 3),
                        num(&a, 4),
                        num(&a, 2),
                        num(&a, 5),
                    ]
                } else {
                    [num(&a, 0), num(&a, 1), num(&a, 2), num(&a, 3), 0.0, 0.0]
                };
                Ok(gradient::create(kind, coords))
            }),
        );
    }
    o.set(
        "setLineDash",
        native(move |_i, _t, _a| Ok(Value::Undefined)),
    );
    o.set("getLineDash", native(move |_i, _t, _a| Ok(Value::array(Vec::new()))));
}
