//! The pixel buffers: `getImageData`, `putImageData` and `createImageData`,
//! read from and written into the surface as straight RGBA.

use std::cell::RefCell;
use std::rc::Rc;

use crate::image::{image_data, read_image_data};
use crate::*;

use super::num;

/// Install the pixel-buffer calls, in the order the object exposes them.
pub(super) fn install(o: &mut Object, surface: Rc<RefCell<CanvasSurface>>) {
    install_get(o, surface.clone());
    install_put(o, surface.clone());
    install_create(o);
}

fn install_get(o: &mut Object, surface: Rc<RefCell<CanvasSurface>>) {
    o.set(
        "getImageData",
        native(move |_i, _t, a| {
            let (x, y) = (num(&a, 0) as i64, num(&a, 1) as i64);
            let w = num(&a, 2).max(0.0) as u32;
            let h = num(&a, 3).max(0.0) as u32;
            let s = surface.borrow();
            let (sw, sh) = (i64::from(s.pixmap.width()), i64::from(s.pixmap.height()));
            let (dw, dh) = (w.min(MAX_CANVAS_SIDE), h.min(MAX_CANVAS_SIDE));
            let mut bytes = vec![0u8; (dw as usize) * (dh as usize) * 4];
            for row in 0..i64::from(dh) {
                let sy = y + row;
                if sy < 0 || sy >= sh {
                    continue;
                }
                for col in 0..i64::from(dw) {
                    let sx = x + col;
                    if sx < 0 || sx >= sw {
                        continue;
                    }
                    let src = (sy as usize * s.pixmap.width() as usize + sx as usize) * 4;
                    let dst = ((row as usize) * dw as usize + col as usize) * 4;
                    let px = &s.pixmap.data()[src..src + 4];
                    let a = u32::from(px[3]);
                    let un = |c: u8| if a == 0 { 0 } else { (u32::from(c) * 255 / a).min(255) as u8 };
                    bytes[dst] = un(px[0]);
                    bytes[dst + 1] = un(px[1]);
                    bytes[dst + 2] = un(px[2]);
                    bytes[dst + 3] = a as u8;
                }
            }
            Ok(image_data(dw, dh, bytes))
        }),
    );
}

fn install_put(o: &mut Object, surface: Rc<RefCell<CanvasSurface>>) {
    o.set(
        "putImageData",
        native(move |_i, _t, a| {
            let Some((w, h, bytes)) = a.first().and_then(read_image_data) else {
                return Ok(Value::Undefined);
            };
            let (dx, dy) = (num(&a, 1) as i64, num(&a, 2) as i64);
            let mut s = surface.borrow_mut();
            let (sw, sh) = (i64::from(s.pixmap.width()), i64::from(s.pixmap.height()));
            for row in 0..i64::from(h) {
                let py = dy + row;
                if py < 0 || py >= sh {
                    continue;
                }
                for col in 0..i64::from(w) {
                    let px = dx + col;
                    if px < 0 || px >= sw {
                        continue;
                    }
                    let i = (row as usize * w as usize + col as usize) * 4;
                    let alpha = u32::from(bytes[i + 3]);
                    let d = (py as usize * s.pixmap.width() as usize + px as usize) * 4;
                    let data = s.pixmap.data_mut();
                    data[d] = (u32::from(bytes[i]) * alpha / 255) as u8;
                    data[d + 1] = (u32::from(bytes[i + 1]) * alpha / 255) as u8;
                    data[d + 2] = (u32::from(bytes[i + 2]) * alpha / 255) as u8;
                    data[d + 3] = alpha as u8;
                }
            }
            s.version += 1;
            Ok(Value::Undefined)
        }),
    );
}

fn install_create(o: &mut Object) {
    o.set(
        "createImageData",
        native(move |_i, _t, a| {
            let w = num(&a, 0).max(0.0) as u32;
            let h = num(&a, 1).max(0.0) as u32;
            Ok(image_data(w, h, vec![0u8; (w as usize) * (h as usize) * 4]))
        }),
    );
}
