//! The 2D context object a page draws with: property defaults, the path and
//! transform methods, `drawImage`, text and the pixel buffers.

use std::cell::RefCell;
use std::rc::Rc;

use tiny_skia::{BlendMode, FilterQuality, IntRect, PixmapPaint, Transform};

use super::canvas_gradient;
use super::canvas_state::{Draw, PathOp, SAVED_PROPS};
use super::canvas_text;
use super::image::{image_data, premultiplied, read_image_data, source_pixels};
use super::*;

fn num(args: &[Value], i: usize) -> f32 {
    args.get(i).map(|v| v.to_number() as f32).unwrap_or(0.0)
}

/// Straight RGBA bytes as a premultiplied pixmap, for `drawImage` and
/// `putImageData`.
/// Build the 2D context object. `canvas` is the element it draws into, and
/// `surface` its backing store. The object is the single context for that
/// element: `getContext("2d")` twice answers the same object.
pub(crate) fn context_2d(
    canvas: Value,
    surface: Rc<RefCell<CanvasSurface>>,
    canvases: SharedCanvases,
    docs: DocRegistry,
) -> Value {
    let obj = Rc::new(RefCell::new(Object::new("CanvasRenderingContext2D")));
    let value = Value::Object(obj.clone());
    let state = Rc::new(RefCell::new(Draw::new()));
    let stack: Rc<RefCell<Vec<(Draw, Vec<(String, Value)>)>>> = Rc::new(RefCell::new(Vec::new()));
    let weak = Rc::downgrade(&obj);

    {
        let mut o = obj.borrow_mut();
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
        {
            let (surf, st) = (surface.clone(), state.clone());
            o.set(
                "beginPath",
                native(move |_i, _t, _a| {
                    let mut d = st.borrow_mut();
                    d.ops.clear();
                    d.current = None;
                    d.start = None;
                    let _ = &surf;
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
                    for op in &mut st.ops[before..] {
                        let map = |x: f32, y: f32| (cx + x * cos - y * sin, cy + x * sin + y * cos);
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

        // Transform stack.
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
        {
            let st = state.clone();
            let saved = stack.clone();
            let weak = weak.clone();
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
                    saved.borrow_mut().push((st.borrow().clone(), props));
                    Ok(Value::Undefined)
                }),
            );
        }
        {
            let st = state.clone();
            let saved = stack.clone();
            let weak = weak.clone();
            o.set(
                "restore",
                native(move |_i, _t, _a| {
                    let Some((draw, props)) = saved.borrow_mut().pop() else {
                        return Ok(Value::Undefined);
                    };
                    *st.borrow_mut() = draw;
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

        // Pixel buffers.
        {
            let surf = surface.clone();
            o.set(
                "getImageData",
                native(move |_i, _t, a| {
                    let (x, y) = (num(&a, 0) as i64, num(&a, 1) as i64);
                    let w = num(&a, 2).max(0.0) as u32;
                    let h = num(&a, 3).max(0.0) as u32;
                    let s = surf.borrow();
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
        {
            let surf = surface.clone();
            o.set(
                "putImageData",
                native(move |_i, _t, a| {
                    let Some((w, h, bytes)) = a.first().and_then(read_image_data) else {
                        return Ok(Value::Undefined);
                    };
                    let (dx, dy) = (num(&a, 1) as i64, num(&a, 2) as i64);
                    let mut s = surf.borrow_mut();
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
        {
            o.set(
                "createImageData",
                native(move |_i, _t, a| {
                    let w = num(&a, 0).max(0.0) as u32;
                    let h = num(&a, 1).max(0.0) as u32;
                    Ok(image_data(w, h, vec![0u8; (w as usize) * (h as usize) * 4]))
                }),
            );
        }

        // `drawImage`.
        {
            let surf = surface.clone();
            let st = state.clone();
            let canvases = canvases.clone();
            let docs = docs.clone();
            o.set(
                "drawImage",
                native(move |_i, _t, a| {
                    let Some(source) = a.first() else { return Ok(Value::Undefined) };
                    let Some((sw, sh, pixels)) = source_pixels(source, &canvases, &docs) else {
                        return Ok(Value::Undefined);
                    };
                    if sw == 0 || sh == 0 {
                        return Ok(Value::Undefined);
                    }
                    let count = a.len();
                    // 3 args: (image, dx, dy). 5: (image, dx, dy, dw, dh).
                    // 9: (image, sx, sy, sw, sh, dx, dy, dw, dh).
                    let (sx, sy, ssw, ssh, dx, dy, dw, dh) = match count {
                        9 => (
                            num(&a, 1),
                            num(&a, 2),
                            num(&a, 3),
                            num(&a, 4),
                            num(&a, 5),
                            num(&a, 6),
                            num(&a, 7),
                            num(&a, 8),
                        ),
                        _ => (
                            0.0,
                            0.0,
                            sw as f32,
                            sh as f32,
                            num(&a, 1),
                            num(&a, 2),
                            if count >= 5 { num(&a, 3) } else { sw as f32 },
                            if count >= 5 { num(&a, 4) } else { sh as f32 },
                        ),
                    };
                    if ssw <= 0.0 || ssh <= 0.0 || dw == 0.0 || dh == 0.0 {
                        return Ok(Value::Undefined);
                    }
                    let Some(mut src) = premultiplied(sw, sh, &pixels) else {
                        return Ok(Value::Undefined);
                    };
                    if (sx, sy, ssw, ssh) != (0.0, 0.0, sw as f32, sh as f32) {
                        let crop = IntRect::from_xywh(
                            sx.round() as i32,
                            sy.round() as i32,
                            ssw.max(1.0).round() as u32,
                            ssh.max(1.0).round() as u32,
                        );
                        let Some(crop) = crop else { return Ok(Value::Undefined) };
                        let Some(cropped) = src.clone_rect(crop) else {
                            return Ok(Value::Undefined);
                        };
                        src = cropped;
                    }
                    let d = st.borrow();
                    let scale = Transform::from_row(
                        dw / src.width() as f32,
                        0.0,
                        0.0,
                        dh / src.height() as f32,
                        dx,
                        dy,
                    );
                    let transform = d.matrix().pre_concat(scale);
                    let paint = PixmapPaint {
                        opacity: d.style.alpha,
                        blend_mode: BlendMode::SourceOver,
                        quality: FilterQuality::Bilinear,
                    };
                    let mut s = surf.borrow_mut();
                    s.pixmap
                        .draw_pixmap(0, 0, src.as_ref(), &paint, transform, d.mask());
                    s.version += 1;
                    Ok(Value::Undefined)
                }),
            );
        }

        // Text: fill, stroke and measurement all go through the engine's
        // shaper, so a canvas run and a page run of the same string agree.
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
                    let font = canvas_text::parse_font(font);
                    let (align, baseline) = (align.to_string(), baseline.to_string());
                    let mut s = surf.borrow_mut();
                    if canvas_text::draw(
                        &mut s.pixmap,
                        &paint,
                        &font,
                        &align,
                        &baseline,
                        &text,
                        x,
                        y,
                        stroke,
                    ) {
                        s.version += 1;
                    }
                    Ok(Value::Undefined)
                }),
            );
        }
        {
            let st = state.clone();
            o.set(
                "measureText",
                native(move |_i, _t, a| {
                    let text = a.first().map(|v| v.to_string()).unwrap_or_default();
                    let d = st.borrow();
                    let (font, _, _) = d.text_state();
                    let font = canvas_text::parse_font(font);
                    drop(d);
                    let (width, ascent, descent) = canvas_text::measure(&text, &font);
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
        // Gradients. The object keeps its own stops, so `fillStyle = g` holds a
        // reference and a stop added afterwards is part of the next fill.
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
                    Ok(canvas_gradient::create(kind, coords))
                }),
            );
        }
        o.set(
            "setLineDash",
            native(move |_i, _t, _a| Ok(Value::Undefined)),
        );
        o.set("getLineDash", native(move |_i, _t, _a| Ok(Value::array(Vec::new()))));
    }

    value
}
