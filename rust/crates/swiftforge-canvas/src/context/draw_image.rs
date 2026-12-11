//! `drawImage`: the source pixels, the slice of them the call names, and the
//! transform the surface draws that slice with.

use std::cell::RefCell;
use std::rc::Rc;

use tiny_skia::{BlendMode, FilterQuality, IntRect, PixmapPaint, Transform};

use crate::image::{premultiplied, source_pixels};
use crate::state::Draw;
use crate::*;

use super::num;

/// Where a `drawImage` source comes from: the canvases of the document set and
/// the host's decoder for a `data:` URL.
pub(super) struct Sources {
    pub(super) canvases: SharedCanvases,
    pub(super) nodes: Rc<dyn NodeAccess>,
}

/// The destination and source rectangle a `drawImage` call names.
struct Slice {
    sx: f32,
    sy: f32,
    sw: f32,
    sh: f32,
    dx: f32,
    dy: f32,
    dw: f32,
    dh: f32,
}

/// What the crop of a call is: the whole source, one rectangle of it, or a
/// rectangle the source cannot satisfy.
enum Crop {
    Whole,
    Rect(IntRect),
    Refused,
}

/// Install `drawImage` as the object's last drawing call before text.
pub(super) fn install(
    o: &mut Object,
    surface: Rc<RefCell<CanvasSurface>>,
    state: Rc<RefCell<Draw>>,
    sources: Sources,
) {
    o.set(
        "drawImage",
        native(move |_i, _t, a| {
            let Some(source) = a.first() else { return Ok(Value::Undefined) };
            let Some((sw, sh, pixels)) = source_pixels(source, &sources.canvases, &*sources.nodes) else {
                return Ok(Value::Undefined);
            };
            if sw == 0 || sh == 0 {
                return Ok(Value::Undefined);
            }
            let slice = slice_args(&a, sw as f32, sh as f32);
            if slice.sw <= 0.0 || slice.sh <= 0.0 || slice.dw == 0.0 || slice.dh == 0.0 {
                return Ok(Value::Undefined);
            }
            let Some(mut src) = premultiplied(sw, sh, &pixels) else {
                return Ok(Value::Undefined);
            };
            match crop_of(&slice, (sw, sh)) {
                Crop::Whole => {}
                Crop::Refused => return Ok(Value::Undefined),
                Crop::Rect(rect) => match src.clone_rect(rect) {
                    Some(cropped) => src = cropped,
                    None => return Ok(Value::Undefined),
                },
            }
            let d = state.borrow();
            let scale = Transform::from_row(
                slice.dw / src.width() as f32,
                0.0,
                0.0,
                slice.dh / src.height() as f32,
                slice.dx,
                slice.dy,
            );
            let transform = d.matrix().pre_concat(scale);
            let paint = PixmapPaint {
                opacity: d.style.alpha,
                blend_mode: BlendMode::SourceOver,
                quality: FilterQuality::Bilinear,
            };
            let mut s = surface.borrow_mut();
            s.pixmap
                .draw_pixmap(0, 0, src.as_ref(), &paint, transform, d.mask());
            s.version += 1;
            Ok(Value::Undefined)
        }),
    );
}

/// The rectangles a call names. 3 args: `(image, dx, dy)`. 5:
/// `(image, dx, dy, dw, dh)`. 9: `(image, sx, sy, sw, sh, dx, dy, dw, dh)`.
fn slice_args(a: &[Value], sw: f32, sh: f32) -> Slice {
    let count = a.len();
    if count == 9 {
        return Slice {
            sx: num(a, 1),
            sy: num(a, 2),
            sw: num(a, 3),
            sh: num(a, 4),
            dx: num(a, 5),
            dy: num(a, 6),
            dw: num(a, 7),
            dh: num(a, 8),
        };
    }
    Slice {
        sx: 0.0,
        sy: 0.0,
        sw,
        sh,
        dx: num(a, 1),
        dy: num(a, 2),
        dw: if count >= 5 { num(a, 3) } else { sw },
        dh: if count >= 5 { num(a, 4) } else { sh },
    }
}

/// The part of the source to copy, rounded as `tiny-skia` takes it.
fn crop_of(slice: &Slice, (sw, sh): (u32, u32)) -> Crop {
    if (slice.sx, slice.sy, slice.sw, slice.sh) == (0.0, 0.0, sw as f32, sh as f32) {
        return Crop::Whole;
    }
    let Some(rect) = IntRect::from_xywh(
        slice.sx.round() as i32,
        slice.sy.round() as i32,
        slice.sw.max(1.0).round() as u32,
        slice.sh.max(1.0).round() as u32,
    ) else {
        return Crop::Refused;
    };
    Crop::Rect(rect)
}
