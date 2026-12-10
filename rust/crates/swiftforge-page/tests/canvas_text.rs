//! Canvas text is the same shaped run the page paints, not a second text system.
//! `fillText` must put ink inside the box, along the shaped advances, and
//! `measureText` must answer the width that shaper computes — so this drives a
//! page through `navigate` and compares the pixels to `swiftforge-text`.

use swiftforge_net::MockFetcher;
use swiftforge_page::{navigate, Viewport};
use swiftforge_render::Canvas;
use swiftforge_text::{FontSpec, PlatformShaper, Shaper};

fn viewport() -> Viewport {
    Viewport {
        width: 220.0,
        height: 80.0,
    }
}

#[derive(Default)]
struct Ink {
    min_x: usize,
    max_x: usize,
    min_y: usize,
    max_y: usize,
    count: usize,
}

/// The bounding box of the blue pixels: the text's ink.
fn blue_ink(canvas: &Canvas) -> Ink {
    let mut ink = Ink {
        min_x: usize::MAX,
        min_y: usize::MAX,
        ..Ink::default()
    };
    for y in 0..canvas.height {
        for x in 0..canvas.width {
            let i = (y * canvas.width + x) * 4;
            if canvas.pixels[i] == 0 && canvas.pixels[i + 1] == 0 && canvas.pixels[i + 2] == 255 {
                ink.min_x = ink.min_x.min(x);
                ink.max_x = ink.max_x.max(x);
                ink.min_y = ink.min_y.min(y);
                ink.max_y = ink.max_y.max(y);
                ink.count += 1;
            }
        }
    }
    ink
}

#[test]
fn fill_text_paints_the_shaped_run_inside_the_box() {
    // The run is drawn at (10, 30) with a 20px font. Its ink must start at the
    // pen position, follow the advances the shaper reports, and stay above the
    // baseline and inside the canvas box — a canvas that painted at a fixed
    // advance, or nowhere, would fail each of these.
    let mut f = MockFetcher::new();
    f.route(
        "http://site.test/",
        "text/html",
        "<html><body style='margin:0'>\
         <canvas id='c' width='200' height='60'></canvas>\
         <script>\
         var g = document.getElementById('c').getContext('2d');\
         g.font = '20px sans-serif';\
         g.fillStyle = '#0000ff';\
         g.fillText('Hello', 10, 30);\
         </script>\
         </body></html>",
    );
    let (page, report) = navigate(&f, "http://site.test/", viewport()).expect("navigate");
    assert!(report.failed.is_empty(), "the page loaded: {:?}", report.failed);
    let canvas = page.canvas().expect("canvas");

    let shaped = PlatformShaper::default().shape("Hello", 20.0, &FontSpec::default());
    let ink = blue_ink(canvas);
    assert!(ink.count > 40, "fillText painted {} pixels", ink.count);
    assert!(
        (9..=11).contains(&ink.min_x),
        "the run starts at the pen position: left ink at {}",
        ink.min_x
    );
    assert!(
        ink.max_x as f32 >= 10.0 + shaped.width * 0.75,
        "the ink follows the shaped advances: right ink at {}, shaped width {}",
        ink.max_x,
        shaped.width
    );
    assert!(
        (ink.max_x as f32) <= 10.0 + shaped.width + 1.0,
        "the ink does not run past the shaped width: right ink at {}, width {}",
        ink.max_x,
        shaped.width
    );
    assert!(
        ink.max_y <= 30,
        "an alphabetic baseline puts the ink above it: bottom ink at {}",
        ink.max_y
    );
    assert!(
        (ink.min_y as f32) >= 30.0 - shaped.ascent - 2.0,
        "the ink rises by the shaped ascent: top ink at {}, ascent {}",
        ink.min_y,
        shaped.ascent
    );
}

/// Standard base64, padded. The test decodes what `toDataURL` produced, so it
/// reads the real pixels and not the string's shape.
fn base64_decode(text: &str) -> Vec<u8> {
    let value = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => u32::from(c - b'A'),
            b'a'..=b'z' => u32::from(c - b'a') + 26,
            b'0'..=b'9' => u32::from(c - b'0') + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        })
    };
    let mut out = Vec::new();
    let mut acc = 0u32;
    let mut bits = 0u32;
    for c in text.bytes() {
        let Some(v) = value(c) else { continue };
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

#[test]
fn to_data_url_returns_the_pixels_the_canvas_drew() {
    // A red 40x20 surface must come back as a PNG of that surface, not as the
    // empty `data:,` the element used to answer.
    let mut f = MockFetcher::new();
    f.route(
        "http://site.test/",
        "text/html",
        "<html><body style='margin:0'>\
         <canvas id='c' width='40' height='20'></canvas>\
         <script>\
         var c = document.getElementById('c');\
         var g = c.getContext('2d');\
         g.fillStyle = '#ff0000';\
         g.fillRect(0, 0, 40, 20);\
         document.title = c.toDataURL();\
         </script>\
         </body></html>",
    );
    let (page, report) = navigate(&f, "http://site.test/", viewport()).expect("navigate");
    assert!(report.failed.is_empty(), "the page loaded: {:?}", report.failed);
    let url = page.dom().borrow().title();
    assert!(
        !url.is_empty(),
        "the page put the data URL in its title"
    );
    let encoded = url
        .strip_prefix("data:image/png;base64,")
        .unwrap_or_else(|| panic!("toDataURL answered {:?}", &url[..url.len().min(40)]));
    let bytes = base64_decode(encoded);
    let (w, h, pixels) = swiftforge_render::decode_image(&bytes)
        .unwrap_or_else(|| panic!("the data URL is not a PNG: {} bytes", bytes.len()));
    assert_eq!((w, h), (40, 20), "the PNG carries the canvas size");
    let i = (10 * w + 20) as usize * 4;
    assert_eq!(
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]],
        [255, 0, 0, 255],
        "the PNG carries the pixels the canvas drew"
    );
}

#[test]
fn measure_text_answers_the_shaped_width() {
    // `measureText` is a read of the shaper, so the width it answers is the
    // width of the same string shaped at the same font — written into the
    // document title, which is how a page would show it.
    let mut f = MockFetcher::new();
    f.route(
        "http://site.test/",
        "text/html",
        "<html><body style='margin:0'>\
         <canvas id='c' width='200' height='60'></canvas>\
         <script>\
         var g = document.getElementById('c').getContext('2d');\
         g.font = '20px sans-serif';\
         document.title = String(g.measureText('Hello').width);\
         </script>\
         </body></html>",
    );
    let (page, report) = navigate(&f, "http://site.test/", viewport()).expect("navigate");
    assert!(report.failed.is_empty(), "the page loaded: {:?}", report.failed);
    let title_text = page.dom().borrow().title();
    assert!(!title_text.is_empty(), "the page set a title");
    let title = title_text.parse::<f32>().expect("the title is a width");
    let shaped = PlatformShaper::default().shape("Hello", 20.0, &FontSpec::default());
    assert!(
        (title - shaped.width).abs() < 0.01,
        "measureText answered {}, the shaper says {}",
        title,
        shaped.width
    );
    assert!(title > 0.0, "measureText answered a zero width");
}
