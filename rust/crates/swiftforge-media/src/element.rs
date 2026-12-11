//! The element's state record, its transport and its frames.
//!
//! The crate doc says what is real and what is absent; this module is how it is
//! built. The record is keyed by `(document, node)` because a page's node handle
//! is not a Rust struct, and the same element must answer the same way through
//! every reference a page holds. Time is the document's virtual clock, so
//! `play()` starts the transport and a `timeupdate` fires every 250 ms of it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use swiftforge_dom::NodeId;
use swiftforge_js::{Function, Interpreter, Value};
use swiftforge_media_codec::avi::{self, Avi};
use swiftforge_media_codec::mp4::{self, Codec, VideoTrack};
use swiftforge_media_codec::wav;
use swiftforge_media_codec::webm;
use swiftforge_video_decode::{Decoder, Frame};

use crate::{host, HostRef, SharedDom};

/// How long one `timeupdate` lasts, in virtual milliseconds.
const TIMEUPDATE_MS: f64 = 250.0;

/// `MediaError` codes, as the spec numbers them.
const ERR_DECODE: u16 = 3;
const ERR_SRC_NOT_SUPPORTED: u16 = 4;

/// The decoded source of an element.
enum Source {
    /// No source yet, or a source that failed (`error` says which).
    None,
    /// An MJPEG AVI: its frames, in order.
    Video { avi: Avi, duration: f64 },
    /// PCM audio: how long it runs.
    Audio { duration: f64 },
    /// A coded video track (MP4, WebM or Matroska) the platform decoder takes.
    /// The file's bytes stay here because a sample is decoded when the playhead
    /// reaches it, not when the source loads.
    Coded {
        track: VideoTrack,
        /// `None` when the platform decoder would not start: the metadata is
        /// there, the picture is not (the shell's player draws it, ADR 0066).
        decoder: Option<Decoder>,
        data: Vec<u8>,
        /// The picture in hand: which sample it is, and the picture itself.
        frame: Option<(usize, Frame)>,
        /// The last sample the decoder has already seen, so playing forward
        /// decodes each sample once instead of from the key frame every time.
        decoded_upto: Option<usize>,
        /// Bumped every time a different picture is decoded, so the page's
        /// damage diff sees the new pixels.
        version: u64,
    },
}

/// One element's state.
struct Element {
    /// The `src` the source was loaded from, so a new attribute value reloads.
    loaded_src: String,
    source: Source,
    /// Seconds at which the transport was anchored, and the clock then.
    position: f64,
    anchor_ms: f64,
    paused: bool,
    ended: bool,
    looped: bool,
    autoplay: bool,
    volume: f64,
    muted: bool,
    error: Option<(u16, String)>,
    /// Whether the source was fetched once already (a second attempt would
    /// repeat the same failure on every read).
    tried: bool,
    /// The MediaSource generation the source was read at, when `src` is an
    /// object URL: a later append bumps it, and the element reloads (MSE).
    source_generation: Option<u64>,
    /// `requestVideoFrameCallback` callbacks waiting for a picture: the handle
    /// the page gets back, the callback, and the element it is called on.
    frame_callbacks: Vec<FrameCallback>,
    /// The handle the next request gets. A handle is never reused, as the spec
    /// says, so a cancelled one stays dead.
    next_frame_callback: u64,
    /// Whether the page asked for picture-in-picture and the shell has not
    /// answered yet: the shell reads it and shows the window (ADR 0068).
    picture_in_picture: bool,
    /// Pictures presented so far, the `presentedFrames` the metadata names.
    presented: u64,
    /// The version of the last picture presented, so a repaint of the same
    /// picture fires no callback.
    presented_version: u64,
}

/// One `requestVideoFrameCallback` request.
struct FrameCallback {
    handle: u64,
    callback: Value,
    /// The element the callback runs on: `this` in the callback.
    this: Value,
}

impl Element {
    fn new() -> Self {
        Element {
            loaded_src: String::new(),
            source: Source::None,
            position: 0.0,
            anchor_ms: 0.0,
            paused: true,
            ended: false,
            looped: false,
            autoplay: false,
            volume: 1.0,
            muted: false,
            error: None,
            tried: false,
            source_generation: None,
            frame_callbacks: Vec::new(),
            next_frame_callback: 1,
            picture_in_picture: false,
            presented: 0,
            presented_version: 0,
        }
    }

    fn duration(&self) -> f64 {
        match &self.source {
            Source::Video { duration, .. } => *duration,
            Source::Audio { duration, .. } => *duration,
            Source::Coded { track, .. } => track.duration,
            Source::None => 0.0,
        }
    }

    /// The playhead, from the clock when playing. A playhead at the end stops
    /// the transport (or wraps, for `loop`), the way a browser's does.
    fn current_time(&mut self, now_ms: f64) -> f64 {
        let duration = self.duration();
        if self.paused || duration <= 0.0 {
            return self.position.min(duration.max(0.0));
        }
        let mut t = self.position + (now_ms - self.anchor_ms).max(0.0) / 1000.0;
        if t >= duration {
            if self.looped {
                t %= duration;
                self.position = t;
                self.anchor_ms = now_ms;
            } else {
                t = duration;
                self.position = duration;
                self.paused = true;
                self.ended = true;
            }
        }
        t
    }

    /// `HAVE_NOTHING` until a source loads, then `HAVE_ENOUGH_DATA`. A failed
    /// source stays at 0: it has no data, only an `error`. A video whose decoder
    /// could not start has its container's metadata and no picture, which is
    /// `HAVE_METADATA` (ADR 0066: the shell plays that one).
    fn ready_state(&self) -> f64 {
        match &self.source {
            Source::None => 0.0,
            Source::Coded { decoder: None, .. } => 1.0,
            _ => 4.0,
        }
    }
}

/// The codec a `codecs=` parameter names, when this engine knows it.
fn codec_of(token: &str) -> Option<Codec> {
    let token = token.trim().trim_matches('"').to_ascii_lowercase();
    if token.starts_with("avc1") || token.starts_with("avc3") {
        Some(Codec::H264)
    } else if token.starts_with("hvc1") || token.starts_with("hev1") {
        Some(Codec::Hevc)
    } else if token == "vp8" || token.starts_with("vp08") {
        Some(Codec::Vp8)
    } else if token.starts_with("vp09") || token.starts_with("vp9") {
        Some(Codec::Vp9)
    } else if token.starts_with("av01") {
        Some(Codec::Av1)
    } else {
        None
    }
}

/// Which source a `canPlayType` answer reports for `kind` (`video`/`audio`).
///
/// "probably" means the container and the codec are both real on this machine:
/// the answer asks the decoder, so a build without one answers "" instead of
/// promising a picture it cannot show.
fn can_play(tag: &str, kind: &str) -> &'static str {
    let mut parts = kind.split(';');
    let mime = parts.next().unwrap_or("").trim().to_ascii_lowercase();
    let codecs = parts
        .find_map(|p| p.trim().strip_prefix("codecs="));
    match (tag, mime.as_str()) {
        ("video", "video/x-msvideo") | ("video", "video/avi") => "probably",
        ("audio", "audio/wav") | ("audio", "audio/x-wav") | ("audio", "audio/wave") => "probably",
        // An MP4 this engine can demux: a codec parameter it cannot decode is a
        // "", and a bare `video/mp4` is a "maybe" because the codec is unknown
        // until the file arrives.
        ("video", "video/mp4") => match codecs {
            Some(list) => {
                let supported = list
                    .split(',')
                    .filter_map(codec_of)
                    .any(swiftforge_video_decode::is_supported);
                if supported {
                    "probably"
                } else {
                    ""
                }
            }
            None => "maybe",
        },
        // The demuxer reads WebM and Matroska, so the container is real. The
        // engine decodes H.264, HEVC and AV1 from it; VP8 and VP9 carry no
        // configuration record, so the engine's own decoder cannot start and
        // the answer stays "maybe" (the shell's platform player may show it).
        ("video", "video/webm") | ("video", "video/x-matroska") | ("video", "video/mkv") => {
            match codecs {
                Some(list) => {
                    let named: Vec<Codec> = list.split(',').filter_map(codec_of).collect();
                    let tokens = list.split(',').filter(|t| !t.trim().is_empty()).count();
                    if named.is_empty() || named.len() != tokens {
                        ""
                    } else if named.iter().all(|c| {
                        matches!(c, Codec::H264 | Codec::Hevc | Codec::Av1)
                            && swiftforge_video_decode::is_supported(*c)
                    }) {
                        "probably"
                    } else {
                        "maybe"
                    }
                }
                None => "maybe",
            }
        }
        _ => "",
    }
}

thread_local! {
    /// Element state, keyed by (document, node). A thread, not a global: the
    /// engine is thread-confined (ADR 0041), and a document's elements live as
    /// long as the document does.
    static ELEMENTS: RefCell<HashMap<(usize, usize), Rc<RefCell<Element>>>> =
        RefCell::new(HashMap::new());
}

fn element_for(dom: &SharedDom, node: NodeId) -> Rc<RefCell<Element>> {
    // The document's address, not its doc key: two documents of one page share
    // the key space but not the elements.
    let k = (Rc::as_ptr(dom) as usize, node.0 as usize);
    ELEMENTS.with(|e| {
        e.borrow_mut()
            .entry(k)
            .or_insert_with(|| Rc::new(RefCell::new(Element::new())))
            .clone()
    })
}

/// The media element's tag, when `node` is one.
fn media_tag(tag: Option<&str>) -> Option<&'static str> {
    match tag {
        Some("video") => Some("video"),
        Some("audio") => Some("audio"),
        _ => None,
    }
}

/// Standard base64 with optional padding, and percent escapes: the two ways a
/// `data:` URL carries bytes without a network.
fn data_url_bytes(src: &str) -> Option<Vec<u8>> {
    let rest = src.strip_prefix("data:")?;
    let (meta, payload) = rest.split_once(',')?;
    if !meta.contains(";base64") {
        return Some(percent_decode(payload));
    }
    let mut out = Vec::with_capacity(payload.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0u32;
    for c in payload.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' | b' ' => continue,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

fn percent_decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' && at + 2 < bytes.len() {
            let hex = |b: u8| (b as char).to_digit(16);
            if let (Some(h), Some(l)) = (hex(bytes[at + 1]), hex(bytes[at + 2])) {
                out.push((h * 16 + l) as u8);
                at += 3;
                continue;
            }
        }
        out.push(bytes[at]);
        at += 1;
    }
    out
}

/// Fetch the bytes `src` names: a `data:` URL decoded here, or the host's own
/// fetch, which resolves the URL against the document and applies its policy.
fn fetch_bytes(host: &HostRef, src: &str) -> Result<Vec<u8>, String> {
    if src.starts_with("data:") {
        return data_url_bytes(src).ok_or_else(|| "the data: URL is not decodable".to_string());
    }
    host.fetch(src)
}

/// Read the element's `src` attribute and load it, once.
fn ensure_loaded(dom: &SharedDom, node: NodeId) {
    let Some(host) = host() else {
        return;
    };
    if media_tag(dom.borrow().node(node).tag()).is_none() {
        return;
    }
    let el = element_for(dom, node);
    let src = {
        let d = dom.borrow();
        d.node(node)
            .attributes()
            .get("src")
            .map(|s| s.to_string())
            .unwrap_or_default()
    };
    // A MediaSource's object URL carries bytes the page appends later, so its
    // generation, not the URL text, says whether the element is up to date.
    // This check copies nothing: the file is only read when the element really
    // reloads, not on every property read.
    let appended = crate::media_source::state_of(&src);
    let needs_load = {
        let e = el.borrow();
        match appended {
            Some((generation, _)) => e.source_generation != Some(generation),
            None => !e.tried || (e.loaded_src != src && !src.is_empty()),
        }
    };
    if !needs_load {
        return;
    }
    {
        let mut e = el.borrow_mut();
        let first_load = !e.tried;
        e.tried = true;
        e.loaded_src = src.clone();
        e.source_generation = appended.map(|(generation, _)| generation);
        e.source = Source::None;
        e.error = None;
        e.position = 0.0;
        e.paused = true;
        e.ended = false;
        // The `muted` content attribute is the element's initial mute: it turns
        // silence on, and never off. A script that wrote `video.muted = true`
        // before the source loaded already answered, and reloading the source
        // must not undo it (the shell's player follows the element, ADR 0066).
        if first_load {
            e.muted = e.muted || dom.borrow().node(node).attributes().get("muted").is_some();
        }
    }
    if src.is_empty() {
        return;
    }
    let now = host.now_ms();
    let bytes = match appended {
        // The page has not appended anything yet: no source, no error, and the
        // generation already matches, so the first append loads it.
        Some((_, 0)) => return,
        Some(_) => match crate::media_source::bytes_for(&src) {
            Some(bytes) => bytes,
            None => return,
        },
        None if src.starts_with("blob:") => {
            let mut e = el.borrow_mut();
            e.error = Some((
                ERR_SRC_NOT_SUPPORTED,
                "the object URL names no MediaSource this page created".to_string(),
            ));
            return;
        }
        None => match fetch_bytes(&host, &src) {
            Ok(bytes) => bytes,
            Err(why) => {
                let mut e = el.borrow_mut();
                e.error = Some((ERR_DECODE, why));
                return;
            }
        },
    };
    let loaded = if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE") {
        wav::decode(&bytes)
            .map(|w| Source::Audio {
                duration: w.duration(),
            })
            .ok_or_else(|| "the WAVE payload is not PCM".to_string())
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"AVI ") {
        avi::decode(&bytes)
            .map(|a| {
                let duration = a.frame_ms * a.frame_count as f64 / 1000.0;
                Source::Video { avi: a, duration }
            })
            .ok_or_else(|| "the AVI is not an MJPEG stream this engine decodes".to_string())
    } else if mp4::is_mp4(&bytes) {
        load_mp4(bytes)
    } else if webm::is_webm(&bytes) {
        load_webm(bytes)
    } else {
        Err("the source is not a container this engine decodes".to_string())
    };
    {
        let mut e = el.borrow_mut();
        e.anchor_ms = now;
        match loaded {
            Ok(source) => {
                e.source = source;
                e.error = None;
            }
            Err(why) => {
                e.source = Source::None;
                e.error = Some((ERR_SRC_NOT_SUPPORTED, why));
            }
        }
    }
    // `loadstart` then `loadedmetadata`, in separate tasks as a browser runs
    // them: a handler that reads `duration` in `loadedmetadata` sees the value.
    queue_event(dom, node, "loadstart", 0.0);
    queue_event(dom, node, "loadedmetadata", 0.0);
}

/// Load the video track of an MP4. The bytes stay with the element: a sample is
/// decoded when the playhead reaches it.
fn load_mp4(bytes: Vec<u8>) -> Result<Source, String> {
    let track = mp4::video_track(&bytes)
        .ok_or_else(|| "the MP4 carries no video track this engine reads".to_string())?;
    if !swiftforge_video_decode::is_supported(track.codec) {
        return Err(format!(
            "{} video is not decodable on this machine",
            track.codec.name()
        ));
    }
    // The decoder is only for the picture. A confined renderer cannot start the
    // codec service, and the shell's player draws that picture instead (ADR
    // 0066), so a decoder that refuses leaves the metadata and no error.
    let decoder = Decoder::new(&track).ok();
    Ok(Source::Coded {
        track,
        decoder,
        data: bytes,
        frame: None,
        decoded_upto: None,
        version: 0,
    })
}

/// Load the video track of a WebM or Matroska file.
///
/// The container is read for every track this crate names. The picture needs a
/// decoder and the configuration record it takes: H.264 and HEVC carry theirs
/// in `CodecPrivate` (the same `avcC`/`hvcC` an MP4 has), AV1 its `av1C`. VP8
/// and VP9 carry none, so the decoder stays absent while the metadata, the
/// duration and the samples are real; the shell's platform player shows the
/// picture (ADR 0066).
fn load_webm(bytes: Vec<u8>) -> Result<Source, String> {
    let track = webm::video_track(&bytes)
        .ok_or_else(|| "the file has no WebM/Matroska video track this engine reads".to_string())?;
    if !swiftforge_video_decode::is_supported(track.codec)
        && !matches!(track.codec, Codec::Vp8 | Codec::Vp9)
    {
        return Err(format!(
            "{} video is not decodable on this machine",
            track.codec.name()
        ));
    }
    let decoder = if track.config.is_empty() {
        None
    } else {
        Decoder::new(&track).ok()
    };
    Ok(Source::Coded {
        track,
        decoder,
        data: bytes,
        frame: None,
        decoded_upto: None,
        version: 0,
    })
}

/// The picture the element shows at `seconds`, decoding what is missing.
///
/// Playing forward decodes only the samples between the picture in hand and the
/// target. A seek backwards resets the decoder, because the pictures in hand
/// refer to frames it no longer has.
fn picture_at(el: &Rc<RefCell<Element>>, seconds: f64) -> Option<(u64, u32, u32, Vec<u8>)> {
    let mut e = el.borrow_mut();
    let Source::Coded {
        track,
        decoder,
        data,
        frame,
        decoded_upto,
        version,
    } = &mut e.source
    else {
        return None;
    };
    // No decoder, no picture: the container was read, the frames were not.
    let decoder = decoder.as_mut()?;
    let target = track.sample_at(seconds)?;
    if let Some((index, have)) = frame.as_ref() {
        if *index == target {
            return Some((*version, have.width, have.height, have.rgba.clone()));
        }
    }
    // Continue from the picture in hand, or restart at the key frame before the
    // target: a picture refers to the ones decoded before it.
    let from = match decoded_upto {
        Some(seen) if *seen < target && frame.is_some() => *seen + 1,
        _ => {
            decoder.reset();
            *decoded_upto = None;
            track.key_before(target)?
        }
    };
    let mut decoded = frame.as_ref().map(|(_, picture)| picture.clone());
    for i in from..=target {
        let bytes = track.sample_bytes(data, i)?;
        match decoder.decode(bytes) {
            Ok(Some(picture)) => decoded = Some(picture),
            Ok(None) => {}
            Err(_) => break,
        }
        *decoded_upto = Some(i);
    }
    let picture = decoded?;
    *version += 1;
    let answer = (*version, picture.width, picture.height, picture.rgba.clone());
    *frame = Some((target, picture));
    Some(answer)
}

/// Schedule one media event on `node`, `delay_ms` of virtual time from now.
fn queue_event(dom: &SharedDom, node: NodeId, kind: &'static str, delay_ms: f64) {
    let Some(host) = host() else {
        return;
    };
    let document = dom.clone();
    let dispatch = host.clone();
    let callback = Value::Function(Rc::new(Function::Native(Box::new(
        move |interp: &mut Interpreter, _this, _args| {
            dispatch.dispatch_event(interp, &document, node, kind);
            Ok(Value::Undefined)
        },
    ))));
    host.schedule_task(delay_ms, callback);
}

/// Start the `play`/`timeupdate`/`ended` chain. The ticker re-arms itself while
/// the element plays, so a paused element stops costing timers.
fn start_transport(dom: &SharedDom, node: NodeId) {
    let Some(host) = host() else {
        return;
    };
    let document = dom.clone();
    let st = host.clone();
    let callback = Value::Function(Rc::new(Function::Native(Box::new(
        move |interp: &mut Interpreter, _this, _args| {
            let el = element_for(&document, node);
            let now = st.now_ms();
            let (playing, finished) = {
                let mut e = el.borrow_mut();
                if e.paused {
                    (false, false)
                } else {
                    let before = e.current_time(now);
                    let duration = e.duration();
                    let finished = duration > 0.0 && before >= duration && !e.looped;
                    (true, finished)
                }
            };
            if !playing {
                return Ok(Value::Undefined);
            }
            st.dispatch_event(interp, &document, node, "timeupdate");
            if finished {
                // A nested callback that moves `document` would take it out of
                // this `Fn` closure, which the timer re-arms on every tick.
                let document = document.clone();
                let dispatch = st.clone();
                let ended = Value::Function(Rc::new(Function::Native(Box::new(
                    move |interp: &mut Interpreter, _this, _args| {
                        dispatch.dispatch_event(interp, &document, node, "ended");
                        Ok(Value::Undefined)
                    },
                ))));
                st.schedule_task(0.0, ended);
                return Ok(Value::Undefined);
            }
            // Re-arm the ticker from the callback itself: one timer, not one
            // per play() call. Both handles are cloned for the same reason as
            // above: this closure runs more than once.
            let st_after = st.clone();
            let document = document.clone();
            let st = st.clone();
            let again = Value::Function(Rc::new(Function::Native(Box::new(
                move |interp: &mut Interpreter, _this, _args| {
                    let el = element_for(&document, node);
                    if el.borrow().paused {
                        return Ok(Value::Undefined);
                    }
                    let now = st.now_ms();
                    let finished = {
                        let mut e = el.borrow_mut();
                        let t = e.current_time(now);
                        let duration = e.duration();
                        duration > 0.0 && t >= duration && !e.looped
                    };
                    st.dispatch_event(interp, &document, node, "timeupdate");
                    if finished {
                        let document = document.clone();
                        let dispatch = st.clone();
                        let ended = Value::Function(Rc::new(Function::Native(Box::new(
                            move |interp: &mut Interpreter, _this, _args| {
                                dispatch.dispatch_event(interp, &document, node, "ended");
                                Ok(Value::Undefined)
                            },
                        ))));
                        st.schedule_task(0.0, ended);
                    }
                    Ok(Value::Undefined)
                },
            ))));
            st_after.schedule_task(TIMEUPDATE_MS, again);
            Ok(Value::Undefined)
        },
    ))));
    host.schedule_task(TIMEUPDATE_MS, callback);
}

/// Whether `key` is a name only a media element answers, so the DOM handle can
/// ask without touching the document on every property read.
///
/// `videoWidth`/`videoHeight` come from the container's header, and a video that
/// decodes shows its picture through [`frame_at`].
pub fn is_media_key(key: &str) -> bool {
    matches!(
        key,
        "src"
            | "currentSrc"
            | "duration"
            | "currentTime"
            | "paused"
            | "ended"
            | "volume"
            | "muted"
            | "loop"
            | "autoplay"
            | "readyState"
            | "networkState"
            | "error"
            | "videoWidth"
            | "videoHeight"
            | "play"
            | "pause"
            | "load"
            | "canPlayType"
            | "requestVideoFrameCallback"
            | "cancelVideoFrameCallback"
            | "requestPictureInPicture"
            | "disablePictureInPicture"
    )
}

/// The method a media element answers as a value, so `video.play()` gets the
/// interpreter (`play` returns a promise). `None` for any other node or name.
pub fn method_fn(dom: &SharedDom, node: NodeId, key: &str) -> Option<Value> {
    if !matches!(
        key,
        "play"
            | "pause"
            | "load"
            | "canPlayType"
            | "requestVideoFrameCallback"
            | "cancelVideoFrameCallback"
            | "requestPictureInPicture"
    ) {
        return None;
    }
    media_tag(dom.borrow().node(node).tag())?;
    let dom_for = dom.clone();
    let name = key.to_string();
    Some(Value::Function(Rc::new(Function::Native(Box::new(
        move |interp: &mut Interpreter, this, args| {
            if name == "requestVideoFrameCallback" || name == "cancelVideoFrameCallback" {
                return Ok(frame_callback(&dom_for, node, &name, &args, this));
            }
            match method(&dom_for, node, &name, &args, Some(interp)) {
                Some(result) => result,
                None => Ok(Value::Undefined),
            }
        },
    )))))
}

/// `requestVideoFrameCallback(callback)` keeps the callback until a picture is
/// presented and answers the handle that cancels it; `cancelVideoFrameCallback`
/// drops it. A handle the page never got cancels nothing.
fn frame_callback(
    dom: &SharedDom,
    node: NodeId,
    name: &str,
    args: &[Value],
    this: Value,
) -> Value {
    let el = element_for(dom, node);
    let mut e = el.borrow_mut();
    if name == "cancelVideoFrameCallback" {
        let handle = args.first().map(|v| v.to_number()).unwrap_or(-1.0);
        e.frame_callbacks
            .retain(|pending| pending.handle as f64 != handle);
        return Value::Undefined;
    }
    let Some(callback) = args.first().cloned() else {
        return Value::Number(0.0);
    };
    if !matches!(callback, Value::Function(_)) {
        return Value::Number(0.0);
    }
    let handle = e.next_frame_callback;
    e.next_frame_callback += 1;
    e.frame_callbacks.push(FrameCallback {
        handle,
        callback,
        this,
    });
    Value::Number(handle as f64)
}

/// Tell the element's pending callbacks that a new picture is on screen, with
/// the metadata the spec names. Each request runs once: the list empties.
fn present_frame(
    dom: &SharedDom,
    node: NodeId,
    frame: &VideoFrame,
    media_time: f64,
    now_ms: f64,
) {
    let Some(host) = host() else {
        return;
    };
    let el = element_for(dom, node);
    let (presented, pending) = {
        let mut e = el.borrow_mut();
        if e.presented_version == frame.version {
            return;
        }
        e.presented_version = frame.version;
        e.presented += 1;
        (e.presented, std::mem::take(&mut e.frame_callbacks))
    };
    if pending.is_empty() {
        return;
    }
    let metadata = frame_metadata(now_ms, media_time, frame.width, frame.height, presented);
    for request in pending {
        let callback = request.callback.clone();
        let this = request.this.clone();
        let meta = metadata.clone();
        let task = Value::Function(Rc::new(Function::Native(Box::new(
            move |interp: &mut Interpreter, _this, _args| {
                let _ = interp.invoke(
                    this.clone(),
                    callback.clone(),
                    vec![Value::Number(now_ms), meta.clone()],
                );
                Ok(Value::Undefined)
            },
        ))));
        host.schedule_task(0.0, task);
    }
}

/// A `NotSupportedError` as the promise rejection a page sees.
fn not_supported() -> Value {
    let object = Value::object();
    {
        let mut o = object.as_object().borrow_mut();
        o.class = "DOMException".to_string();
        o.set("name", Value::string("NotSupportedError"));
        o.set(
            "message",
            Value::string("picture-in-picture needs a video element that allows it".to_string()),
        );
    }
    object
}

/// One element at a time: every other element of this document leaves
/// picture-in-picture, with the event a page listens for.
fn clear_picture_in_picture(dom: &SharedDom, keep: NodeId) {
    let key = Rc::as_ptr(dom) as usize;
    let others = ELEMENTS.with(|e| {
        e.borrow()
            .iter()
            .filter(|((doc, node), el)| {
                *doc == key && *node != keep.0 as usize && el.borrow().picture_in_picture
            })
            .map(|((_, node), _)| NodeId(*node as u32))
            .collect::<Vec<_>>()
    });
    for other in others {
        element_for(dom, other).borrow_mut().picture_in_picture = false;
        queue_event(dom, other, "leavepictureinpicture", 0.0);
    }
}

/// `VideoFrameCallbackMetadata`, the second argument of the callback.
fn frame_metadata(
    now_ms: f64,
    media_time: f64,
    width: u32,
    height: u32,
    presented: u64,
) -> Value {
    let object = Value::object();
    {
        let mut o = object.as_object().borrow_mut();
        o.class = "VideoFrameCallbackMetadata".to_string();
        o.set("presentationTime", Value::Number(now_ms));
        o.set("expectedDisplayTime", Value::Number(now_ms));
        o.set("width", Value::Number(f64::from(width)));
        o.set("height", Value::Number(f64::from(height)));
        o.set("mediaTime", Value::Number(media_time));
        o.set("presentedFrames", Value::Number(presented as f64));
        o.set("processingDuration", Value::Number(0.0));
    }
    object
}

/// The element state for a node, from the document handle the caller holds.
pub fn element_property(
    dom: &SharedDom,
    node: NodeId,
    key: &str,
) -> Option<Value> {
    media_tag(dom.borrow().node(node).tag())?;
    let el = element_for(dom, node);
    let now = host().map(|h| h.now_ms()).unwrap_or(0.0);
    match key {
        "src" => Some(Value::string(
            dom.borrow()
                .node(node)
                .attributes()
                .get("src")
                .map(|s| s.to_string())
                .unwrap_or_default(),
        )),
        "currentSrc" => {
            ensure_loaded(dom, node);
            Some(Value::string(el.borrow().loaded_src.clone()))
        }
        "duration" => {
            ensure_loaded(dom, node);
            let duration = el.borrow().duration();
            Some(Value::Number(if duration > 0.0 { duration } else { f64::NAN }))
        }
        "currentTime" => {
            ensure_loaded(dom, node);
            let t = el.borrow_mut().current_time(now);
            Some(Value::Number(t))
        }
        "paused" => {
            ensure_loaded(dom, node);
            let paused = el.borrow_mut().paused;
            Some(Value::Bool(paused))
        }
        "ended" => Some(Value::Bool(el.borrow().ended)),
        "volume" => Some(Value::Number(el.borrow().volume)),
        // Not a page surface: the name is not in `is_media_key`, and the shell's
        // snapshot reads it. The page's own surface is
        // `document.pictureInPictureElement`.
        "pictureInPicture" => Some(Value::Bool(el.borrow().picture_in_picture)),
        "disablePictureInPicture" => Some(Value::Bool(
            dom.borrow()
                .node(node)
                .attributes()
                .get("disablepictureinpicture")
                .is_some(),
        )),
        "muted" => Some(Value::Bool(el.borrow().muted)),
        "loop" => Some(Value::Bool(el.borrow().looped)),
        "autoplay" => Some(Value::Bool(el.borrow().autoplay)),
        "readyState" => Some(Value::Number(el.borrow().ready_state())),
        "networkState" => Some(Value::Number(if el.borrow().tried { 1.0 } else { 0.0 })),
        "error" => {
            ensure_loaded(dom, node);
            let error = el.borrow().error.clone();
            Some(match error {
                Some((code, message)) => error_object(code, &message),
                None => Value::Null,
            })
        }
        "videoWidth" => {
            ensure_loaded(dom, node);
            Some(Value::Number(f64::from(decode_size(&el).0)))
        }
        "videoHeight" => {
            ensure_loaded(dom, node);
            Some(Value::Number(f64::from(decode_size(&el).1)))
        }
        _ => None,
    }
}

fn error_object(code: u16, message: &str) -> Value {
    let object = Value::object();
    {
        let mut o = object.as_object().borrow_mut();
        o.class = "MediaError".to_string();
        o.set("code", Value::Number(f64::from(code)));
        o.set("message", Value::string(message.to_string()));
        if code == ERR_DECODE {
            o.set("MEDIA_ERR_DECODE", Value::Number(3.0));
        }
    }
    object
}

/// A media property write. `Some(true)` means the write was media's.
pub fn set_property(
    dom: &SharedDom,
    node: NodeId,
    key: &str,
    value: &Value,
) -> Option<bool> {
    media_tag(dom.borrow().node(node).tag())?;
    let el = element_for(dom, node);
    let number = value.to_number();
    match key {
        "currentTime" => {
            ensure_loaded(dom, node);
            let duration = el.borrow().duration();
            let now = host().map(|h| h.now_ms()).unwrap_or(0.0);
            let mut e = el.borrow_mut();
            e.position = if duration > 0.0 {
                number.max(0.0).min(duration)
            } else {
                number.max(0.0)
            };
            // A playing element keeps playing from the new position: the clock
            // anchor moves with it, or the playhead would jump by the time
            // since the last anchor (a page's seek, or the shell's report).
            if !e.paused {
                e.anchor_ms = now;
            }
            e.ended = false;
            Some(true)
        }
        "volume" => {
            el.borrow_mut().volume = number.clamp(0.0, 1.0);
            Some(true)
        }
        "muted" => {
            el.borrow_mut().muted = value.is_truthy();
            Some(true)
        }
        "loop" => {
            el.borrow_mut().looped = value.is_truthy();
            Some(true)
        }
        "autoplay" => {
            el.borrow_mut().autoplay = value.is_truthy();
            Some(true)
        }
        "src" => {
            let src = value.to_string();
            // `src` is a reflected attribute: the tree carries it, and the next
            // read of `duration` or `play()` loads it.
            {
                let mut d = dom.borrow_mut();
                d.node_mut(node).attributes_mut().set("src".into(), src);
            }
            {
                let mut e = el.borrow_mut();
                e.tried = false;
                e.loaded_src.clear();
            }
            queue_event(dom, node, "loadstart", 0.0);
            Some(true)
        }
        _ => None,
    }
}

/// The shell's transport, on an element it reached through the FFI: `play`,
/// `pause`, or `seek` to `value` seconds. `Some(true)` means the node is a
/// media element and the command ran.
///
/// It goes through the same method and property writes a script uses, so the
/// element's events still fire and its state is the one the page sees.
pub fn transport(dom: &SharedDom, node: NodeId, command: &str, value: f64) -> Option<bool> {
    if media_tag(dom.borrow().node(node).tag()).is_none() {
        return None;
    }
    match command {
        "play" => Some(method(dom, node, "play", &[], None).is_some()),
        "pause" => Some(method(dom, node, "pause", &[], None).is_some()),
        "seek" => Some(
            set_property(dom, node, "currentTime", &Value::Number(value)) == Some(true),
        ),
        // The shell's window closed, or the page left: the element leaves too,
        // and fires the event a player listens for.
        "pip-exit" => {
            let was = {
                // The `Rc` is bound first: a temporary would be dropped while
                // its `RefMut` is still alive.
                let element = element_for(dom, node);
                let mut e = element.borrow_mut();
                let was = e.picture_in_picture;
                e.picture_in_picture = false;
                was
            };
            if was {
                queue_event(dom, node, "leavepictureinpicture", 0.0);
            }
            Some(true)
        }
        _ => None,
    }
}

/// A media method. `Some(result)` means the method was media's.
pub fn method(
    dom: &SharedDom,
    node: NodeId,
    name: &str,
    args: &[Value],
    interp: Option<&mut Interpreter>,
) -> Option<swiftforge_js::Result<Value>> {
    let tag = media_tag(dom.borrow().node(node).tag())?;
    let el = element_for(dom, node);
    let now = host().map(|h| h.now_ms()).unwrap_or(0.0);
    match name {
        "play" => {
            ensure_loaded(dom, node);
            enum Outcome {
                Ready,
                Failed(u16, String),
            }
            let outcome = {
                let mut e = el.borrow_mut();
                match &e.error {
                    Some((code, why)) => Outcome::Failed(*code, why.clone()),
                    None => {
                        e.paused = false;
                        e.ended = false;
                        e.anchor_ms = now;
                        Outcome::Ready
                    }
                }
            };
            match outcome {
                Outcome::Ready => {
                    start_transport(dom, node);
                    queue_event(dom, node, "play", 0.0);
                    Some(match interp {
                        Some(it) => {
                            let promise = it.new_promise();
                            let _ = it.resolve_promise(promise.clone(), Value::Undefined);
                            Ok(Value::Promise(promise))
                        }
                        None => Ok(Value::Undefined),
                    })
                }
                Outcome::Failed(code, why) => Some(match interp {
                    Some(it) => {
                        let promise = it.new_promise();
                        let _ = it.reject_promise(promise.clone(), error_object(code, &why));
                        Ok(Value::Promise(promise))
                    }
                    None => Ok(Value::Undefined),
                }),
            }
        }
        "pause" => {
            {
                let mut e = el.borrow_mut();
                if !e.paused {
                    e.position = e.current_time(now);
                    e.paused = true;
                }
            }
            queue_event(dom, node, "pause", 0.0);
            Some(Ok(Value::Undefined))
        }
        "load" => {
            {
                let mut e = el.borrow_mut();
                e.tried = false;
                e.loaded_src.clear();
                e.source = Source::None;
                e.error = None;
                e.position = 0.0;
                e.paused = true;
                e.ended = false;
            }
            ensure_loaded(dom, node);
            Some(Ok(Value::Undefined))
        }
        "canPlayType" => {
            let kind = args.first().map(|v| v.to_string()).unwrap_or_default();
            Some(Ok(Value::string(can_play(tag, &kind))))
        }
        "requestPictureInPicture" => {
            // One element at a time, as the spec says: the request takes it
            // from whichever element held it. An `<audio>` element has no
            // picture, so it refuses instead of pretending.
            let Some(mut it) = interp else {
                return Some(Ok(Value::Undefined));
            };
            let promise = it.new_promise();
            let disabled = matches!(
                element_property(dom, node, "disablePictureInPicture"),
                Some(Value::Bool(true))
            );
            if tag != "video" || disabled {
                let _ = it.reject_promise(promise.clone(), not_supported());
                return Some(Ok(Value::Promise(promise)));
            }
            clear_picture_in_picture(dom, node);
            el.borrow_mut().picture_in_picture = true;
            queue_event(dom, node, "enterpictureinpicture", 0.0);
            let _ = it.resolve_promise(promise.clone(), Value::Undefined);
            Some(Ok(Value::Promise(promise)))
        }
        _ => None,
    }
}

/// The pixel size the container header names, for `videoWidth`/`videoHeight`.
/// A file that names none answers 0, which is what a browser reports before the
/// first frame has decoded.
fn decode_size(el: &Rc<RefCell<Element>>) -> (u32, u32) {
    let e = el.borrow();
    match &e.source {
        Source::Video { avi: a, .. } => (a.width, a.height),
        Source::Coded { track, .. } => (track.width, track.height),
        _ => (0, 0),
    }
}

/// One picture of a media element, as the page paints it.
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    /// Changes when the picture changes, so a damage diff sees new pixels.
    pub version: u64,
    /// Straight RGBA, `width * height * 4` bytes.
    pub rgba: Vec<u8>,
}

/// The picture `node` shows at `now_ms`, or `None` when it shows none: an
/// `<audio>`, a source that failed, or a video this engine cannot decode.
///
/// The first call for an element loads its source, exactly as a property read
/// does; the page calls this once per frame while a video is on screen.
pub fn frame_at(dom: &SharedDom, node: NodeId, now_ms: f64) -> Option<VideoFrame> {
    if media_tag(dom.borrow().node(node).tag()).is_none() {
        return None;
    }
    ensure_loaded(dom, node);
    let el = element_for(dom, node);
    let seconds = el.borrow_mut().current_time(now_ms);
    let (version, width, height, rgba) = picture_at(&el, seconds)?;
    let frame = VideoFrame {
        width,
        height,
        version,
        rgba,
    };
    // A decoded picture is a presented one: the page asked for it to show it.
    present_frame(dom, node, &frame, seconds, now_ms);
    Some(frame)
}
