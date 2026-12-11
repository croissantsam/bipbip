//! SVG beyond flat shapes: a filter and a mask, decoded by the engine's SVG
//! path.
//!
//! `swiftforge-render` decodes an SVG through `usvg`/`resvg`, which the page's
//! inline `<svg>` reaches after it is serialized. These tests prove that the
//! filter and the mask change the pixels, so a matrix row can say so with a
//! name behind it.

/// A 20×20 SVG: a red square behind a blue one, with `filter` on the blue one
/// and a `mask` on the red one. The filter blurs the square's edge, and the
/// mask makes the right half of the red square transparent.
const FILTERED_AND_MASKED: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20">
  <defs>
    <filter id="blur" x="-50%" y="-50%" width="200%" height="200%">
      <feGaussianBlur stdDeviation="3"/>
    </filter>
    <mask id="left" maskUnits="userSpaceOnUse" x="0" y="0" width="10" height="20">
      <rect x="0" y="0" width="10" height="20" fill="white"/>
    </mask>
  </defs>
  <rect x="0" y="0" width="10" height="20" fill="red" mask="url(#left)"/>
  <rect x="5" y="5" width="10" height="10" fill="blue" filter="url(#blur)"/>
</svg>"#;

fn decode(xml: &str) -> (u32, u32, Vec<u8>) {
    let decoded = swiftforge_render::decode_svg(xml.as_bytes()).expect("the SVG decodes");
    decoded
}

/// The straight RGBA pixel at `(x, y)` counted from the top-left.
fn pixel(svg: &(u32, u32, Vec<u8>), x: u32, y: u32) -> [u8; 4] {
    let (width, _, pixels) = svg;
    let i = ((y * *width + x) * 4) as usize;
    [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
}

/// Whether the pixel is fully transparent.
fn clear(px: [u8; 4]) -> bool {
    px[3] == 0
}

#[test]
fn a_mask_keeps_the_pixels_inside_it_and_hides_the_rest() {
    let svg = decode(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20">
  <defs>
    <mask id="left" maskUnits="userSpaceOnUse" x="0" y="0" width="10" height="20">
      <rect x="0" y="0" width="10" height="20" fill="white"/>
    </mask>
  </defs>
  <rect x="0" y="0" width="20" height="20" fill="red" mask="url(#left)"/>
</svg>"#,
    );
    // Row 10 crosses both halves: the left one is inside the mask (red), the
    // right one is not (nothing was painted there).
    let inside = pixel(&svg, 3, 10);
    let outside = pixel(&svg, 16, 10);
    assert_eq!(
        [inside[0], inside[1], inside[2]],
        [255, 0, 0],
        "the masked-in half is red: {inside:?}"
    );
    assert!(
        clear(outside),
        "the masked-out half is transparent, but reads {outside:?}"
    );
}

#[test]
fn a_gaussian_filter_blurs_the_edge_instead_of_leaving_it_stepped() {
    let svg = decode(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20">
  <defs>
    <filter id="blur" x="-50%" y="-50%" width="200%" height="200%">
      <feGaussianBlur stdDeviation="3"/>
    </filter>
  </defs>
  <rect x="5" y="5" width="10" height="10" fill="blue" filter="url(#blur)"/>
</svg>"#,
    );
    // A blur puts partial alpha beyond the square's own edge at x = 5, and it
    // also softens the inside of that edge towards the background.
    let outside = pixel(&svg, 2, 10);
    assert!(
        outside[3] > 0 && outside[3] < 255,
        "a blurred edge carries partial alpha outside the square, but reads {outside:?}"
    );
    // A blur spreads the square's own alpha too, so its middle is blue with
    // alpha below 255: still the square, not the background.
    let inside = pixel(&svg, 10, 10);
    assert!(
        inside[2] > 150 && inside[3] > 150,
        "the middle of the square is still blue: {inside:?}"
    );
}

/// The two features together, in one document: the filter softens the blue
/// square while the mask hides the right half of the red one.
#[test]
fn a_document_with_a_filter_and_a_mask_paints_both() {
    let svg = decode(FILTERED_AND_MASKED);
    // The blue square's blur reaches past x = 15, so the masked half is proven
    // by the red channel: the masked red never paints there.
    let masked_out = pixel(&svg, 16, 10);
    assert!(
        masked_out[0] < 10,
        "the mask still hides its half, but red painted there: {masked_out:?}"
    );
    // The masked red covers this pixel, and the blurred blue reaches it: left
    // of the square it can only be there through the filter.
    let blurred = pixel(&svg, 2, 10);
    assert!(
        blurred[0] > 200,
        "the mask keeps its half red: {blurred:?}"
    );
    assert!(
        blurred[2] > 10,
        "the filter still blurs the blue square: {blurred:?}"
    );
}
