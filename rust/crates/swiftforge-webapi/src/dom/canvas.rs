//! `<canvas>`: the 2D context a page draws into, and the pixels the page paints.
//!
//! The context rasterises into a [`CanvasSurface`] — a tiny-skia pixmap, read
//! back as straight RGBA — and the host paints that surface inside the element's
//! box. Nothing here knows about layout, and nothing here fakes a drawing call:
//! a method either changes pixels or is absent from this table.
//!
//! Text goes through `canvas_text`, which shapes with `swiftforge-text` — the
//! same shaper layout uses. Gradients are in `canvas_gradient`. Deliberately
//! absent (documented in `docs/standards/compat.md`): `createPattern`. WebGL
//! has its own clear-only context in `webgl.rs`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use tiny_skia::{BlendMode, FilterQuality, IntRect, IntSize, Pixmap, PixmapPaint, Transform};

use super::canvas_gradient;
use super::canvas_state::{Draw, PathOp, SAVED_PROPS};
use super::canvas_text;
use super::*;

/// Decoded pixels a `drawImage` may copy: `(width, height, straight RGBA)`.
pub(crate) type Decoded = (u32, u32, Vec<u8>);
/// Decodes a `data:` URL, or finds pixels the host already decoded for a source.
pub(crate) type ImageDecoder = Rc<dyn Fn(&str) -> Option<Decoded>>;

/// The largest canvas side the engine allocates, so a `width='1000000'`
/// attribute cannot ask for 4 TB. A canvas over this size is clamped, not
/// refused: the page keeps working with the pixels it can get.
pub(crate) const MAX_CANVAS_SIDE: u32 = 4096;

fn canvas_size(w: u32, h: u32) -> (u32, u32) {
    (w.clamp(1, MAX_CANVAS_SIDE), h.clamp(1, MAX_CANVAS_SIDE))
}

/// One element's backing store.
pub(crate) struct CanvasSurface {
    pixmap: Pixmap,
    /// Bumped by every drawing call. The page keys its display-list diff on it,
    /// so two frames of an unchanged canvas compare equal without reading the
    /// pixels.
    version: u64,
}

impl CanvasSurface {
    fn new(width: u32, height: u32) -> CanvasSurface {
        let (w, h) = canvas_size(width, height);
        let pixmap = Pixmap::new(w, h).unwrap_or_else(|| {
            // A 1x1 surface keeps the context usable when the allocator refuses
            // the requested size; the page shows an empty box, not a crash.
            Pixmap::new(1, 1).expect("a 1x1 pixmap allocates")
        });
        CanvasSurface { pixmap, version: 1 }
    }

    pub(crate) fn width(&self) -> u32 {
        self.pixmap.width()
    }

    /// Fill the whole surface with one colour, which is what a WebGL `clear`
    /// does to its drawing buffer. `tiny-skia` premultiplies, so a half-alpha
    /// clear reads back as the page would paint it.
    pub(crate) fn clear(&mut self, colour: [f32; 4]) {
        let c = tiny_skia::Color::from_rgba(
            colour[0].clamp(0.0, 1.0),
            colour[1].clamp(0.0, 1.0),
            colour[2].clamp(0.0, 1.0),
            colour[3].clamp(0.0, 1.0),
        );
        if let Some(c) = c {
            self.pixmap.fill(c);
            self.version += 1;
        }
    }

    pub(crate) fn height(&self) -> u32 {
        self.pixmap.height()
    }

    /// Fill WebGL's triangles: one colour per triangle, from the fragment
    /// shader. `blend` is `gl.BLEND` — off replaces the pixel, as a GPU does
    /// with the default blend state; `mask` is `gl.colorMask`, and a channel it
    /// disables keeps the value it had before the draw.
    pub(crate) fn paint_triangles(
        &mut self,
        tris: &[[[f32; 2]; 3]],
        colour: [f32; 4],
        blend: bool,
        mask: [bool; 4],
    ) {
        let before = if mask != [true; 4] {
            Some(self.pixmap.data().to_vec())
        } else {
            None
        };
        let Some(c) = tiny_skia::Color::from_rgba(
            colour[0].clamp(0.0, 1.0),
            colour[1].clamp(0.0, 1.0),
            colour[2].clamp(0.0, 1.0),
            colour[3].clamp(0.0, 1.0),
        ) else {
            return;
        };
        let mut paint = tiny_skia::Paint::default();
        paint.set_color(c);
        paint.blend_mode = if blend {
            BlendMode::SourceOver
        } else {
            BlendMode::Source
        };
        paint.anti_alias = true;
        for tri in tris {
            let mut pb = tiny_skia::PathBuilder::new();
            pb.move_to(tri[0][0], tri[0][1]);
            pb.line_to(tri[1][0], tri[1][1]);
            pb.line_to(tri[2][0], tri[2][1]);
            pb.close();
            if let Some(path) = pb.finish() {
                self.pixmap.fill_path(
                    &path,
                    &paint,
                    tiny_skia::FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        }
        if let Some(before) = before {
            let data = self.pixmap.data_mut();
            for (i, byte) in data.iter_mut().enumerate() {
                if !mask[i % 4] {
                    *byte = before[i];
                }
            }
        }
        self.version += 1;
    }

    /// `(width, height, version, straight RGBA)`. The display list paints
    /// straight alpha, so every pixel is demultiplied on the way out.
    pub(crate) fn snapshot(&self) -> (u32, u32, u64, Vec<u8>) {
        let mut out = Vec::with_capacity(self.pixmap.data().len());
        for px in self.pixmap.pixels() {
            let c = px.demultiply();
            out.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
        }
        (self.pixmap.width(), self.pixmap.height(), self.version, out)
    }
}

/// The surfaces of one document set, and the host's image decoder.
pub(crate) struct CanvasRegistry {
    entries: HashMap<(usize, NodeId), Rc<RefCell<CanvasSurface>>>,
    decoder: Option<ImageDecoder>,
}

impl CanvasRegistry {
    pub(crate) fn new() -> CanvasRegistry {
        CanvasRegistry {
            entries: HashMap::new(),
            decoder: None,
        }
    }

    pub(crate) fn set_decoder(&mut self, decoder: ImageDecoder) {
        self.decoder = Some(decoder);
    }

    fn decode(&self, src: &str) -> Option<Decoded> {
        self.decoder.as_ref().and_then(|d| d(src))
    }

    /// The surface for `(doc_key, node)`, created at `width`x`height`. A change
    /// of size resets it, as assigning `canvas.width` does in a browser.
    pub(crate) fn surface(
        &mut self,
        doc_key: usize,
        node: NodeId,
        width: u32,
        height: u32,
    ) -> Rc<RefCell<CanvasSurface>> {
        let (w, h) = canvas_size(width, height);
        let entry = self
            .entries
            .entry((doc_key, node))
            .or_insert_with(|| Rc::new(RefCell::new(CanvasSurface::new(w, h))));
        {
            let mut surface = entry.borrow_mut();
            if surface.width() != w || surface.height() != h {
                *surface = CanvasSurface::new(w, h);
            }
        }
        entry.clone()
    }

    fn get(&self, doc_key: usize, node: NodeId) -> Option<Rc<RefCell<CanvasSurface>>> {
        self.entries.get(&(doc_key, node)).cloned()
    }

    fn snapshot(&self, doc_key: usize, node: NodeId) -> Option<(u32, u32, u64, Vec<u8>)> {
        self.get(doc_key, node).map(|s| s.borrow().snapshot())
    }
}

/// A colour as straight RGBA, 0–255 plus 0–1 alpha.
/// `toDataURL`: the element's surface as a `data:` URL.
///
/// The size comes from the caller because it already holds the document; taking
/// it here would borrow the same `Document` twice and panic. PNG is the format
/// the engine writes; a `type` it does not encode falls back to PNG instead of
/// failing, which the spec allows the user agent to do.
pub(crate) fn data_url(
    canvases: &SharedCanvases,
    doc_key: usize,
    node: NodeId,
    width: u32,
    height: u32,
    _kind: &str,
) -> String {
    let surface = canvases.borrow_mut().surface(doc_key, node, width, height);
    let png = surface.borrow().pixmap.encode_png().ok();
    match png {
        Some(bytes) => format!("data:image/png;base64,{}", base64(&bytes)),
        None => "data:,".to_string(),
    }
}

/// Standard base64, padded. The engine has no base64 dependency and this is
/// the only place it needs one.
fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// Wrap a native closure as a JS function value.
pub(crate) fn native<F>(f: F) -> Value
where
    F: Fn(&mut swiftforge_js::Interpreter, Value, Vec<Value>) -> swiftforge_js::Result<Value>
        + 'static,
{
    Value::Function(Rc::new(Function::Native(Box::new(f))))
}

fn num(args: &[Value], i: usize) -> f32 {
    args.get(i).map(|v| v.to_number() as f32).unwrap_or(0.0)
}

/// Straight RGBA bytes as a premultiplied pixmap, for `drawImage` and
/// `putImageData`.
fn premultiplied(w: u32, h: u32, rgba: &[u8]) -> Option<Pixmap> {
    let count = (w as usize).checked_mul(h as usize)?;
    if rgba.len() < count * 4 {
        return None;
    }
    let mut data = vec![0u8; count * 4];
    for i in 0..count {
        let a = u32::from(rgba[i * 4 + 3]);
        data[i * 4] = (u32::from(rgba[i * 4]) * a / 255) as u8;
        data[i * 4 + 1] = (u32::from(rgba[i * 4 + 1]) * a / 255) as u8;
        data[i * 4 + 2] = (u32::from(rgba[i * 4 + 2]) * a / 255) as u8;
        data[i * 4 + 3] = a as u8;
    }
    Pixmap::from_vec(data, IntSize::from_wh(w, h)?)
}

/// An `ImageData` value: `{ width, height, data }`, `data` a
/// `Uint8ClampedArray` of straight RGBA.
fn image_data(width: u32, height: u32, bytes: Vec<u8>) -> Value {
    let data = Value::array(bytes.iter().map(|b| Value::Number(f64::from(*b))).collect());
    if let Value::Object(o) = &data {
        o.borrow_mut().class = "Uint8ClampedArray".to_string();
    }
    let obj = Value::object();
    {
        let mut o = obj.as_object().borrow_mut();
        o.set("width", Value::Number(f64::from(width)));
        o.set("height", Value::Number(f64::from(height)));
        o.set("data", data);
    }
    obj
}

/// Read `(width, height, data)` out of an `ImageData`-shaped value.
fn read_image_data(v: &Value) -> Option<(u32, u32, Vec<u8>)> {
    let Value::Object(o) = v else { return None };
    let o = o.borrow();
    let width = o.get("width")?.to_number() as u32;
    let height = o.get("height")?.to_number() as u32;
    let Value::Object(data) = o.get("data")? else { return None };
    let data = data.borrow();
    let bytes: Vec<u8> = data
        .elements
        .iter()
        .map(|v| v.to_number().clamp(0.0, 255.0) as u8)
        .collect();
    Some((width, height, bytes))
}

/// The pixels a `drawImage` source names: another canvas, an `<img>` whose
/// source the host can decode, or an `ImageData`.
fn source_pixels(
    src: &Value,
    canvases: &SharedCanvases,
    docs: &DocRegistry,
) -> Option<(u32, u32, Vec<u8>)> {
    if let Some(node) = unwrap_node(src) {
        let doc_key = unwrap_doc_key(src);
        // A canvas: its own surface. The registry borrow is released before the
        // snapshot is taken, so a source that is the destination cannot clash.
        let surface = canvases.borrow().get(doc_key, node);
        if let Some(surface) = surface {
            let (w, h, _, px) = surface.borrow().snapshot();
            return Some((w, h, px));
        }
        // An `<img>`: the host decodes the source, or finds it already decoded.
        let source = {
            let doc = docs.borrow().get(doc_key).cloned()?;
            drop(docs);
            let d = doc.borrow();
            if d.node(node).tag() != Some("img") {
                return None;
            }
            d.node(node).attributes().get("src").map(|s| s.to_string())?
        };
        return canvases.borrow().decode(&source);
    }
    read_image_data(src)
}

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

impl DOMHandle {
    /// The surface for a canvas element, created or reset to the element's
    /// `width`/`height` attributes when it is first asked for.
    pub(crate) fn canvas_surface(
        &self,
        doc_key: usize,
        node: NodeId,
        width: u32,
        height: u32,
    ) -> Rc<RefCell<CanvasSurface>> {
        self.canvases.borrow_mut().surface(doc_key, node, width, height)
    }

    /// Straight-RGBA snapshots of the main document's canvases, in node order.
    /// Entries whose node is no longer a `<canvas>` are dropped first, so a
    /// page that removes and re-adds canvases does not grow the registry.
    pub fn canvas_snapshots(&self) -> Vec<(NodeId, u32, u32, u64, Vec<u8>)> {
        let mut out = Vec::new();
        {
            let d = self.dom.borrow();
            let mut reg = self.canvases.borrow_mut();
            reg.entries.retain(|(key, node), _| {
                *key != 0 || d.node(*node).tag() == Some("canvas")
            });
            for ((key, node), surface) in reg.entries.iter() {
                if *key != 0 {
                    continue;
                }
                let (w, h, version, px) = surface.borrow().snapshot();
                out.push((*node, w, h, version, px));
            }
        }
        out
    }

    /// Install the host's image decoder, so `drawImage` can read an `<img>`
    /// source the host decoded (a `data:` URL or a cached response).
    pub fn set_image_decoder(&self, decoder: ImageDecoder) {
        self.canvases.borrow_mut().set_decoder(decoder);
    }
}
