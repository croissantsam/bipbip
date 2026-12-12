//! A confined renderer decodes no picture, so its host lends one to the page.
//!
//! The shell's platform player shows a `<video>` in a sandboxed renderer (ADR
//! 0066): that process never asks the codec service, so `frame_at` has no
//! picture of its own. A page that captures the element must still get the
//! pixels on screen (ADR 0077): the element asks for them, the host reads the
//! request from the media snapshot, and hands the picture back over the pipe.

mod process_support;

use process_support::*;
use swiftforge_browser::{SessionQuery, SessionValue};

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

/// The integer a media snapshot field holds, for the one element the page has.
fn snapshot_number(json: &str, name: &str) -> Option<u32> {
    let at = json.find(&format!("\"{name}\":"))? + name.len() + 3;
    json[at..]
        .split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

#[test]
fn a_page_reads_the_picture_its_host_lends_the_element() {
    // The page captures the video and asks for a frame. The engine has no
    // picture of its own here, so the read waits for the host's lend.
    let page = format!(
        "<html><body style='margin:0'><video id='v' width='64' height='64' \
         src='data:video/mp4;base64,{}'></video>\
         <script>\
           window.pixel = '';\
           window.read = function () {{\
             window.pixel = '';\
             var track = document.getElementById('v').captureStream().getVideoTracks()[0];\
             var reader = new MediaStreamTrackProcessor({{track: track}})\
               .readable.getReader();\
             reader.read().then(function (r) {{\
               var frame = r.value;\
               var bytes = new Uint8Array(frame.allocationSize());\
               frame.copyTo(bytes);\
               var at = (32 * 64 + 32) * 4;\
               window.pixel = bytes[at] + ',' + bytes[at+1] + ',' + bytes[at+2];\
               frame.close();\
             }}, function (e) {{ window.pixel = e.name; }});\
           }};\
         </script></body></html>",
        base64(RED_H264)
    );
    let mut session = Session::spawn(command()).expect("spawn renderer");
    session
        .load("https://site.test/", page.as_bytes())
        .expect("load");
    wait_for_frame(&mut session);

    // With no picture of its own, this process answers the read with the state
    // a track has before any frame: the page does not get made-up pixels.
    session
        .query(SessionQuery::Eval("window.read()".into()), Duration::from_secs(5))
        .expect("the page reads");
    assert_eq!(
        wait_text(&mut session, "window.pixel"),
        "InvalidStateError",
        "a read with no picture says so"
    );

    // The element says it wants its picture, and names itself for the lend.
    let json = match session
        .query(SessionQuery::MediaJson, Duration::from_secs(5))
        .unwrap()
    {
        SessionValue::Text(text) => text,
        other => panic!("expected the media snapshot, got {other:?}"),
    };
    assert!(
        json.contains("\"needsPicture\":true"),
        "the page must ask for the element's picture: {json}"
    );
    let node = snapshot_number(&json, "node").expect("the element's node");

    // The host paints a red 64x64 picture and hands it over, then the page
    // reads it through the stream's own track.
    let mut rgba = vec![0u8; 64 * 64 * 4];
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.copy_from_slice(&[255, 0, 0, 255]);
    }
    session
        .query(
            SessionQuery::MediaPicture {
                node,
                width: 64,
                height: 64,
                rgba,
            },
            Duration::from_secs(5),
        )
        .expect("the host's picture");
    session
        .query(SessionQuery::Eval("window.read()".into()), Duration::from_secs(5))
        .expect("the page reads");

    assert_eq!(
        wait_text(&mut session, "window.pixel"),
        "255,0,0",
        "the captured frame is the picture the host lent"
    );
}

/// The first non-empty answer of an expression in the page.
fn wait_text(session: &mut Session, expr: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let _ = session.pump(Duration::from_millis(50));
        if let Ok(SessionValue::Text(text)) = session.query(
            SessionQuery::EvalString(expr.to_string()),
            Duration::from_secs(5),
        ) {
            if !text.is_empty() {
                return text;
            }
        }
        assert!(Instant::now() < deadline, "{expr} never answered");
    }
}
