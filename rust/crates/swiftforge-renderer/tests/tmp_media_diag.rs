//! Temporary diagnostic: a `<video>` in the renderer process.

mod process_support;

use process_support::*;
use swiftforge_browser::SessionQuery;

const RED_H264: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../fixtures/media/red-h264.mp4"
));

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
fn diag_data_video_in_renderer() {
    let page = format!(
        "<html><body style='margin:0'><h1>Title</h1>\
         <video id='v' muted width='320' height='240' \
         src='data:video/mp4;base64,{}'></video></body></html>",
        base64(RED_H264)
    );
    let mut session = Session::spawn(command()).expect("spawn renderer");
    session
        .load("https://site.test/", page.as_bytes())
        .expect("load");
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut frames = 0;
    let mut last = None;
    while Instant::now() < deadline {
        if let Some(frame) = session.pump(Duration::from_millis(250)).expect("pump") {
            frames += 1;
            last = Some(frame);
            if frames >= 4 {
                break;
            }
        }
    }
    match last {
        Some(frame) => {
            let red = frame
                .rgba
                .chunks_exact(4)
                .filter(|p| p[0] > 200 && p[1] < 70 && p[2] < 70)
                .count();
            let white = frame
                .rgba
                .chunks_exact(4)
                .filter(|p| *p == [255, 255, 255, 255])
                .count();
            let blue = frame
                .rgba
                .chunks_exact(4)
                .filter(|p| p[2] > 200 && p[0] < 80)
                .count();
            println!(
                "frames={frames} size={}x{} red={red} white={white} blue={blue} runs={:?}",
                frame.width,
                frame.height,
                frame.text_runs.iter().map(|r| r.text.clone()).collect::<Vec<_>>()
            );
        }
        None => println!("frames=0 (no frame at all)"),
    }
    let t = Duration::from_secs(10);
    for script in [
        "document.getElementById('v').readyState",
        "document.getElementById('v').videoWidth",
        "document.getElementById('v').error ? document.getElementById('v').error.message : 'no error'",
    ] {
        match session.query(SessionQuery::EvalString(script.into()), t) {
            Ok(v) => println!("{script} => {v:?}"),
            Err(e) => println!("{script} => error {e:?}"),
        }
    }
}
