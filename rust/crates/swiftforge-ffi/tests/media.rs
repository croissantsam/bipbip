//! The C calls that hand a page's media elements to the shell, and the one that
//! drives their transport (ADR 0066, phase 1).
//!
//! Why these tests exist: the shell will put its own player where a `<video>` is
//! (phase 2), so it reads a JSON snapshot across the ABI — the resolved URL, the
//! painted box, the playhead, the duration and the picture size — and it sends
//! play/pause/seek back. The boundary must be proven here: the snapshot must be
//! the page's own, the commands must reach the element's state, and a node that
//! is not media must be refused instead of silently accepted.
//!
//! The renderer-process half of each call (`QueryKind::MediaJson`,
//! `QueryKind::MediaCommand`) is not exercised here: these tests run the
//! in-process engine, and the renderer needs its own binary.

use std::ffi::{c_char, CStr, CString};
use std::ptr;

use swiftforge_ffi::*;

const RED_H264: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../fixtures/media/red-h264.mp4"
));

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap()
}

/// These tests exercise the in-process engine; production requires a renderer.
fn in_process() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| std::env::set_var("SF_RENDERER", "in-process"));
}

fn make_page() -> (*mut SFEngine, *mut SFPage) {
    in_process();
    let ua = cstr("test");
    let cfg = SFEngineConfig {
        user_agent: ua.as_ptr(),
        diagnostics: false,
    };
    let engine = sf_engine_create(&cfg);
    sf_engine_set_in_process_allowed(engine, true);
    let page = sf_page_create(engine);
    (engine, page)
}

/// Load `html` from a temporary file and return the page showing it. The file's
/// URL is the document's, so a relative `src` resolves against it.
fn page_with(html: &str, name: &str) -> (*mut SFEngine, *mut SFPage) {
    let (engine, page) = make_page();
    let dir = std::env::temp_dir().join(format!("sf-ffi-media-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("make the fixture directory");
    let path = dir.join("page.html");
    std::fs::write(&path, html).expect("write the fixture");
    let file = cstr(path.to_str().expect("utf-8 path"));
    let st = sf_page_load_file(engine, page, file.as_ptr());
    assert_eq!(st.code, 0, "load failed: {:?}", last_err());
    let _ = std::fs::remove_dir_all(&dir);
    (engine, page)
}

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

/// A page whose only media is one real H.264 MP4, 1 s of a 64x64 red picture.
fn video_page() -> String {
    video_page_with("")
}

/// The same page, with `extra` on the `<video>` tag (`muted`, for instance).
fn video_page_with(extra: &str) -> String {
    format!(
        "<html><body><video id='v' {extra} src='data:video/mp4;base64,{}' \
         width='320' height='240'></video></body></html>",
        base64(RED_H264)
    )
}

/// Take the snapshot, read it, and free the string the ABI handed over.
///
/// The rect is the box the page painted, so the test paints first, as a shell
/// does before it asks where to put its own player.
fn snapshot(page: *mut SFPage) -> String {
    sf_page_render(page);
    let mut json = ptr::null_mut();
    let st = sf_page_media_json(page, &mut json);
    assert_eq!(st.code, 0, "no snapshot: {:?}", last_err());
    assert!(!json.is_null(), "the call answered no string");
    let owned = unsafe { CStr::from_ptr(json) }.to_string_lossy().into_owned();
    sf_string_free(json);
    owned
}

/// Run one transport command and say whether the element took it.
fn command(page: *mut SFPage, node: u32, name: &str, value: f64) -> bool {
    let name = cstr(name);
    let mut accepted = true;
    let st = sf_page_media_command(page, node, name.as_ptr(), value, &mut accepted);
    assert_eq!(st.code, 0, "the command failed: {:?}", last_err());
    accepted
}

fn last_err() -> String {
    unsafe {
        let p = sf_engine_last_error();
        if p.is_null() {
            "<none>".into()
        } else {
            CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    }
}

#[test]
fn the_media_snapshot_names_the_video_its_box_and_its_resolved_url() {
    // A relative `src`, so the snapshot must carry the URL resolved against the
    // document and not the attribute.
    let (engine, page) = page_with(
        "<html><body><video src='clip.mp4'></video></body></html>",
        "relative",
    );

    let json = snapshot(page);
    assert!(
        json.contains("\"url\":\"file://"),
        "the URL was not resolved against the document: {json}"
    );
    assert!(
        json.contains("/clip.mp4\""),
        "the resolved URL does not name the source: {json}"
    );
    assert!(json.contains("\"tag\":\"video\""), "no video: {json}");
    assert!(
        json.contains("\"rect\":{\"x\":"),
        "the element's box is not in the snapshot: {json}"
    );
    assert!(
        json.contains("\"paused\":true"),
        "a video nobody played is not paused: {json}"
    );

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

#[test]
fn the_media_snapshot_carries_the_playhead_the_duration_and_the_picture_size() {
    let (engine, page) = page_with(&video_page(), "state");
    let json = snapshot(page);

    assert!(json.contains("\"ready\":true"), "no source loaded: {json}");
    assert!(json.contains("\"duration\":1"), "no duration: {json}");
    assert!(
        json.contains("\"width\":64,\"height\":64"),
        "the picture size is not the container's: {json}"
    );
    assert!(json.contains("\"time\":0"), "the playhead did not start: {json}");
    assert!(
        rect_width(&json) > 0.0,
        "the element's box has no width: {json}"
    );

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

#[test]
fn a_media_command_plays_pauses_and_seeks_the_element() {
    let (engine, page) = page_with(&video_page(), "commands");
    let before = snapshot(page);
    let node = node_of(&before);

    assert!(command(page, node, "play", 0.0), "play was not taken");
    assert!(
        snapshot(page).contains("\"paused\":false"),
        "play did not start the transport"
    );

    assert!(command(page, node, "pause", 0.0), "pause was not taken");
    assert!(
        snapshot(page).contains("\"paused\":true"),
        "pause did not stop the transport"
    );

    assert!(command(page, node, "seek", 0.5), "seek was not taken");
    let after = snapshot(page);
    assert!(
        after.contains("\"time\":0.5"),
        "the playhead is not where the seek put it: {after}"
    );

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

#[test]
fn a_page_that_asks_for_picture_in_picture_says_so_in_the_snapshot() {
    // The script asks only when the document says the mode exists, which is the
    // gate a real player checks before it offers the button. The snapshot then
    // names the element the shell's window goes on (ADR 0068).
    let (engine, page) = page_with(
        "<html><body><video id='v'></video><script>\
         if (document.pictureInPictureEnabled) {\
           document.getElementById('v').requestPictureInPicture();\
         }\
         </script></body></html>",
        "pip",
    );
    let json = snapshot(page);
    assert!(
        json.contains("\"pictureInPicture\":true"),
        "the request must reach the shell: {json}"
    );

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

#[test]
fn the_snapshot_carries_the_object_fit_the_page_set() {
    let (engine, page) = page_with(&video_page_with("style='object-fit:cover'"), "fit");
    let json = snapshot(page);

    // The shell's player scales the picture with this (ADR 0066).
    assert!(
        json.contains("\"objectFit\":\"cover\""),
        "the cascade's object-fit did not reach the snapshot: {json}"
    );

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

#[test]
fn a_page_that_mutes_its_video_says_so_in_the_snapshot() {
    let (engine, page) = page_with(&video_page_with("muted"), "muted");
    let json = snapshot(page);

    // The shell's player reads these: it must be silent when the page says so.
    assert!(
        json.contains("\"muted\":true"),
        "the page's mute did not reach the snapshot: {json}"
    );
    assert!(
        json.contains("\"volume\":1"),
        "the element's gain is not in the snapshot: {json}"
    );

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

#[test]
fn a_media_command_on_a_node_that_is_not_media_is_refused() {
    let (engine, page) = page_with(&video_page(), "not-media");
    // Node 1 is the body: a real node, but not a media element.
    assert!(!command(page, 1, "play", 0.0), "a body took play");
    assert!(!command(page, 1, "seek", 0.5), "a body took seek");
    assert!(
        !command(page, node_of(&snapshot(page)), "rewind", 0.0),
        "a command this build does not know was accepted"
    );

    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

#[test]
fn a_page_with_no_media_answers_an_empty_list() {
    let (engine, page) = page_with("<html><body><p>text</p></body></html>", "none");
    let json = snapshot(page);
    assert_eq!(json, "{\"elements\":[]}");
    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

#[test]
fn a_null_page_and_a_page_with_no_document_are_refused() {
    let mut json = ptr::null_mut();
    assert_ne!(
        sf_page_media_json(ptr::null_mut(), &mut json).code,
        0,
        "a null page must be refused"
    );
    assert!(json.is_null(), "a refused call still handed a string over");

    let name = cstr("play");
    let mut accepted = true;
    assert_ne!(
        sf_page_media_command(
            ptr::null_mut(),
            1,
            name.as_ptr(),
            0.0,
            &mut accepted
        )
        .code,
        0
    );
    assert!(!accepted, "a refused command still reported acceptance");

    let (engine, page) = make_page();
    let mut empty = ptr::null_mut();
    assert_ne!(
        sf_page_media_json(page, &mut empty).code,
        0,
        "a page with no document must be refused"
    );
    assert!(empty.is_null());
    sf_page_destroy(engine, page);
    sf_engine_destroy(engine);
}

/// The first element's box width, read from the snapshot's JSON.
fn rect_width(json: &str) -> f64 {
    let at = json.find("\"rect\":").expect("a rect in the snapshot");
    let rest = &json[at..];
    let at = rest.find("\"width\":").expect("a width in the rect") + 8;
    let rest = &rest[at..];
    let end = rest
        .find(|c: char| c != '.' && !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..end].parse().expect("a width")
}

/// The first element's node id, read from the snapshot's JSON.
fn node_of(json: &str) -> u32 {
    let at = json.find("\"node\":").expect("a node in the snapshot") + 7;
    let rest = &json[at..];
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..end].parse().expect("a node id")
}
