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

#[test]
fn a_read_tells_the_host_at_once_that_the_page_wants_a_picture() {
    // The demand must not wait for a painted frame: a page whose script waits
    // for its first captured picture would wait for a repaint it does not
    // cause. The renderer reports the read as soon as it answers it.
    let page = format!(
        "<html><body style='margin:0'><video id='v' width='64' height='64' \
         src='data:video/mp4;base64,{}'></video>\
         <script>\
           window.read = function () {{\
             var track = document.getElementById('v').captureStream().getVideoTracks()[0];\
             new MediaStreamTrackProcessor({{track: track}}).readable.getReader().read()\
               .then(function () {{}}, function () {{}});\
           }};\
         </script></body></html>",
        base64(RED_H264)
    );
    let mut session = Session::spawn(command()).expect("spawn renderer");
    session
        .load("https://site.test/", page.as_bytes())
        .expect("load");
    wait_for_frame(&mut session);
    let json = match session
        .query(SessionQuery::MediaJson, Duration::from_secs(5))
        .unwrap()
    {
        SessionValue::Text(text) => text,
        other => panic!("expected the media snapshot, got {other:?}"),
    };
    let node = snapshot_number(&json, "node").expect("the element's node");

    session
        .query(SessionQuery::Eval("window.read()".into()), Duration::from_secs(5))
        .expect("the page reads");

    // The host asks for the demand and gets the node the page read, without
    // waiting for another frame.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let _ = session.pump(Duration::from_millis(50));
        let demands = session.take_media_demands();
        if !demands.is_empty() {
            assert_eq!(demands, vec![node], "the read names its own element");
            return;
        }
        assert!(Instant::now() < deadline, "the host never learned the demand");
    }
}

#[test]
fn a_stream_element_answers_the_picture_its_host_lends() {
    // A `srcObject` element has no file of its own and no picture of its own:
    // its picture is the one the element it captures shows. Once the host lends
    // that one, the element reports its size instead of 0x0, and the page paints
    // it because no shell player has a URL for it (ADR 0077).
    let page = format!(
        "<html><head><style>video {{ display: block }}</style></head>\
         <body style='margin:0'><video id='from' width='64' height='64' \
         src='data:video/mp4;base64,{}'></video>\
         <video id='to' width='64' height='64'></video>\
         <script>\
           window.link = function () {{\
             document.getElementById('to').srcObject =\
               document.getElementById('from').captureStream();\
           }};\
         </script></body></html>",
        base64(RED_H264)
    );
    let mut session = Session::spawn(command()).expect("spawn renderer");
    session
        .load("https://site.test/", page.as_bytes())
        .expect("load");
    wait_for_frame(&mut session);
    let json = match session
        .query(SessionQuery::MediaJson, Duration::from_secs(5))
        .unwrap()
    {
        SessionValue::Text(text) => text,
        other => panic!("expected the media snapshot, got {other:?}"),
    };
    let node = snapshot_number(&json, "node").expect("the capturing element's node");
    session
        .query(
            SessionQuery::Eval("window.link()".into()),
            Duration::from_secs(5),
        )
        .expect("the stream element takes the stream");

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

    assert_eq!(
        wait_text(
            &mut session,
            "String(document.getElementById('to').videoWidth)"
        ),
        "64",
        "the stream element answers the picture's size"
    );
    assert_eq!(
        wait_text(
            &mut session,
            "String(document.getElementById('to').readyState)"
        ),
        "4",
        "a stream with a picture has data"
    );
    // The page paints the stream element from the borrowed picture, so the page
    // shows the red frame. The file element stays the shell's: it paints none.
    session
        .query(SessionQuery::Render, Duration::from_secs(5))
        .expect("repaint");
    let red = |frame: &Frame| {
        frame
            .rgba
            .chunks_exact(4)
            .filter(|p| p[0] > 200 && p[1] < 70 && p[2] < 70)
            .count()
    };
    let frame = wait_for(&mut session, |frame| red(frame) > 1000);
    assert!(
        red(&frame) >= 64 * 64,
        "the stream element's box is the lent picture, got {} red pixels",
        red(&frame)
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
