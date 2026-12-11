//! `createPattern`: the canvas source, the image source and the repetition.
//!
//! The pattern keeps the source pixels it read at creation, so the fill does not
//! reach back into the document on every paint.

use crate::pattern;
use crate::*;

use super::draw_image::Sources;

/// Install `createPattern` after the gradient factories.
pub(super) fn install(o: &mut Object, sources: Sources) {
    o.set(
        "createPattern",
        native(move |_i, _t, a| {
            let Some(source) = a.first() else {
                return Ok(Value::Null);
            };
            match pattern::create(
                source,
                a.get(1),
                &sources.canvases,
                &*sources.nodes,
            ) {
                Some(value) => Ok(value),
                // A source the host cannot read answers null, as a browser does
                // for an image that is not fully decoded.
                None => Ok(Value::Null),
            }
        }),
    );
}
