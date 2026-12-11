//! WebCodecs: a page decodes an encoded chunk to a frame it can read.
//!
//! The fixture is the same one-second red 64x64 H.264 file the media tests use.
//! The test gives the page the `avcC` record the container carries and the
//! encoded samples themselves, so nothing is decoded by a private hook: the
//! page's `VideoDecoder` is the decoder the element uses.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_html::parse;
use swiftforge_js::Interpreter;
use swiftforge_media_codec::mp4;
use swiftforge_webapi::{EventLoop, WebContext};

const RED_H264: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../fixtures/media/red-h264.mp4"
));

/// Bytes as the body of `new Uint8Array([...])`.
fn byte_array(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| b.to_string())
        .collect::<Vec<_>>()
        .join(",")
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

#[cfg(not(target_os = "macos"))]
#[test]
fn a_decoder_for_a_codec_this_machine_lacks_is_refused() {
    // No decoder means a refusal that names the codec, never a decoder that
    // accepts chunks and outputs nothing.
    let (ctx, mut interp) = setup("<html><body></body></html>");
    run(
        &ctx,
        &mut interp,
        "\
var refused = '';
var decoder = new VideoDecoder({ output: function () {}, error: function () {} });
try {
  decoder.configure({ codec: 'avc1.42E01E', codedWidth: 64, codedHeight: 64 });
} catch (e) { refused = e.message; }
if (refused.indexOf('H.264') < 0) { throw new Error('configure: ' + refused); }
if (decoder.state !== 'unconfigured') { throw new Error('state ' + decoder.state); }
document.title = 'refused';
",
    );
    assert_eq!(ctx.state.dom.borrow().title(), "refused");
}

#[cfg(target_os = "macos")]
#[test]
fn a_video_decoder_turns_a_chunk_into_a_frame_the_page_reads() {
    // The page's own path: configure from the codec string and the container's
    // record, decode the key frame, read its pixels through copyTo. A wrong
    // picture here is a page that paints the wrong thing, not a test detail.
    let track = mp4::video_track(RED_H264).expect("the fixture has a video track");
    let sample = track
        .sample_bytes(RED_H264, 0)
        .expect("the first sample");
    let (ctx, mut interp) = setup("<html><body></body></html>");
    let script = format!(
        "\
var frames = [];
var errors = [];
var decoder = new VideoDecoder({{
  output: function (frame) {{ frames.push(frame); }},
  error: function (e) {{ errors.push(e.message); }}
}});
decoder.configure({{
  codec: 'avc1.42E01E',
  description: new Uint8Array([{description}]),
  codedWidth: 64,
  codedHeight: 64
}});
if (decoder.state !== 'configured') {{ throw new Error('state ' + decoder.state); }}
if (decoder.decodeQueueSize !== 0) {{ throw new Error('queue ' + decoder.decodeQueueSize); }}
var chunk = new EncodedVideoChunk({{
  type: 'key',
  timestamp: 0,
  data: new Uint8Array([{sample}])
}});
if (chunk.byteLength !== {length}) {{ throw new Error('byteLength ' + chunk.byteLength); }}
decoder.decode(chunk);
if (errors.length !== 0) {{ throw new Error('decoder error: ' + errors[0]); }}
if (frames.length !== 1) {{ throw new Error('frames ' + frames.length); }}
var frame = frames[0];
if (frame.codedWidth !== 64 || frame.codedHeight !== 64) {{
  throw new Error('size ' + frame.codedWidth + 'x' + frame.codedHeight);
}}
if (frame.format !== 'RGBA') {{ throw new Error('format ' + frame.format); }}
if (frame.timestamp !== 0) {{ throw new Error('timestamp ' + frame.timestamp); }}
if (frame.allocationSize() !== 64 * 64 * 4) {{ throw new Error('allocation ' + frame.allocationSize()); }}
var bytes = new Uint8Array(frame.allocationSize());
frame.copyTo(bytes);
var at = (32 * 64 + 32) * 4;
if (!(bytes[at] > 200 && bytes[at + 1] < 70 && bytes[at + 2] < 70)) {{
  throw new Error('centre pixel ' + bytes[at] + ',' + bytes[at + 1] + ',' + bytes[at + 2]);
}}
frame.close();
decoder.close();
if (decoder.state !== 'closed') {{ throw new Error('state after close ' + decoder.state); }}
decoder.flush().then(function () {{ document.title = 'ok'; }});
",
        description = byte_array(&track.config),
        sample = byte_array(sample),
        length = sample.len()
    );
    run(&ctx, &mut interp, &script);
    assert_eq!(ctx.state.dom.borrow().title(), "ok");
}
