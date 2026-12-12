//! Bytes and pixels: `toDataURL`, and the straight-RGBA conversions
//! `putImageData`, `getImageData` and `drawImage` need.

use tiny_skia::{IntSize, Pixmap};

use crate::*;

/// A colour as straight RGBA, 0–255 plus 0–1 alpha.
/// `toDataURL`: the element's surface as a `data:` URL.
///
/// The size comes from the caller because it already holds the document; taking
/// it here would borrow the same `Document` twice and panic. PNG is the format
/// the engine writes; a `type` it does not encode falls back to PNG instead of
/// failing, which the spec allows the user agent to do.
pub fn data_url(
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
pub(crate) fn premultiplied(w: u32, h: u32, rgba: &[u8]) -> Option<Pixmap> {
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

/// 8-bit bytes as a `Uint8ClampedArray`, the array type a canvas hands a page.
pub(super) fn clamped_array(bytes: impl IntoIterator<Item = u8>) -> Value {
    let data = Value::array(
        bytes
            .into_iter()
            .map(|b| Value::Number(f64::from(b)))
            .collect(),
    );
    if let Value::Object(o) = &data {
        o.borrow_mut().class = "Uint8ClampedArray".to_string();
    }
    data
}

/// An `ImageData` value: `{ width, height, data }`, `data` a
/// `Uint8ClampedArray` of straight RGBA.
pub(super) fn image_data(width: u32, height: u32, bytes: Vec<u8>) -> Value {
    let data = clamped_array(bytes);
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
pub(super) fn read_image_data(v: &Value) -> Option<(u32, u32, Vec<u8>)> {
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
/// source the host can decode, a `<video>` at its playhead, a `VideoFrame` the
/// page captured, or an `ImageData`.
pub(crate) fn source_pixels(
    src: &Value,
    canvases: &SharedCanvases,
    nodes: &dyn NodeAccess,
) -> Option<(u32, u32, Vec<u8>)> {
    if let Some((doc_key, node)) = nodes.wrapped(src) {
        // A canvas: its own surface. The registry borrow is released before the
        // snapshot is taken, so a source that is the destination cannot clash.
        let surface = canvases.borrow().get(doc_key, node);
        if let Some(surface) = surface {
            let (w, h, _, px) = surface.borrow().snapshot();
            return Some((w, h, px));
        }
        // An `<img>`: the host decodes the source, or finds it already decoded.
        // A `<video>`: the host answers the picture its playhead is on.
        let (tag, source) = {
            let doc = nodes.document(doc_key)?;
            let d = doc.borrow();
            let tag = d.node(node).tag().map(|t| t.to_string())?;
            let source = d.node(node).attributes().get("src").map(|s| s.to_string());
            (tag, source)
        };
        if tag == "video" {
            return nodes.video_pixels(doc_key, node);
        }
        if tag != "img" {
            return None;
        }
        return canvases.borrow().decode(&source?);
    }
    // A `VideoFrame` the page holds, from a captured track: WebCodecs answers
    // its pixels, so a page can paint what it captures.
    if let Some(pixels) = nodes.frame_pixels(src) {
        return Some(pixels);
    }
    read_image_data(src)
}
