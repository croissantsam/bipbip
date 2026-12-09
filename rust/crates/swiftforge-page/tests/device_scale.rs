//! Retina rasterization: the frame is drawn at the display's pixel ratio while
//! the viewport, layout and hit testing stay in CSS pixels.

use swiftforge_page::{InteractivePage, Viewport};

fn page(html: &str) -> InteractivePage {
    let mut page = InteractivePage::new(
        html,
        Viewport {
            width: 100.0,
            height: 80.0,
        },
    );
    // The UA sheet gives `body` its 8px margin, as Chrome does; this fixture
    // measures from the viewport edge.
    page.add_author_css("body{margin:0}");
    page
}

#[test]
fn a_scaled_render_rasterizes_at_device_resolution() {
    let mut p = page("<div style=\"width:100px;height:300px;background:#ff0000\"></div>");
    let (w, h) = {
        let canvas = p.render();
        (canvas.width, canvas.height)
    };
    assert_eq!((w, h), (100, 80), "1x: one pixel per CSS pixel");

    p.set_device_scale(2.0);
    let canvas = p.render();
    assert_eq!(
        (canvas.width, canvas.height),
        (200, 160),
        "a 2x frame is twice the viewport in each axis"
    );
    // The background still covers the same CSS area, in device pixels: the
    // pixel at CSS (50, 20) is device (100, 40).
    let idx = (40 * 200 + 100) * 4;
    assert_eq!(&canvas.pixels[idx..idx + 3], &[255, 0, 0]);
}

#[test]
fn layout_stays_in_css_pixels() {
    let mut p = page("<div style=\"width:100px;height:300px;background:#ff0000\"></div>");
    p.render();
    let height = p.content_height();
    assert_eq!(height, 300.0);

    p.set_device_scale(2.0);
    p.render();
    assert_eq!(
        p.content_height(),
        height,
        "content height is a CSS-pixel measure, not a device-pixel one"
    );
    assert_eq!(p.viewport().width, 100.0);
}

#[test]
fn text_runs_are_reported_in_device_pixels() {
    let mut p = page("<p style=\"margin:0;font-size:20px\">Hi</p>");
    p.set_device_scale(2.0);
    p.render();
    let run = p
        .text_runs()
        .iter()
        .find(|r| r.text.contains("Hi"))
        .expect("a text run for the paragraph");
    assert!(
        (run.font_size - 40.0).abs() < 0.01,
        "font size is scaled with the frame: {}",
        run.font_size
    );
}

#[test]
fn spacing_reaches_the_host_text_runs() {
    let mut p = page("<p style=\"margin:0;letter-spacing:2px;word-spacing:5px\">a b</p>");
    p.render();
    let json = p.text_runs_json();
    assert!(json.contains("\"ls\":2"), "{json}");
    assert!(json.contains("\"ws\":5"), "{json}");

    // The host draws in the frame's space, so tracking scales with it.
    p.set_device_scale(2.0);
    p.render();
    let json = p.text_runs_json();
    assert!(json.contains("\"ls\":4"), "{json}");
    assert!(json.contains("\"ws\":10"), "{json}");
}
