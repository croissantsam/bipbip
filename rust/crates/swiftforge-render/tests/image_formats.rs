//! Site images arrive in more than PNG/JPEG/GIF. These pin the decoder the
//! page's `decode_image` path uses, so a format the engine claims is a format
//! that really becomes pixels.

use swiftforge_render::decode_image;

/// A lossless 2x2 WebP: red, green on the top row; blue, white on the bottom.
/// Written by `cwebp -lossless -exact`, so every pixel survives the round trip
/// and the assertion can name exact colours.
const WEBP: &[u8] = &[
    0x52, 0x49, 0x46, 0x46, 0x2c, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38, 0x4c,
    0x1f, 0x00, 0x00, 0x00, 0x2f, 0x01, 0x40, 0x00, 0x00, 0x1f, 0x20, 0x10, 0x48, 0xde, 0x1f, 0x3a,
    0x8d, 0xf9, 0x17, 0x10, 0x14, 0xfc, 0x1f, 0xdd, 0xfc, 0x47, 0x64, 0x0f, 0xe0, 0x06, 0x0c, 0x11,
    0xfd, 0x0f, 0x01, 0x00,
];

fn pixel(width: u32, pixels: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = ((y * width + x) * 4) as usize;
    [
        pixels[i],
        pixels[i + 1],
        pixels[i + 2],
        pixels[i + 3],
    ]
}

#[test]
fn a_webp_image_decodes_to_its_pixels() {
    // WebP is what most sites send for a photo; a PNG-only decoder shows a
    // hole where the image is.
    let (w, h, pixels) = decode_image(WEBP).expect("the WebP decodes");
    assert_eq!((w, h), (2, 2), "the decoder reports the real size");
    assert_eq!(pixel(w, &pixels, 0, 0), [255, 0, 0, 255], "top left is red");
    assert_eq!(pixel(w, &pixels, 1, 0), [0, 255, 0, 255], "top right is green");
    assert_eq!(pixel(w, &pixels, 0, 1), [0, 0, 255, 255], "bottom left is blue");
    assert_eq!(pixel(w, &pixels, 1, 1), [255, 255, 255, 255], "bottom right is white");
}
