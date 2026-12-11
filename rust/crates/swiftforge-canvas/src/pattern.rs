//! `createPattern`: a source image tiled across a fill or a stroke.
//!
//! The pixels do not live in the JS object. `create` premultiplies them once
//! and hands them to the [`CanvasRegistry`], which keeps them in Rust; the
//! object carries only the id, the repetition and the size. A page that makes a
//! 2048x2048 pattern therefore holds 16 MiB of bytes, not a JS array of 16
//! million numbers.
//!
//! One limit is stated rather than hidden: `repeat-x` and `repeat-y` tile in
//! both directions, because the rasterizer's pattern shader has one spread mode
//! for the two axes; `repeat` and `no-repeat` are exact.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_js::{Object, Value};
use tiny_skia::{Pixmap, SpreadMode};

use crate::*;

/// The class tag a pattern object carries.
pub(crate) const CLASS: &str = "CanvasPattern";

/// Whether `v` is a pattern, so a style write keeps it instead of reading it as
/// a colour.
pub fn is_pattern(v: &Value) -> bool {
    matches!(v, Value::Object(o) if o.borrow().class == CLASS)
}

/// A pattern object from decoded source pixels. The pixels move into `canvases`
/// and the object keeps their id. `None` when the source has no usable pixels.
pub fn create(
    canvases: &SharedCanvases,
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    repetition: &str,
) -> Option<Value> {
    let tile = image::premultiplied(width, height, &pixels)?;
    let id = canvases.borrow_mut().store_pattern(tile);

    let obj = Rc::new(RefCell::new(Object::new(CLASS)));
    {
        let mut o = obj.borrow_mut();
        o.set("__pattern", Value::Number(f64::from(id)));
        o.set("__w", Value::Number(f64::from(width)));
        o.set("__h", Value::Number(f64::from(height)));
        o.set("__repeat", Value::string(repetition));
    }
    Some(Value::Object(obj))
}

/// The tile a pattern paints with and the spread mode its repetition names.
/// `None` when the object names no stored tile, which is what a pattern from a
/// finished document sees.
pub(crate) fn tile(v: &Value, canvases: &SharedCanvases) -> Option<(Rc<Pixmap>, SpreadMode)> {
    let Value::Object(o) = v else { return None };
    let (id, repeat) = {
        let o = o.borrow();
        let id = match o.get("__pattern") {
            Some(Value::Number(n)) => *n as u32,
            _ => return None,
        };
        let repeat = match o.get("__repeat") {
            Some(Value::String(s)) => s.to_string(),
            _ => "repeat".to_string(),
        };
        (id, repeat)
    };
    let tile = canvases.borrow().pattern(id)?;
    let spread = if repeat == "no-repeat" {
        SpreadMode::Pad
    } else {
        SpreadMode::Repeat
    };
    Some((tile, spread))
}

/// The repetition a page asked for, or `None` when the name is not one the
/// specification defines.
pub fn repetition(name: &str) -> Option<&str> {
    match name {
        "repeat" | "repeat-x" | "repeat-y" | "no-repeat" => Some(name),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registry() -> SharedCanvases {
        Rc::new(RefCell::new(CanvasRegistry::new()))
    }

    #[test]
    fn a_large_tile_lives_in_rust_and_the_object_carries_only_an_id() {
        // 512x512 is 1 MiB of bytes; as JS numbers it would be 1 million
        // values the page holds.
        let (w, h) = (512u32, 512u32);
        let pixels = vec![255u8; (w as usize) * (h as usize) * 4];
        let canvases = registry();
        let pattern = create(&canvases, w, h, pixels, "repeat").expect("the tile stores");

        assert_eq!(canvases.borrow().pattern_bytes(), (w as usize) * (h as usize) * 4);

        let Value::Object(o) = &pattern else {
            panic!("a pattern is an object");
        };
        let o = o.borrow();
        // No element of its own: the pixels are not a JS array.
        assert!(o.elements.is_empty(), "the pattern carries JS array elements");
        // Nothing it carries is an array either: only the id, the size and the
        // repetition are there.
        assert!(o.props.len() <= 4, "the pattern holds {} properties", o.props.len());
        for value in o.props.values() {
            if let Value::Object(v) = value {
                assert!(!v.borrow().is_array, "a pattern property carries a JS array");
            }
        }
        assert!(
            matches!(o.get("__pattern"), Some(Value::Number(_))),
            "the pattern does not name a stored tile"
        );
    }

    #[test]
    fn a_tile_is_read_back_by_id_for_the_paint() {
        let canvases = registry();
        let pixels = vec![9u8; 4 * 4 * 4];
        let pattern = create(&canvases, 4, 4, pixels, "no-repeat").expect("stores");
        let (tile, spread) = tile(&pattern, &canvases).expect("the id answers the tile");
        assert_eq!(tile.width(), 4);
        assert_eq!(spread, SpreadMode::Pad);
    }
}
