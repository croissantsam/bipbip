//! `MediaRecorder`: a stream's sound, recorded into a `Blob`.
//!
//! The engine has no encoder, so this slice records sound: the element's PCM,
//! written as one `audio/wav` blob. A video recording is refused by name, not
//! faked.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_html::parse;
use swiftforge_js::Interpreter;
use swiftforge_webapi::{EventLoop, WebContext};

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

#[test]
fn a_media_recorder_writes_the_streams_sound_as_one_wav_blob() {
    // The take is the element's own PCM: `stop()` hands over one blob whose
    // bytes start with a RIFF header and carry every sample the stream had.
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
var rec = new MediaRecorder(v.captureStream(), { mimeType: 'audio/wav' });
if (rec.state !== 'inactive') { throw new Error('state ' + rec.state); }
if (rec.mimeType !== 'audio/wav') { throw new Error('mimeType ' + rec.mimeType); }
var started = 0, stopped = 0, data = null;
rec.onstart = function () { started++; };
rec.onstop = function () { stopped++; };
rec.ondataavailable = function (e) { data = e.data; };
rec.start();
if (rec.state !== 'recording') { throw new Error('state after start ' + rec.state); }
if (started !== 1) { throw new Error('start events ' + started); }
rec.stop();
if (rec.state !== 'inactive') { throw new Error('state after stop ' + rec.state); }
if (stopped !== 1) { throw new Error('stop events ' + stopped); }
if (!data) { throw new Error('no data'); }
if (data.type !== 'audio/wav') { throw new Error('data type ' + data.type); }
if (data.size !== 44 + 1600) { throw new Error('data size ' + data.size); }
data.arrayBuffer().then(function (buffer) {
  var view = new Uint8Array(buffer);
  if (view[0] !== 82 || view[1] !== 73 || view[2] !== 70 || view[3] !== 70) {
    throw new Error('not a RIFF header: ' + view[0] + ',' + view[1]);
  }
  if (view[8] !== 87 || view[9] !== 65 || view[10] !== 86 || view[11] !== 69) {
    throw new Error('not WAVE');
  }
  document.title = 'ok';
});
",
    );
    assert_eq!(ctx.state.dom.borrow().title(), "ok");
}

#[test]
fn recording_video_is_refused_by_name() {
    // No encoder, so a video take cannot happen: the constructor says so
    // instead of handing over an empty file.
    let html = format!(
        "<html><body><video id='v' src='data:audio/wav;base64,{}'></video></body></html>",
        base64(&wav_bytes(8000, 80))
    );
    let (ctx, mut interp) = setup(&html);
    run(
        &ctx,
        &mut interp,
        "\
var message = 'none';
try {
  new MediaRecorder(document.getElementById('v').captureStream(), { mimeType: 'video/webm' });
} catch (e) {
  message = e.message;
}
document.title = message;
",
    );
    let title = ctx.state.dom.borrow().title();
    assert!(
        title.starts_with("NotSupportedError"),
        "a video take is refused by name: {title}"
    );
}
