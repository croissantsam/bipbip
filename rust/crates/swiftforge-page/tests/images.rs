//! Replaced content paints: a decoded `<img>` and an inline `<svg>` both reach
//! the canvas, in their own box.

use swiftforge_net::MockFetcher;
use swiftforge_page::{navigate, InteractivePage, Viewport};
use swiftforge_render::Canvas;

fn viewport() -> Viewport {
    Viewport {
        width: 200.0,
        height: 120.0,
    }
}

fn count(canvas: &Canvas, colour: [u8; 3]) -> usize {
    canvas
        .pixels
        .chunks_exact(4)
        .filter(|p| p[0] == colour[0] && p[1] == colour[1] && p[2] == colour[2])
        .count()
}

fn pixel(canvas: &Canvas, x: usize, y: usize) -> [u8; 4] {
    let i = (y * canvas.width + x) * 4;
    [
        canvas.pixels[i],
        canvas.pixels[i + 1],
        canvas.pixels[i + 2],
        canvas.pixels[i + 3],
    ]
}

// A 1x1 red GIF. `data:` images are decoded by the loader, so no fetcher route
// is needed for the bytes themselves.
const RED_GIF: &str = "data:image/gif;base64,R0lGODlhAQABAPAAAP8AAAAAACH5BAAAAAAALAAAAAABAAEAAAICRAEAOw==";

#[test]
fn an_img_paints_its_decoded_pixels() {
    let mut f = MockFetcher::new();
    f.route(
        "http://site.test/",
        "text/html",
        &format!(
            "<html><body style='margin:0'>\
             <img src='{RED_GIF}' width='40' height='20'>\
             </body></html>"
        ),
    );
    let (page, report) = navigate(&f, "http://site.test/", viewport()).expect("navigate");
    assert_eq!(report.images, 1, "the image should decode");
    let canvas = page.canvas().expect("canvas");
    assert_eq!(
        pixel(canvas, 20, 10),
        [255, 0, 0, 255],
        "the image's box should hold its red pixel"
    );
    assert_eq!(
        pixel(canvas, 60, 10),
        [255, 255, 255, 255],
        "nothing paints outside the box"
    );
}

#[test]
fn an_inline_svg_honours_its_view_box() {
    // The rect fills a 10x5 `viewBox` inside a 40x20 box, so it covers the
    // whole box; without the viewBox it would paint a 10x5 patch in the corner.
    let mut page = InteractivePage::new(
        "<html><body style='margin:0'>\
         <svg width='40' height='20' viewBox='0 0 10 5'>\
         <rect width='10' height='5' fill='#00ff00'/></svg>\
         </body></html>",
        viewport(),
    );
    page.set_page_url("https://site.test/".to_string());
    page.render();
    let canvas = page.canvas().expect("canvas");
    assert!(
        count(canvas, [0, 255, 0]) > 500,
        "the scaled rect should cover most of the 40x20 box"
    );
    assert_eq!(
        pixel(canvas, 35, 18),
        [0, 255, 0, 255],
        "the viewBox stretches the rect to the box's far corner"
    );
}

#[test]
fn an_inline_svg_paints_inside_its_box() {
    let mut page = InteractivePage::new(
        "<html><body style='margin:0'>\
         <svg width='40' height='20'><rect width='40' height='20' fill='#00ff00'/></svg>\
         </body></html>",
        viewport(),
    );
    page.set_page_url("https://site.test/".to_string());
    page.render();
    let canvas = page.canvas().expect("canvas");
    assert!(
        count(canvas, [0, 255, 0]) > 500,
        "the svg's rect should paint 40x20 green"
    );
    assert_eq!(pixel(canvas, 20, 10), [0, 255, 0, 255]);
    assert_eq!(pixel(canvas, 60, 10), [255, 255, 255, 255]);
}

#[test]
fn an_inline_svg_restores_a_camel_case_attribute() {
    // `gradientTransform` rotates the gradient 90 degrees, so it runs top to
    // bottom: red at the top, blue at the bottom. Lowercase the name and the
    // parser ignores it, leaving the gradient horizontal (both corners red).
    let mut page = InteractivePage::new(
        "<html><body style='margin:0'>\
         <svg width='40' height='20'>\
         <defs>\
         <linearGradient id='g' gradientUnits='userSpaceOnUse' x1='0' y1='0' x2='20' y2='0' \
         gradientTransform='rotate(90)'>\
         <stop offset='0' stop-color='#ff0000'/>\
         <stop offset='1' stop-color='#0000ff'/>\
         </linearGradient>\
         </defs>\
         <rect width='40' height='20' fill='url(#g)'></rect>\
         </svg></body></html>",
        viewport(),
    );
    page.set_page_url("https://site.test/".to_string());
    page.render();
    let canvas = page.canvas().expect("canvas");
    let top = pixel(canvas, 4, 2);
    let bottom = pixel(canvas, 4, 17);
    assert!(
        top[0] > 200 && top[2] < 60,
        "the top of the rotated gradient is red: {top:?}"
    );
    assert!(
        bottom[2] > 200 && bottom[0] < 60,
        "the bottom of the rotated gradient is blue: {bottom:?}"
    );
}

#[test]
fn an_inline_svg_restores_a_camel_case_filter_element() {
    // A `feGaussianBlur` with `stdDeviation='2'` softens the 8x8 rect's edges.
    // Lowercase the element name and the filter has no primitives, so the edge
    // stays hard and a pixel just inside it is still pure red.
    let mut page = InteractivePage::new(
        "<html><body style='margin:0'>\
         <svg width='40' height='20'>\
         <defs><filter id='f'><feGaussianBlur stdDeviation='2'/></filter></defs>\
         <rect x='4' y='4' width='8' height='8' fill='#ff0000' filter='url(#f)'/>\
         </svg></body></html>",
        viewport(),
    );
    page.set_page_url("https://site.test/".to_string());
    page.render();
    let canvas = page.canvas().expect("canvas");
    let centre = pixel(canvas, 8, 8);
    assert!(centre[0] > 200, "the rect still paints red: {centre:?}");
    // The pixel just inside the edge must be neither the hard red of an
    // unfiltered rect nor the white of a rect a broken filter failed to paint.
    let edge = pixel(canvas, 11, 8);
    assert!(
        edge[0] > 150 && edge[1] > 40 && edge[1] < 200,
        "a blur mixes white into the pixel just inside the edge: {edge:?}"
    );
}

#[test]
fn an_inline_svg_escapes_its_decoded_text_and_attributes() {
    // The tokenizer decodes `&amp;` and `&quot;` into a bare `&` and `"`, and an
    // inline SVG is serialized back to XML to be decoded. Written out unescaped,
    // that markup is not well-formed and the whole image fails to decode, so
    // nothing paints at all.
    let mut page = InteractivePage::new(
        "<html><body style='margin:0'>\
         <svg width='40' height='20'>\
         <title>A &amp; B &quot;quoted&quot;</title>\
         <rect width='40' height='20' fill='#00ff00' data-note='a &quot;q&quot; &amp; b'/>\
         </svg></body></html>",
        viewport(),
    );
    page.set_page_url("https://site.test/".to_string());
    page.render();
    let canvas = page.canvas().expect("canvas");
    assert!(
        count(canvas, [0, 255, 0]) > 500,
        "an escaped `&` and quote must not break the decode"
    );
    assert_eq!(pixel(canvas, 20, 10), [0, 255, 0, 255]);
}

#[test]
fn an_inline_svg_declares_the_xlink_namespace() {
    // `xlink:href` is an undeclared prefix in XML unless the namespace is
    // declared, and an undeclared prefix makes the whole document ill-formed,
    // so nothing decodes at all. The gradient inherits its stops through the
    // reference, so a copy that decodes but ignores `xlink:href` is not red to
    // blue either. `inkscape:label` is an attribute under another undeclared
    // prefix: it must be dropped rather than written back.
    let mut page = InteractivePage::new(
        "<html><body style='margin:0'>\
         <svg width='40' height='20'>\
         <defs>\
         <linearGradient id='g' gradientUnits='userSpaceOnUse' x1='0' y1='0' x2='40' y2='0'>\
         <stop offset='0' stop-color='#ff0000'/>\
         <stop offset='1' stop-color='#0000ff'/>\
         </linearGradient>\
         <linearGradient id='g2' xlink:href='#g'/>\
         </defs>\
         <rect width='40' height='20' fill='url(#g2)' inkscape:label='box'></rect>\
         </svg></body></html>",
        viewport(),
    );
    page.set_page_url("https://site.test/".to_string());
    page.render();
    let canvas = page.canvas().expect("canvas");
    let left = pixel(canvas, 4, 10);
    let right = pixel(canvas, 36, 10);
    assert!(
        left[0] > 200 && left[2] < 60,
        "an undeclared `xlink:` prefix must not stop the decode: {left:?}"
    );
    assert!(
        right[2] > 200 && right[0] < 60,
        "the referenced gradient's stops are inherited: {right:?}"
    );
}

// `<use>` clones the element it references. `href` is SVG 2's spelling; the
// serializer keeps it as written, and the `xlink:` form in the next test only
// decodes at all because the root declares that namespace.
const USE_PAGE: &str = "<html><body style='margin:0'>\
 <svg width='40' height='20'>\
 <defs><rect id='r' width='20' height='20' fill='#00ff00'/></defs>\
 <use {}='#r' x='20' y='0'/>\
 </svg></body></html>";

fn assert_the_use_cloned_the_rect(attribute: &str) {
    let mut page = InteractivePage::new(&USE_PAGE.replace("{}", attribute), viewport());
    page.set_page_url("https://site.test/".to_string());
    page.render();
    let canvas = page.canvas().expect("canvas");
    assert_eq!(
        pixel(canvas, 30, 10),
        [0, 255, 0, 255],
        "`{attribute}` must clone the referenced rect, offset by x=20"
    );
    assert_eq!(
        pixel(canvas, 10, 10),
        [255, 255, 255, 255],
        "the rect itself sits in `<defs>` and paints only through the use"
    );
}

#[test]
fn an_inline_svg_resolves_a_use_href() {
    assert_the_use_cloned_the_rect("href");
}

#[test]
fn an_inline_svg_resolves_a_use_xlink_href() {
    assert_the_use_cloned_the_rect("xlink:href");
}

/// The pixels of an inline `<svg>` are cached under a hash of its markup, and a
/// frame skips the decode when that key is already in the cache. A mutated
/// icon must mint a new key: otherwise the page would keep the old picture.
#[test]
fn a_changed_inline_svg_paints_its_new_colour() {
    let mut page = InteractivePage::new(
        "<html><body style='margin:0'>\
         <svg id='s' width='40' height='20'><rect width='40' height='20' fill='#00ff00'/></svg>\
         </body></html>",
        viewport(),
    );
    page.set_page_url("https://site.test/".to_string());
    page.render();
    assert_eq!(pixel(page.canvas().expect("canvas"), 20, 10), [0, 255, 0, 255]);
    page.run_script(
        "document.getElementById('s').querySelector('rect').setAttribute('fill', '#ff0000'); 'ok'",
    )
    .expect("the fill change");
    page.render();
    assert_eq!(
        pixel(page.canvas().expect("canvas"), 20, 10),
        [255, 0, 0, 255],
        "the new fill did not reach the canvas"
    );
}
