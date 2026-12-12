//! `<video>` with a real MP4: its metadata, its transport, its picture.
//!
//! The fixture is one second of a solid red 64x64 picture at 10 fps, H.264 in
//! an MP4 (see `swiftforge-media-codec/tests/mp4.rs` for the ffmpeg command).
//! The page reads the element the way a script does: no private hook, no
//! special case. The picture is read through `video_snapshots`, which is what
//! the host paints.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_html::parse;
use swiftforge_js::Interpreter;
use swiftforge_webapi::{EventLoop, WebContext};

const RED_H264: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../fixtures/media/red-h264.mp4"
));
const RED_VP9_WEBM: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../fixtures/media/red-vp9.webm"
));
const RED_AV1_WEBM: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../fixtures/media/red-av1.webm"
));
const RED_H264_MKV: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../fixtures/media/red-h264.mkv"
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

/// The file's bytes as the body of `new Uint8Array([...])`, so a page can
/// append the same fixture the other tests load from a `data:` URL.
fn byte_array(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| b.to_string())
        .collect::<Vec<_>>()
        .join(",")
}

fn video_url() -> String {
    format!("data:video/mp4;base64,{}", base64(RED_H264))
}

fn setup(html: &str) -> (WebContext, Interpreter<'static>) {
    let parsed = parse(html);
    let dom = Rc::new(RefCell::new(parsed));
    let ctx = WebContext::new_with_dom(dom);
    let ctx = Box::leak(Box::new(ctx));
    let mut interp = Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    (WebContext::from_state(ctx.state.clone()), interp)
}

fn run(ctx: &WebContext, interp: &mut Interpreter<'static>, src: &str) {
    let prog = swiftforge_js::parse(src).expect("script parses");
    EventLoop::run(interp, ctx, &prog).expect("script runs");
}

fn page(tag: &str) -> String {
    format!(
        "<html><body><{tag} id='v' src='{}'></{tag}></body></html>",
        video_url()
    )
}

/// A page whose only video is one WebM or Matroska file.
fn container_page(kind: &str, bytes: &[u8]) -> String {
    format!(
        "<html><body><video id='v' src='data:video/{kind};base64,{}'></video></body></html>",
        base64(bytes)
    )
}

#[test]
fn an_mp4_video_reports_its_size_duration_and_codec_support() {
    // A page decides whether to try a video from these three answers. Each one
    // comes from the file's own headers, so a wrong number here is a page that
    // lays out the wrong box or plays the wrong slice.
    let (ctx, mut interp) = setup(&page("video"));
    run(
        &ctx,
        &mut interp,
        "\
var v = document.getElementById('v');
if (v.videoWidth !== 64) { throw new Error('videoWidth ' + v.videoWidth); }
if (v.videoHeight !== 64) { throw new Error('videoHeight ' + v.videoHeight); }
if (Math.abs(v.duration - 1) > 0.01) { throw new Error('duration ' + v.duration); }
if (v.readyState !== 4) { throw new Error('readyState ' + v.readyState); }
if (v.error) { throw new Error('error ' + v.error.message); }
",
    );
    // The answers a page's `canPlayType` gate depends on. H.264 in an MP4 is
    // real on macOS; WebM and AAC are not decoded yet and must say so.
    let answers = {
        let src = "document.title = [v.canPlayType('video/mp4; codecs=\"avc1.42E01E\"'), \
                   v.canPlayType('video/mp4; codecs=\"vp09.00.10.08\"'), \
                   v.canPlayType('video/webm; codecs=\"vp9\"'), \
                   v.canPlayType('audio/mpeg')].join(',');";
        run(&ctx, &mut interp, &format!("var v = document.getElementById('v');\n{src}"));
        ctx.state.dom.borrow().title()
    };
    let parts: Vec<&str> = answers.split(',').collect();
    assert_eq!(parts.len(), 4, "four answers: {answers}");
    if cfg!(target_os = "macos") {
        assert_eq!(parts[0], "probably", "an H.264 MP4: {answers}");
        assert_eq!(parts[1], "probably", "a VP9 MP4: {answers}");
    } else {
        assert_eq!(parts[0], "", "no decoder on this target: {answers}");
        assert_eq!(parts[1], "", "no decoder on this target: {answers}");
    }
    // WebM is demuxed now: VP9 in it has no configuration record, so the
    // engine cannot decode it itself and answers "maybe".
    assert_eq!(parts[2], "maybe", "a WebM the engine cannot decode: {answers}");
    assert_eq!(parts[3], "", "AAC is not wired yet: {answers}");
}

#[test]
fn play_advances_the_playhead_and_pause_stops_it() {
    // The transport runs on the document's clock, so a timer of 400 ms must
    // find the playhead 400 ms further on, and a pause must freeze it.
    let (ctx, mut interp) = setup(&page("video"));
    run(
        &ctx,
        &mut interp,
        "\
var v = document.getElementById('v');
var log = [];
v.play().then(function () { log.push('played'); }, function (e) { log.push('rejected ' + e.message); });
setTimeout(function () {
  if (!(v.currentTime > 0.3 && v.currentTime < 0.5)) {
    throw new Error('currentTime after 400 ms: ' + v.currentTime);
  }
  v.pause();
  var frozen = v.currentTime;
  setTimeout(function () {
    if (v.currentTime !== frozen) {
      throw new Error('paused but moved: ' + v.currentTime + ' vs ' + frozen);
    }
    document.title = 'ok';
  }, 300);
}, 400);
",
    );
    assert_eq!(ctx.state.dom.borrow().title(), "ok");
}

#[cfg(target_os = "macos")]
#[test]
fn the_playhead_decodes_to_the_picture_on_screen() {
    // 300 ms into a one-second red video: one picture, 64x64, red everywhere.
    // The host paints what this returns, so a wrong picture here is a video
    // that shows garbage.
    let (ctx, mut interp) = setup(&page("video"));
    run(
        &ctx,
        &mut interp,
        "\
var v = document.getElementById('v');
v.currentTime = 0.3;
",
    );
    let frames = ctx.video_snapshots();
    assert_eq!(frames.len(), 1, "one video element, one picture");
    let (node, width, height, version, rgba) = &frames[0];
    let _ = node;
    assert_eq!((*width, *height), (64, 64), "the picture's own size");
    assert_eq!(rgba.len(), 64 * 64 * 4);
    let at = ((32 * 64) + 32) * 4;
    assert!(
        rgba[at] > 200 && rgba[at + 1] < 70 && rgba[at + 2] < 70,
        "the centre pixel is red: {:?}",
        &rgba[at..at + 4]
    );
    assert_eq!(*version, 1, "the first picture is version one");
    // Asking again without moving the playhead must not decode again: the same
    // version comes back.
    let again = ctx.video_snapshots();
    assert_eq!(again[0].3, *version, "a still picture keeps its version");
}

#[test]
fn a_clearkey_session_decrypts_a_sample() {
    // The page's own EME flow: ask for ClearKey, create a session, raise the
    // license request, install the license. The key the session makes usable is
    // the key the engine's sample path then decrypts with, so a session that
    // stored the key and a decryptor that never saw it cannot both pass.
    let (ctx, mut interp) = setup("<html><body></body></html>");
    run(
        &ctx,
        &mut interp,
        "\
var kid = 'AQIDBAUGBwgJCgsMDQ4PEA';
var license = '{\"keys\":[{\"kty\":\"oct\",\"kid\":\"' + kid + '\",\"k\":\"K34VFiiu0qar9xWICc9PPA\"}]}';
navigator.requestMediaKeySystemAccess('org.w3.clearkey', [{ initDataTypes: ['keyids'] }])
  .then(function (access) {
    if (access.keySystem !== 'org.w3.clearkey') { throw new Error('keySystem ' + access.keySystem); }
    var config = access.getConfiguration();
    if (config.initDataTypes.indexOf('keyids') < 0) { throw new Error('initDataTypes'); }
    return access.createMediaKeys();
  })
  .then(function (keys) {
    var session = keys.createSession();
    if (session.expiration === session.expiration) { throw new Error('expiration ' + session.expiration); }
    session.addEventListener('keystatuseschange', function () {
      if (session.keyStatuses.size !== 1) { throw new Error('size ' + session.keyStatuses.size); }
      if (session.keyStatuses.get(kid) !== 'usable') {
        throw new Error('status ' + session.keyStatuses.get(kid));
      }
      document.title = 'usable';
    });
    session.addEventListener('message', function (event) {
      if (event.messageType !== 'license-request') { throw new Error('type ' + event.messageType); }
      if (!(event.message && event.message.length > 0)) { throw new Error('empty request'); }
      session.update(license);
    });
    session.generateRequest('keyids', '{\"kids\":[\"' + kid + '\"]}');
  }, function (e) { throw new Error('access rejected: ' + e.name); });
",
    );
    assert_eq!(ctx.state.dom.borrow().title(), "usable");

    // NIST SP 800-38A F.5.1: the page's key decrypts this ciphertext to this
    // plaintext. The IV is the sample's own, and the key id is the one the page
    // registered.
    let kid: [u8; 16] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
    let iv: [u8; 16] = [
        0xf0, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa, 0xfb, 0xfc, 0xfd,
        0xfe, 0xff,
    ];
    let cipher = [
        0x87, 0x4d, 0x61, 0x91, 0xb6, 0x20, 0xe3, 0x26, 0x1b, 0xef, 0x68, 0x64, 0x99, 0x0d,
        0xb6, 0xce,
    ];
    let plain = swiftforge_eme::decrypt_sample(&kid, &iv, &cipher)
        .expect("the key the page's session installed");
    assert_eq!(
        plain,
        vec![
            0x6b, 0xc1, 0xbe, 0xe2, 0x2e, 0x40, 0x9f, 0x96, 0xe9, 0x3d, 0x7e, 0x11, 0x73, 0x93,
            0x17, 0x2a,
        ],
        "the session's key decrypts the sample to the NIST plaintext"
    );
}

#[test]
fn picture_in_picture_names_the_element_and_exit_fires_the_event() {
    // A player's own PiP button flow: the document says the mode exists, the
    // request names the element, and leaving clears it with the event a page
    // listens for. The shell's window hangs off this state (ADR 0068).
    let (ctx, mut interp) = setup(&page("video"));
    run(
        &ctx,
        &mut interp,
        "\
var v = document.getElementById('v');
if (!document.pictureInPictureEnabled) { throw new Error('the mode is absent'); }
if (document.pictureInPictureElement !== null) { throw new Error('already in the mode'); }
v.addEventListener('enterpictureinpicture', function () { document.title = 'enter'; });
v.addEventListener('leavepictureinpicture', function () {
  document.title += ',leave:' + (document.pictureInPictureElement === null);
});
var request = v.requestPictureInPicture();
request.then(function () {
  if (document.pictureInPictureElement !== v) { throw new Error('the wrong element holds it'); }
  document.exitPictureInPicture();
});
",
    );
    assert_eq!(ctx.state.dom.borrow().title(), "enter,leave:true");
}

#[test]
fn a_webm_video_reports_its_size_duration_and_codec_support() {
    // VP9 in WebM carries no codec configuration record, so the engine reads
    // the container and the metadata and leaves the picture to the shell's
    // platform player (ADR 0066). `readyState` says exactly that: the source is
    // there, the decoder is not, and no error is reported.
    let (ctx, mut interp) = setup(&container_page("webm", RED_VP9_WEBM));
    run(
        &ctx,
        &mut interp,
        "\
var v = document.getElementById('v');
if (v.videoWidth !== 64) { throw new Error('videoWidth ' + v.videoWidth); }
if (v.videoHeight !== 64) { throw new Error('videoHeight ' + v.videoHeight); }
if (Math.abs(v.duration - 1) > 0.01) { throw new Error('duration ' + v.duration); }
if (v.readyState !== 1) { throw new Error('readyState ' + v.readyState); }
if (v.error) { throw new Error('error ' + v.error.message); }
document.title = [
  v.canPlayType('video/webm; codecs=\"vp9\"'),
  v.canPlayType('video/webm'),
  v.canPlayType('video/webm; codecs=\"vp8\"')
].join(',');
",
    );
    assert_eq!(
        ctx.state.dom.borrow().title(),
        "maybe,maybe,maybe",
        "a WebM the engine cannot decode is offered as maybe, never as empty"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_matroska_h264_video_decodes_its_picture() {
    // The Matroska track carries the same avcC record an MP4 has, and its
    // samples are NAL-length prefixed, so the platform decoder takes them.
    let (ctx, mut interp) = setup(&container_page("x-matroska", RED_H264_MKV));
    run(
        &ctx,
        &mut interp,
        "\
var v = document.getElementById('v');
if (v.error) { throw new Error('error ' + v.error.message); }
if (v.readyState !== 4) { throw new Error('readyState ' + v.readyState); }
v.currentTime = 0.3;
",
    );
    let frames = ctx.video_snapshots();
    assert_eq!(frames.len(), 1, "one video element, one picture");
    let (_, width, height, version, rgba) = &frames[0];
    assert_eq!((*width, *height), (64, 64));
    let at = ((32 * 64) + 32) * 4;
    assert!(
        rgba[at] > 200 && rgba[at + 1] < 70 && rgba[at + 2] < 70,
        "the centre pixel is red: {:?}",
        &rgba[at..at + 4]
    );
    assert_eq!(*version, 1, "the first picture is version one");
}

#[cfg(target_os = "macos")]
#[test]
fn a_webm_av1_video_decodes_its_picture() {
    // AV1 in WebM stores its av1C record in CodecPrivate, which is what the
    // platform decoder builds its format from.
    let (ctx, mut interp) = setup(&container_page("webm", RED_AV1_WEBM));
    run(
        &ctx,
        &mut interp,
        "\
var v = document.getElementById('v');
if (v.error) { throw new Error('error ' + v.error.message); }
if (v.readyState !== 4) { throw new Error('readyState ' + v.readyState); }
v.currentTime = 0.3;
",
    );
    let frames = ctx.video_snapshots();
    assert_eq!(frames.len(), 1, "one video element, one picture");
    let (_, width, height, version, rgba) = &frames[0];
    assert_eq!((*width, *height), (64, 64));
    let at = ((32 * 64) + 32) * 4;
    assert!(
        rgba[at] > 200 && rgba[at + 1] < 70 && rgba[at + 2] < 70,
        "the centre pixel is red: {:?}",
        &rgba[at..at + 4]
    );
    assert_eq!(*version, 1, "the first picture is version one");
}

#[test]
fn a_media_source_appended_bytes_become_the_video_source() {
    // A player's own MSE flow: create a source, append the media, hand the
    // object URL to the element. The element must read the appended bytes, not
    // fetch the URL: there is nothing behind a `blob:` URL but these bytes.
    let (ctx, mut interp) = setup("<html><body><video id='v'></video></body></html>");
    let script = format!(
        "\
var v = document.getElementById('v');
var ms = new MediaSource();
var url = URL.createObjectURL(ms);
if (url.indexOf('blob:') !== 0) {{ throw new Error('object URL ' + url); }}
var sb = ms.addSourceBuffer('video/webm; codecs=\"vp9\"');
if (ms.sourceBuffers.length !== 1) {{ throw new Error('no source buffer'); }}
var ended = false;
sb.addEventListener('updateend', function () {{ ended = true; }});
sb.appendBuffer(new Uint8Array([{bytes}]));
if (!sb.updating) {{ throw new Error('appendBuffer did not start'); }}
v.src = url;
if (v.videoWidth !== 64 || v.videoHeight !== 64) {{
  throw new Error('size ' + v.videoWidth + 'x' + v.videoHeight);
}}
if (Math.abs(v.duration - 1) > 0.01) {{ throw new Error('duration ' + v.duration); }}
if (v.readyState !== 1) {{ throw new Error('readyState ' + v.readyState); }}
if (v.error) {{ throw new Error('error ' + v.error.message); }}
ms.endOfStream();
if (ms.readyState !== 'ended') {{ throw new Error('readyState ' + ms.readyState); }}
setTimeout(function () {{
  if (!ended) {{ throw new Error('updateend did not fire'); }}
  if (sb.updating) {{ throw new Error('the buffer is still updating'); }}
  document.title = 'ok';
}}, 0);
",
        bytes = byte_array(RED_VP9_WEBM)
    );
    run(&ctx, &mut interp, &script);
    assert_eq!(ctx.state.dom.borrow().title(), "ok");
}

#[cfg(target_os = "macos")]
#[test]
fn a_media_source_appended_h264_mp4_decodes_its_picture() {
    // The appended MP4 goes through the same coded path a `src` URL does, so
    // the playhead reaches a decoded picture, not just metadata.
    let (ctx, mut interp) = setup("<html><body><video id='v'></video></body></html>");
    let script = format!(
        "\
var v = document.getElementById('v');
var ms = new MediaSource();
var sb = ms.addSourceBuffer('video/mp4; codecs=\"avc1.42E01E\"');
sb.appendBuffer(new Uint8Array([{bytes}]));
v.src = URL.createObjectURL(ms);
if (v.error) {{ throw new Error('error ' + v.error.message); }}
if (v.readyState !== 4) {{ throw new Error('readyState ' + v.readyState); }}
v.currentTime = 0.3;
",
        bytes = byte_array(RED_H264)
    );
    run(&ctx, &mut interp, &script);
    let frames = ctx.video_snapshots();
    assert_eq!(frames.len(), 1, "one video element, one picture");
    let (_, width, height, version, rgba) = &frames[0];
    assert_eq!((*width, *height), (64, 64));
    let at = ((32 * 64) + 32) * 4;
    assert!(
        rgba[at] > 200 && rgba[at + 1] < 70 && rgba[at + 2] < 70,
        "the centre pixel is red: {:?}",
        &rgba[at..at + 4]
    );
    assert_eq!(*version, 1, "the first picture is version one");
}

#[test]
fn a_media_source_refuses_what_it_cannot_read() {
    // A page must hear why a type or a payload was refused, on the buffer's
    // `error` for bytes and as a thrown error for the type, the way a browser
    // reports them. Neither may become a silent empty source.
    let (ctx, mut interp) = setup("<html><body><video id='v'></video></body></html>");
    run(
        &ctx,
        &mut interp,
        "\
var ms = new MediaSource();
var refused = '';
try { ms.addSourceBuffer('audio/mpeg'); } catch (e) { refused = e.message; }
if (refused.indexOf('video/mp4') < 0) { throw new Error('type: ' + refused); }
var sb = ms.addSourceBuffer('video/mp4');
sb.addEventListener('error', function () { document.title = 'error'; });
sb.appendBuffer(new Uint8Array([1, 2, 3, 4]));
if (!sb.error) { throw new Error('bad bytes were accepted'); }
if (sb.error.name !== 'NotSupportedError') { throw new Error('error name ' + sb.error.name); }
sb.error = null;
var typed = '';
try { sb.appendBuffer('not bytes'); } catch (e) { typed = e.message; }
if (typed.indexOf('needs an ArrayBuffer') < 0) { throw new Error('argument: ' + typed); }
",
    );
    assert_eq!(ctx.state.dom.borrow().title(), "error");
}

#[test]
fn a_source_that_is_not_a_video_reports_src_not_supported() {
    // A page that hands the element the wrong bytes must hear an error, not a
    // video that silently shows nothing.
    let (ctx, mut interp) = setup(
        "<html><body><video id='v' src='data:audio/wav;base64,UklGRiQAAABXQVZFZm10IBAAAAABAAEARKwAAIhYAQACABAAZGF0YQAAAAA='></video></body></html>",
    );
    run(
        &ctx,
        &mut interp,
        "\
var v = document.getElementById('v');
if (!v.error) { throw new Error('no error for a WAV in a <video>'); }
if (v.error.code !== 4) { throw new Error('error code ' + v.error.code); }
document.title = 'refused';
",
    );
    assert_eq!(ctx.state.dom.borrow().title(), "refused");
}
