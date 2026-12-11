//! A `<video>` paints the decoded picture inside its box.
//!
//! This drives the whole path — markup → layout → media element → container →
//! platform decoder → display list → pixels — the way a page does. The fixture
//! is one second of a solid red 64x64 picture, H.264 in an MP4.

use swiftforge_page::{navigate, Viewport};
use swiftforge_net::MockFetcher;
use swiftforge_render::Canvas;

const RED_H264: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../fixtures/media/red-h264.mp4"
));

/// Standard base64 with padding: the one form a `data:` URL takes.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn viewport() -> Viewport {
    Viewport {
        width: 200.0,
        height: 120.0,
    }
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

#[test]
fn a_video_paints_a_decoded_frame_inside_its_box() {
    // The element is 40x20 at the page origin and the playback head sits at
    // 0.3 s, inside the second frame of a one-second video. Red must appear
    // inside the box and the page must stay white outside it.
    let mut f = MockFetcher::new();
    f.route(
        "http://site.test/",
        "text/html",
        &format!(
            "<html><body style='margin:0'>\
             <video id='v' width='40' height='20' src='data:video/mp4;base64,{}'></video>\
             <script>document.getElementById('v').currentTime = 0.3;</script>\
             </body></html>",
            base64(RED_H264)
        ),
    );
    let (page, report) = navigate(&f, "http://site.test/", viewport()).expect("navigate");
    assert!(report.failed.is_empty(), "the page loaded: {:?}", report.failed);
    let canvas = page.canvas().expect("canvas");
    let inside = pixel(canvas, 20, 10);
    assert!(
        inside[0] > 200 && inside[1] < 70 && inside[2] < 70,
        "the decoded frame must reach the page: {inside:?}"
    );
    assert_eq!(
        pixel(canvas, 100, 60),
        [255, 255, 255, 255],
        "nothing paints outside the video box"
    );
}

#[test]
fn a_page_draws_a_video_frame_into_its_canvas() {
    // `drawImage(video)`: the canvas takes the picture the playhead is on, then
    // the page paints that canvas. The video's own box stays white, so the red
    // pixel can only come from the canvas.
    let mut f = MockFetcher::new();
    f.route(
        "http://site.test/",
        "text/html",
        &format!(
            "<html><body style='margin:0'>\
             <video id='v' style='display:none' src='data:video/mp4;base64,{}'></video>\
             <canvas id='c' width='20' height='10' style='display:block;width:100px;height:50px'></canvas>\
             <script>\
               var v = document.getElementById('v');\
               v.currentTime = 0.3;\
               var g = document.getElementById('c').getContext('2d');\
               g.drawImage(v, 0, 0, 20, 10);\
             </script>\
             </body></html>",
            base64(RED_H264)
        ),
    );
    let (page, report) = navigate(&f, "http://site.test/", viewport()).expect("navigate");
    assert!(report.failed.is_empty(), "the page loaded: {:?}", report.failed);
    let canvas = page.canvas().expect("canvas");
    let inside = pixel(canvas, 20, 10);
    assert!(
        inside[0] > 200 && inside[1] < 70 && inside[2] < 70,
        "the video's frame must reach the canvas: {inside:?}"
    );
}

#[test]
fn a_page_hears_each_presented_frame_through_request_video_frame_callback() {
    // The callback runs once, with the picture's size and the media time it was
    // presented at. It writes what it saw back into the element, which the
    // media snapshot reports: `volume` 1 means the metadata named a 64-pixel
    // picture, and `muted` true means it was the first presentation.
    let mut f = MockFetcher::new();
    f.route(
        "http://site.test/",
        "text/html",
        &format!(
            "<html><body style='margin:0'>\
             <video id='v' width='40' height='20' src='data:video/mp4;base64,{}'></video>\
             <script>\
               var v = document.getElementById('v');\
               v.currentTime = 0.3;\
               v.requestVideoFrameCallback(function (now, metadata) {{\
                 v.volume = metadata.width / 64;\
                 v.muted = metadata.presentedFrames === 1;\
               }});\
               v.play();\
             </script>\
             </body></html>",
            base64(RED_H264)
        ),
    );
    let (mut page, report) = navigate(&f, "http://site.test/", viewport()).expect("navigate");
    assert!(report.failed.is_empty(), "the page loaded: {:?}", report.failed);
    // The presentation queues the callback as a page task; the frame after it
    // runs the task, and the element answers what the callback wrote.
    let mut heard = false;
    for _ in 0..20 {
        let _ = page.render();
        let json = page.media_json();
        if json.contains("\"muted\":true") && json.contains("\"volume\":1") {
            heard = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    assert!(
        heard,
        "the callback must run once with the picture's size and presentation: {}",
        page.media_json()
    );
}

#[test]
fn a_video_without_a_source_paints_nothing() {
    // An element with no `src` has no picture; the page shows through instead of
    // a black rectangle, exactly as a browser does.
    let mut f = MockFetcher::new();
    f.route(
        "http://site.test/",
        "text/html",
        "<html><body style='margin:0'><video width='40' height='20'></video></body></html>",
    );
    let (page, report) = navigate(&f, "http://site.test/", viewport()).expect("navigate");
    assert!(report.failed.is_empty(), "the page loaded: {:?}", report.failed);
    let canvas = page.canvas().expect("canvas");
    assert_eq!(pixel(canvas, 20, 10), [255, 255, 255, 255]);
}
