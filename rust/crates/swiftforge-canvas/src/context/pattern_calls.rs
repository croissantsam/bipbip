//! `createPattern`: the source image a fill or a stroke tiles.
//!
//! The source is the same set `drawImage` reads — a canvas, an `<img>` the host
//! decoded, or an `ImageData` — through `image::source_pixels`. A value the
//! engine cannot read is a `TypeError`, as a browser answers, rather than an
//! empty fill a page would have to guess about.

use std::rc::Rc;

use swiftforge_js::Error;

use crate::image::source_pixels;
use crate::*;

/// Install `createPattern`, in the order the context exposes it.
pub(super) fn install(o: &mut Object, canvases: SharedCanvases, nodes: Rc<dyn NodeAccess>) {
    o.set(
        "createPattern",
        native(move |_i, _t, a| {
            let Some(source) = a.first() else {
                return Err(Error::new("TypeError: createPattern needs an image"));
            };
            let Some((width, height, pixels)) = source_pixels(source, &canvases, nodes.as_ref())
            else {
                return Err(Error::new(
                    "TypeError: createPattern cannot read that image",
                ));
            };
            let name = a
                .get(1)
                .map(|v| v.to_string())
                .unwrap_or_else(|| "repeat".to_string());
            let Some(repetition) = pattern_repetition(&name) else {
                return Err(Error::new(format!(
                    "SyntaxError: createPattern does not know the repetition {name:?}"
                )));
            };
            match create_pattern(&canvases, width, height, pixels, repetition) {
                Some(pattern) => Ok(pattern),
                None => Err(Error::new("TypeError: createPattern cannot read that image")),
            }
        }),
    );
}
