//! A `<video>` with a `src` starts loading when the document is ready.
//!
//! The sandboxed renderer paints no picture of its own for a video: the shell's
//! player shows it (ADR 0066). So nothing on that path reads a media property,
//! and before this test the element stayed at `HAVE_NOTHING` for ever: no
//! `loadedmetadata`, and the shell had no URL to play. Resource selection must
//! start at the document, as a browser's does.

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

#[test]
fn a_video_loads_its_source_when_the_page_is_ready() {
    // The page reads no media property: only the renderer's own load may start
    // the source. The handler records the state the event fired at, and the
    // text must still paint beside the video's box.
    let page = format!(
        "<html><body style='margin:0'><h1>Title</h1>\
         <video id='v' muted width='320' height='240' \
         src='data:video/mp4;base64,{}'></video>\
         <script>\
           window.meta = -1;\
           document.getElementById('v').addEventListener('loadedmetadata', function () {{\
             window.meta = this.readyState;\
           }});\
         </script></body></html>",
        base64(RED_H264)
    );
    let mut session = Session::spawn(command()).expect("spawn renderer");
    session
        .load("https://site.test/", page.as_bytes())
        .expect("load");

    let frame = wait_for_frame(&mut session);
    assert!(
        frame.text_runs.iter().any(|r| r.text.contains("Title")),
        "the page must still paint its text beside the video: {:?}",
        frame
            .text_runs
            .iter()
            .map(|r| r.text.clone())
            .collect::<Vec<_>>()
    );

    // `loadstart` and `loadedmetadata` are queued as tasks at the document, so
    // the handler runs on a later frame.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let _ = session.pump(Duration::from_millis(50));
        let state = session
            .query(
                SessionQuery::EvalNumber("window.meta".into()),
                Duration::from_secs(5),
            )
            .unwrap();
        if state == SessionValue::Number(1.0) || state == SessionValue::Number(2.0) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "loadedmetadata never fired, or fired at HAVE_NOTHING: {state:?}"
        );
    }
}
