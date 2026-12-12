//! `captureStream()`: the element's picture leaves as a media stream.
//!
//! The stream and track are the page's objects; a `MediaStreamTrackProcessor`
//! reads the track as WebCodecs frames. The track's frames are the element's own
//! picture at its playhead, so a wrong frame here is a page that records the
//! wrong thing.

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

fn page(tag: &str, kind: &str, bytes: &[u8]) -> String {
    format!(
        "<html><body><{tag} id='v' src='data:video/{kind};base64,{}'></{tag}><audio id='a'></audio></body></html>",
        base64(bytes)
    )
}

#[test]
fn a_video_element_captures_a_live_video_track() {
    // The object model a player wires first: one live video track with the
    // element's size, no audio track, and a stop that ends both the track and
    // the stream with the events a page listens for.
    let (ctx, mut interp) = setup(&page("video", "webm", RED_VP9_WEBM));
    run(
        &ctx,
        &mut interp,
        "\
var v = document.getElementById('v');
var stream = v.captureStream();
var tracks = stream.getVideoTracks();
if (tracks.length !== 1) { throw new Error('video tracks ' + tracks.length); }
if (stream.getAudioTracks().length !== 0) { throw new Error('audio track'); }
var track = tracks[0];
if (track.kind !== 'video') { throw new Error('kind ' + track.kind); }
if (track.label !== 'v') { throw new Error('label ' + track.label); }
if (track.readyState !== 'live') { throw new Error('state ' + track.readyState); }
var settings = track.getSettings();
if (settings.width !== 64 || settings.height !== 64) {
  throw new Error('settings ' + settings.width + 'x' + settings.height);
}
if (!stream.active) { throw new Error('the stream is not active'); }
if (stream.getTrackById(track.id) !== track) { throw new Error('getTrackById'); }
var seen = [];
track.onended = function () { seen.push('ended'); };
stream.addEventListener('inactive', function () { seen.push('inactive'); });
track.stop();
if (track.readyState !== 'ended') { throw new Error('state after stop ' + track.readyState); }
if (stream.active) { throw new Error('the stream is still active'); }
if (seen.join(',') !== 'ended,inactive') { throw new Error('events ' + seen.join(',')); }
if (typeof document.getElementById('a').captureStream !== 'undefined') {
  throw new Error('an audio element has a captureStream');
}
var second = v.captureStream();
var secondTrack = second.getVideoTracks()[0];
if (secondTrack.id === track.id) { throw new Error('the track was reused'); }
secondTrack.stop();
document.title = 'ok';
",
    );
    assert_eq!(ctx.state.dom.borrow().title(), "ok");
    // `stop()` releases the entries, not just the state: a long capture loop
    // must not keep a track, a stream or a listener alive per stop.
    assert_eq!(swiftforge_capture::live_tracks(), 0, "a stopped track is gone");
    assert_eq!(swiftforge_capture::live_streams(), 0, "a stopped stream is gone");
    assert_eq!(swiftforge_capture::live_listeners(), 0, "its listeners are gone");
}

#[cfg(target_os = "macos")]
#[test]
fn a_granted_screen_capture_answers_one_video_track() {
    // The page asks for the screen; the prompt is granted; the browser hands
    // over its screen source. The answer is one live video track whose reads
    // are the host's frames, not the engine's guess at a screen.
    use swiftforge_device as permissions;
    use swiftforge_device::{PermissionDecision, PermissionHost, PermissionKind, PermissionRequest};
    use swiftforge_webapi::DisplayCapture;

    struct GrantScreen;
    impl PermissionHost for GrantScreen {
        fn ask(&self, request: &PermissionRequest) -> Option<PermissionDecision> {
            match request.kind {
                PermissionKind::DisplayCapture => Some(PermissionDecision::allow()),
                _ => Some(PermissionDecision::deny("not screen capture")),
            }
        }
    }

    let (ctx, mut interp) = setup("<body></body>");
    ctx.set_page_url("https://screen.test/app".into());
    permissions::set_host(&ctx.state, Rc::new(GrantScreen));
    let mut rgba = vec![0u8; 64 * 64 * 4];
    for pixel in rgba.chunks_mut(4) {
        pixel.copy_from_slice(&[255, 0, 0, 255]);
    }
    ctx.set_display_capture(Some(DisplayCapture {
        source: Rc::new(move || Some((64, 64, rgba.clone(), 0.0))),
        width: 64,
        height: 64,
    }));

    run(
        &ctx,
        &mut interp,
        "\
navigator.mediaDevices.getDisplayMedia({ video: true }).then(function (stream) {
  var tracks = stream.getVideoTracks();
  if (tracks.length !== 1) { throw new Error('video tracks ' + tracks.length); }
  var track = tracks[0];
  if (track.kind !== 'video') { throw new Error('kind ' + track.kind); }
  if (track.readyState !== 'live') { throw new Error('state ' + track.readyState); }
  var settings = track.getSettings();
  if (settings.width !== 64 || settings.height !== 64) {
    throw new Error('settings ' + settings.width + 'x' + settings.height);
  }
  var processor = new MediaStreamTrackProcessor({ track: track });
  processor.readable.getReader().read().then(function (first) {
    if (first.done) { throw new Error('the reader was done at once'); }
    var frame = first.value;
    if (frame.codedWidth !== 64 || frame.codedHeight !== 64) {
      throw new Error('frame ' + frame.codedWidth + 'x' + frame.codedHeight);
    }
    var bytes = new Uint8Array(frame.allocationSize());
    frame.copyTo(bytes);
    var at = (32 * 64 + 32) * 4;
    if (!(bytes[at] > 200 && bytes[at + 1] < 70 && bytes[at + 2] < 70)) {
      throw new Error('centre pixel ' + bytes[at] + ',' + bytes[at + 1] + ',' + bytes[at + 2]);
    }
    frame.close();
    track.stop();
    document.title = 'ok';
  });
}, function (e) { throw new Error('rejected ' + e.name + ': ' + e.message); });
",
    );
    assert_eq!(ctx.state.dom.borrow().title(), "ok");
    let asked = permissions::asked(&ctx.state);
    assert_eq!(asked.len(), 1, "one prompt for one request");
    assert_eq!(asked[0].kind, PermissionKind::DisplayCapture);
}

#[cfg(target_os = "macos")]
#[test]
fn a_video_plays_a_captured_stream_through_src_object() {
    // The stream has a consumer: a second element takes it as `srcObject` and
    // paints the same picture. That is the loop a recording or a preview uses.
    let html = format!(
        "<html><body><video id='from' src='data:video/mp4;base64,{}'></video><video id='to'></video></body></html>",
        base64(RED_H264)
    );
    let (ctx, mut interp) = setup(&html);
    run(
        &ctx,
        &mut interp,
        "\
var from = document.getElementById('from');
from.currentTime = 0.3;
var to = document.getElementById('to');
to.srcObject = from.captureStream();
if (to.srcObject === null) { throw new Error('srcObject is empty'); }
if (to.videoWidth !== 64 || to.videoHeight !== 64) {
  throw new Error('size ' + to.videoWidth + 'x' + to.videoHeight);
}
if (to.duration !== Infinity) { throw new Error('duration ' + to.duration); }
if (to.readyState !== 4) { throw new Error('readyState ' + to.readyState); }
if (to.error) { throw new Error('error ' + to.error.message); }
",
    );
    let frames = ctx.video_snapshots();
    assert_eq!(frames.len(), 2, "both videos paint a picture");
    for (_, width, height, _, rgba) in &frames {
        assert_eq!((*width, *height), (64, 64));
        let at = ((32 * 64) + 32) * 4;
        assert!(
            rgba[at] > 200 && rgba[at + 1] < 70 && rgba[at + 2] < 70,
            "the centre pixel is red: {:?}",
            &rgba[at..at + 4]
        );
    }
}

#[cfg(target_os = "macos")]
#[test]
fn clearing_src_object_gives_the_src_back() {
    // `srcObject = null` must not leave the element on a dead stream: the `src`
    // attribute is the source again, and the file loads as it did before.
    let html = format!(
        "<html><body><video id='from' src='data:video/mp4;base64,{}'></video><video id='to' src='data:video/mp4;base64,{}'></video></body></html>",
        base64(RED_H264),
        base64(RED_H264)
    );
    let (ctx, mut interp) = setup(&html);
    run(
        &ctx,
        &mut interp,
        "\
var from = document.getElementById('from');
from.currentTime = 0.3;
var to = document.getElementById('to');
to.srcObject = from.captureStream();
if (to.duration !== Infinity) { throw new Error('duration with a stream ' + to.duration); }
to.srcObject = null;
if (to.srcObject !== null) { throw new Error('srcObject is still set'); }
if (to.currentSrc.indexOf('data:video/mp4') !== 0) {
  throw new Error('currentSrc ' + to.currentSrc.slice(0, 20));
}
if (Math.abs(to.duration - 1) > 0.01) { throw new Error('duration after null ' + to.duration); }
if (to.videoWidth !== 64 || to.videoHeight !== 64) {
  throw new Error('size ' + to.videoWidth + 'x' + to.videoHeight);
}
if (to.readyState !== 4) { throw new Error('readyState ' + to.readyState); }
if (to.error) { throw new Error('error ' + to.error.message); }
",
    );
    // The `src` really plays again: both elements paint the fixture's red frame.
    let frames = ctx.video_snapshots();
    assert_eq!(frames.len(), 2, "both videos paint a picture");
    for (_, width, height, _, rgba) in &frames {
        assert_eq!((*width, *height), (64, 64));
        let at = ((32 * 64) + 32) * 4;
        assert!(
            rgba[at] > 200 && rgba[at + 1] < 70 && rgba[at + 2] < 70,
            "the centre pixel is red: {:?}",
            &rgba[at..at + 4]
        );
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_captured_track_reads_the_elements_picture() {
    // The frames a reader gets are the element's decoded picture at its
    // playhead: 300 ms into the red fixture is a red 64x64 frame.
    let (ctx, mut interp) = setup(&page("video", "mp4", RED_H264));
    run(
        &ctx,
        &mut interp,
        "\
var v = document.getElementById('v');
v.currentTime = 0.3;
var track = v.captureStream().getVideoTracks()[0];
var processor = new MediaStreamTrackProcessor({ track: track });
var reader = processor.readable.getReader();
reader.read().then(function (first) {
  if (first.done) { throw new Error('the reader was done at once'); }
  var frame = first.value;
  if (frame.codedWidth !== 64 || frame.codedHeight !== 64) {
    throw new Error('frame ' + frame.codedWidth + 'x' + frame.codedHeight);
  }
  if (Math.abs(frame.timestamp - 300000) > 1) {
    throw new Error('timestamp ' + frame.timestamp);
  }
  var bytes = new Uint8Array(frame.allocationSize());
  frame.copyTo(bytes);
  var at = (32 * 64 + 32) * 4;
  if (!(bytes[at] > 200 && bytes[at + 1] < 70 && bytes[at + 2] < 70)) {
    throw new Error('centre pixel ' + bytes[at] + ',' + bytes[at + 1] + ',' + bytes[at + 2]);
  }
  frame.close();
  track.stop();
  reader.read().then(function (end) {
    if (!end.done) { throw new Error('a stopped track still reads frames'); }
    document.title = 'ok';
  });
});
",
    );
    assert_eq!(ctx.state.dom.borrow().title(), "ok");
}

/// A PCM `WAVE` file: mono, 16-bit, `rate` hertz, `frames` silent samples.
fn wav_bytes(rate: u32, frames: usize) -> Vec<u8> {
    let data_len = (frames * 2) as u32;
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend(std::iter::repeat(0u8).take((frames * 2) as usize));
    out
}

#[cfg(target_os = "macos")]
#[test]
fn a_wave_element_captures_an_audio_track() {
    // The element's own sound leaves with the stream: a PCM source gives the
    // stream one audio track at its own rate, beside the video track.
    let html = format!(
        "<html><body><video id='v' src='data:audio/wav;base64,{}'></video></body></html>",
        base64(&wav_bytes(8000, 800))
    );
    let (ctx, mut interp) = setup(&html);
    run(
        &ctx,
        &mut interp,
        "\
var v = document.getElementById('v');
var stream = v.captureStream();
var audio = stream.getAudioTracks();
if (audio.length !== 1) { throw new Error('audio tracks ' + audio.length); }
var track = audio[0];
if (track.kind !== 'audio') { throw new Error('kind ' + track.kind); }
if (track.label !== 'v') { throw new Error('label ' + track.label); }
if (track.readyState !== 'live') { throw new Error('state ' + track.readyState); }
var settings = track.getSettings();
if (settings.sampleRate !== 8000) { throw new Error('rate ' + settings.sampleRate); }
if (settings.channelCount !== 1) { throw new Error('channels ' + settings.channelCount); }
if (stream.getTracks().length !== 2) { throw new Error('tracks ' + stream.getTracks().length); }
if (stream.getVideoTracks().length !== 1) { throw new Error('video tracks'); }
if (!stream.active) { throw new Error('the stream is not active'); }
track.stop();
if (track.readyState !== 'ended') { throw new Error('state after stop ' + track.readyState); }
document.title = 'ok';
",
    );
    assert_eq!(ctx.state.dom.borrow().title(), "ok");
    assert_eq!(
        swiftforge_capture::live_tracks(),
        1,
        "the video track is still live"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_stream_element_is_painted_by_the_page_itself() {
    // A renderer that hands a file's picture to the shell's player paints none
    // of it (ADR 0066). A stream has no URL for that player to open, so the
    // page paints the element itself, from the stream's own picture (ADR 0077).
    let html = format!(
        "<html><body><video id='from' src='data:video/mp4;base64,{}'></video><video id='to'></video></body></html>",
        base64(RED_H264)
    );
    let (ctx, mut interp) = setup(&html);
    run(
        &ctx,
        &mut interp,
        "\
var from = document.getElementById('from');
from.currentTime = 0.3;
document.getElementById('to').srcObject = from.captureStream();
",
    );
    let painted = ctx.stream_video_snapshots();
    assert_eq!(painted.len(), 1, "only the stream element is the page's");
    let (_, width, height, _, rgba) = &painted[0];
    assert_eq!((*width, *height), (64, 64), "the stream's picture");
    let at = ((32 * 64) + 32) * 4;
    assert!(
        rgba[at] > 200 && rgba[at + 1] < 70 && rgba[at + 2] < 70,
        "the stream's centre pixel is red: {:?}",
        &rgba[at..at + 4]
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_captured_frame_draws_into_a_canvas() {
    // What a page that records or previews does with a captured frame: it
    // paints it. A `VideoFrame` is a `drawImage` source like an `<img>`, so the
    // canvas takes the frame's own pixels and nothing is decoded twice.
    let html = format!(
        "<html><body><video id='v' src='data:video/mp4;base64,{}'></video><canvas id='c' width='64' height='64'></canvas></body></html>",
        base64(RED_H264)
    );
    let (ctx, mut interp) = setup(&html);
    run(
        &ctx,
        &mut interp,
        "\
var v = document.getElementById('v');
v.currentTime = 0.3;
var g = document.getElementById('c').getContext('2d');
var track = v.captureStream().getVideoTracks()[0];
new MediaStreamTrackProcessor({ track: track }).readable.getReader().read()
  .then(function (first) {
    if (first.done) { throw new Error('the reader was done at once'); }
    var frame = first.value;
    g.drawImage(frame, 0, 0);
    var px = g.getImageData(0, 0, 1, 1).data;
    if (!(px[0] > 200 && px[1] < 70 && px[2] < 70)) {
      throw new Error('pixel ' + px[0] + ',' + px[1] + ',' + px[2]);
    }
    frame.close();
    track.stop();
    document.title = 'ok';
  });
",
    );
    assert_eq!(ctx.state.dom.borrow().title(), "ok");
}
