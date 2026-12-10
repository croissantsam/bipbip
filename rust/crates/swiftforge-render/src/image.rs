//! Decoding the bytes a page hands the engine as an image.
//!
//! PNG, JPEG, GIF and WebP come from the `image` crate, SVG from `resvg`, and
//! AVIF from `avif-decode`. AVIF is not in the `image` crate's decoder set: its
//! `avif` feature only encodes, and `avif-native` needs a system `libdav1d`.
//! `avif-decode` (BSD-3-Clause) decodes a still AV1 image in a HEIF container
//! through `aom-decode`/`libaom-sys`, a C codec built from source; a codec is
//! an OS service under `AGENTS.md` rule 1.
//!
//! Everything here answers straight (not premultiplied) RGBA8, which is what
//! the paint path and the image cache expect.

/// Whether `bytes` open an AVIF still: an ISO-BMFF `ftyp` box whose major
/// brand is `avif` or `avis`. Checked before the `image` crate because it
/// reports an AVIF as an unknown format, not as a wrong format.
pub fn is_avif(bytes: &[u8]) -> bool {
    bytes.len() >= 12
        && &bytes[4..8] == b"ftyp"
        && (&bytes[8..12] == b"avif" || &bytes[8..12] == b"avis")
}

/// Decode image bytes into RGBA8. Returns (width, height, pixels).
pub fn decode_image(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    if is_avif(bytes) {
        return decode_avif(bytes);
    }
    let img = image::load_from_memory(bytes).ok()?;
    let rgba = img.to_rgba8();
    Some((rgba.width(), rgba.height(), rgba.into_raw()))
}

/// Decode an AVIF still into RGBA8. Deeper-than-8-bit planes keep their high
/// byte, and a grey image repeats its sample across the three channels, so the
/// caller always gets four bytes per pixel.
pub fn decode_avif(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let decoded = avif_decode::Decoder::from_avif(bytes).ok()?.to_image().ok()?;
    use avif_decode::Image as Decoded;
    Some(match decoded {
        Decoded::Rgba8(img) => (
            img.width() as u32,
            img.height() as u32,
            img.pixels().flat_map(|p| [p.r, p.g, p.b, p.a]).collect(),
        ),
        Decoded::Rgb8(img) => (
            img.width() as u32,
            img.height() as u32,
            img.pixels().flat_map(|p| [p.r, p.g, p.b, 255]).collect(),
        ),
        Decoded::Gray8(img) => (
            img.width() as u32,
            img.height() as u32,
            img.pixels().flat_map(|p| [*p, *p, *p, 255]).collect(),
        ),
        Decoded::Rgba16(img) => (
            img.width() as u32,
            img.height() as u32,
            img.pixels()
                .flat_map(|p| [(p.r >> 8) as u8, (p.g >> 8) as u8, (p.b >> 8) as u8, (p.a >> 8) as u8])
                .collect(),
        ),
        Decoded::Rgb16(img) => (
            img.width() as u32,
            img.height() as u32,
            img.pixels()
                .flat_map(|p| [(p.r >> 8) as u8, (p.g >> 8) as u8, (p.b >> 8) as u8, 255])
                .collect(),
        ),
        Decoded::Gray16(img) => (
            img.width() as u32,
            img.height() as u32,
            img.pixels()
                .flat_map(|p| {
                    let v = (*p >> 8) as u8;
                    [v, v, v, 255]
                })
                .collect(),
        ),
    })
}

/// Decode SVG data into RGBA8. Returns (width, height, pixels).
pub fn decode_svg(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let opt = usvg::Options::default();
    let tree = usvg::Tree::from_data(bytes, &opt).ok()?;
    let size = tree.size().to_int_size();
    let w = size.width().max(1);
    let h = size.height().max(1);
    let mut pixmap = tiny_skia::Pixmap::new(w, h)?;
    resvg::render(&tree, tiny_skia::Transform::default(), &mut pixmap.as_mut());
    Some((w, h, pixmap.data().to_vec()))
}
