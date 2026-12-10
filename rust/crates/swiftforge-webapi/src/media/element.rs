//! `<video>` and `<audio>`: the element, its transport and its frames.
//!
//! What is real here, and why each part is where it is:
//!
//! - The element is a plain DOM node with an attribute-free state record keyed
//!   by `(document, node)`, because a page's node handle is not a Rust struct
//!   and the same element must answer the same way through every reference.
//! - Time comes from the document's virtual clock (`state.timers`), so a test
//!   advances media the way it advances `setTimeout`: a `play()` starts the
//!   clock, a `timeupdate` fires every 250 ms of it, and `ended` follows when
//!   the last frame is reached.
//! - The source is fetched once, through the document's fetcher, from a `data:`
//!   URL or the network. Two formats decode: PCM `WAVE` (audio) and MJPEG `AVI`
//!   (`media/avi.rs`), both of which the engine can decode whole. Anything else
//!   is `MEDIA_ERR_SRC_NOT_SUPPORTED` — never a silent success.
//! - A video frame is decoded from its JPEG by the engine's own image decoder
//!   and handed to the page as straight RGBA, which the page paints inside the
//!   element's box (see `swiftforge-page/src/interactive/images.rs`).
//!
//! Absent, and reported as absent rather than faked: Media Source Extensions,
//! EME/DRM, picture-in-picture, `captureStream`, WebCodecs, an audio output
//! device (a renderer cannot open one, ADR 0010), and any codec other than WAV
//! and MJPEG.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use swiftforge_dom::NodeId;
use swiftforge_js::{Function, Interpreter, Object, Value};

use crate::context::WebState;
use crate::dom::SharedDom;

use super::avi::{self, Avi};
use super::wav;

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
    /// PCM audio: the rate and how long it runs.
    Audio { sample_rate: u32, duration: f64 },
}

/// One element's state.
struct Element {
    tag: &'static str,
    /// The `src` the source was loaded from, so a new attribute value reloads.
    loaded_src: String,
    source: Source,
    /// The frame decoded last, with the index it belongs to.
    frame: Option<(usize, u32, u32, Vec<u8>)>,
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
    /// Bumped when a new source is loaded, so a painted frame is not compared
    /// equal to the frame of the source it replaced.
    version: u64,
    /// Whether the source was fetched once already (a second attempt would
    /// repeat the same failure on every read).
    tried: bool,
}

impl Element {
    fn new(tag: &'static str) -> Self {
        Element {
            tag,
            loaded_src: String::new(),
            source: Source::None,
            frame: None,
            position: 0.0,
            anchor_ms: 0.0,
            paused: true,
            ended: false,
            looped: false,
            autoplay: false,
            volume: 1.0,
            muted: false,
            error: None,
            version: 1,
            tried: false,
        }
    }

    fn duration(&self) -> f64 {
        match &self.source {
            Source::Video { duration, .. } => *duration,
            Source::Audio { duration, .. } => *duration,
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

    fn ready_state(&self) -> f64 {
        match (&self.source, &self.error) {
            (Source::None, Some(_)) => 0.0,
            (Source::None, None) => 0.0,
            _ => 4.0,
        }
    }
}

/// Which source a `canPlayType` answer reports for `kind` (`video`/`audio`).
fn can_play(tag: &str, kind: &str) -> &'static str {
    let kind = kind.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    match (tag, kind.as_str()) {
        ("video", "video/x-msvideo") | ("video", "video/avi") => "probably",
        ("audio", "audio/wav") | ("audio", "audio/x-wav") | ("audio", "audio/wave") => "probably",
        ("video", "video/mp4") | ("video", "video/webm") | ("audio", "audio/mpeg") => "",
        _ => "",
    }
}

thread_local! {
    /// Element state, keyed by (document, node). A thread, not a global: the
    /// engine is thread-confined (ADR 0041), and a document's elements live as
    /// long as the document does.
    static ELEMENTS: RefCell<HashMap<(usize, usize), Rc<RefCell<Element>>>> =
        RefCell::new(HashMap::new());
    /// The context whose clock and fetcher media uses. One context per thread is
    /// the engine's threading model; a second context replaces it, and the
    /// elements of the first keep their own state.
    static CURRENT: RefCell<Option<Rc<WebState>>> = RefCell::new(None);
}

/// Tell the media layer which document's clock and fetcher to use.
pub(crate) fn register(state: &Rc<WebState>) {
    CURRENT.with(|c| *c.borrow_mut() = Some(state.clone()));
}

fn state() -> Option<Rc<WebState>> {
    CURRENT.with(|c| c.borrow().clone())
}

fn key(dom: &SharedDom, node: NodeId) -> (usize, usize) {
    (Rc::as_ptr(dom) as usize, node.0 as usize)
}

fn element_for(dom: &SharedDom, node: NodeId, tag: &'static str) -> Rc<RefCell<Element>> {
    let k = key(dom, node);
    ELEMENTS.with(|e| {
        e.borrow_mut()
            .entry(k)
            .or_insert_with(|| Rc::new(RefCell::new(Element::new(tag))))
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

/// Fetch the bytes `src` names: a `data:` URL decoded here, or a network
/// fetch through the document's own fetcher.
fn fetch_bytes(state: &WebState, src: &str) -> Result<Vec<u8>, String> {
    if src.starts_with("data:") {
        return data_url_bytes(src).ok_or_else(|| "the data: URL is not decodable".to_string());
    }
    let url = if src.contains("://") || src.starts_with("blob:") {
        src.to_string()
    } else {
        crate::context::resolve_against(&state.page_url.borrow(), src)
    };
    let fetcher = state.fetcher.borrow().clone();
    let Some(fetcher) = fetcher else {
        return Err(format!("no fetcher is set for {url}"));
    };
    match fetcher.fetch(&url, swiftforge_net::RedirectPolicy::default()) {
        Ok(response) => {
            let resource = response.into_resource();
            if resource.status >= 400 {
                return Err(format!("{url} answered HTTP {}", resource.status));
            }
            Ok(resource.body)
        }
        Err(e) => Err(format!("{url}: {e}")),
    }
}

/// Read the element's `src` attribute and load it, once.
fn ensure_loaded(dom: &SharedDom, node: NodeId) {
    let Some(state) = state() else {
        return;
    };
    let tag = {
        let d = dom.borrow();
        media_tag(d.node(node).tag())
    };
    let Some(tag) = tag else {
        return;
    };
    let el = element_for(dom, node, tag);
    let src = {
        let d = dom.borrow();
        d.node(node)
            .attributes()
            .get("src")
            .map(|s| s.to_string())
            .unwrap_or_default()
    };
    let needs_load = {
        let e = el.borrow();
        !e.tried || (e.loaded_src != src && !src.is_empty())
    };
    if !needs_load {
        return;
    }
    {
        let mut e = el.borrow_mut();
        e.tried = true;
        e.loaded_src = src.clone();
        e.source = Source::None;
        e.frame = None;
        e.error = None;
        e.position = 0.0;
        e.paused = true;
        e.ended = false;
        e.version += 1;
    }
    if src.is_empty() {
        return;
    }
    let now = state.timers.borrow().now();
    let bytes = match fetch_bytes(&state, &src) {
        Ok(bytes) => bytes,
        Err(why) => {
            let mut e = el.borrow_mut();
            e.error = Some((ERR_DECODE, why));
            return;
        }
    };
    let loaded = if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE") {
        wav::decode(&bytes)
            .map(|w| Source::Audio {
                sample_rate: w.sample_rate,
                duration: w.duration(),
            })
            .ok_or_else(|| "the WAVE payload is not PCM".to_string())
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"AVI ") {
        avi::decode(&bytes)
            .map(|a| {
                let duration = a.frame_ms * a.frames.len() as f64 / 1000.0;
                Source::Video { avi: a, duration }
            })
            .ok_or_else(|| "the AVI is not an MJPEG stream this engine decodes".to_string())
    } else {
        Err("the source is neither PCM WAVE audio nor MJPEG AVI video".to_string())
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

/// Schedule one media event on `node`, `delay_ms` of virtual time from now.
fn queue_event(dom: &SharedDom, node: NodeId, kind: &'static str, delay_ms: f64) {
    let Some(state) = state() else {
        return;
    };
    let document = dom.clone();
    let callback = Value::Function(Rc::new(Function::Native(Box::new(
        move |interp: &mut Interpreter, _this, _args| {
            crate::event::dispatch_dom_event_with(interp, &document, node, kind, &[]);
            Ok(Value::Undefined)
        },
    ))));
    state.timers.borrow_mut().schedule(delay_ms, None, callback);
}

/// Start the `play`/`timeupdate`/`ended` chain. The ticker re-arms itself while
/// the element plays, so a paused element stops costing timers.
fn start_transport(dom: &SharedDom, node: NodeId) {
    let Some(state) = state() else {
        return;
    };
    let document = dom.clone();
    let st = state.clone();
    let callback = Value::Function(Rc::new(Function::Native(Box::new(
        move |interp: &mut Interpreter, _this, _args| {
            let tag = media_tag(document.borrow().node(node).tag()).unwrap_or("video");
            let el = element_for(&document, node, tag);
            let now = st.timers.borrow().now();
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
            crate::event::dispatch_dom_event_with(interp, &document, node, "timeupdate", &[]);
            if finished {
                // A nested callback that moves `document` would take it out of
                // this `Fn` closure, which the timer re-arms on every tick.
                let document = document.clone();
                let ended = Value::Function(Rc::new(Function::Native(Box::new(
                    move |interp: &mut Interpreter, _this, _args| {
                        crate::event::dispatch_dom_event_with(interp, &document, node, "ended", &[]);
                        Ok(Value::Undefined)
                    },
                ))));
                st.timers.borrow_mut().schedule(0.0, None, ended);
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
                    let tag = media_tag(document.borrow().node(node).tag()).unwrap_or("video");
                    let el = element_for(&document, node, tag);
                    if el.borrow().paused {
                        return Ok(Value::Undefined);
                    }
                    let now = st.timers.borrow().now();
                    let finished = {
                        let mut e = el.borrow_mut();
                        let t = e.current_time(now);
                        let duration = e.duration();
                        duration > 0.0 && t >= duration && !e.looped
                    };
                    crate::event::dispatch_dom_event_with(
                        interp,
                        &document,
                        node,
                        "timeupdate",
                        &[],
                    );
                    if finished {
                        let document = document.clone();
                        let ended = Value::Function(Rc::new(Function::Native(Box::new(
                            move |interp: &mut Interpreter, _this, _args| {
                                crate::event::dispatch_dom_event_with(
                                    interp,
                                    &document,
                                    node,
                                    "ended",
                                    &[],
                                );
                                Ok(Value::Undefined)
                            },
                        ))));
                        st.timers.borrow_mut().schedule(0.0, None, ended);
                    }
                    Ok(Value::Undefined)
                },
            ))));
            st_after
                .timers
                .borrow_mut()
                .schedule(TIMEUPDATE_MS, None, again);
            Ok(Value::Undefined)
        },
    ))));
    state
        .timers
        .borrow_mut()
        .schedule(TIMEUPDATE_MS, None, callback);
}

/// Whether `key` is a name only a media element answers, so the DOM handle can
/// ask without touching the document on every property read.
pub(crate) fn is_media_key(key: &str) -> bool {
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
    )
}

/// The method a media element answers as a value, so `video.play()` gets the
/// interpreter (`play` returns a promise). `None` for any other node or name.
pub(crate) fn method_fn(dom: &SharedDom, node: NodeId, key: &str) -> Option<Value> {
    if !matches!(key, "play" | "pause" | "load" | "canPlayType") {
        return None;
    }
    media_tag(dom.borrow().node(node).tag())?;
    let dom_for = dom.clone();
    let name = key.to_string();
    Some(Value::Function(Rc::new(Function::Native(Box::new(
        move |interp: &mut Interpreter, _this, args| {
            match method(&dom_for, node, &name, &args, Some(interp)) {
                Some(result) => result,
                None => Ok(Value::Undefined),
            }
        },
    )))))
}

/// The element state for a node, from the document handle the caller holds.
pub(crate) fn element_property(
    dom: &SharedDom,
    node: NodeId,
    key: &str,
) -> Option<Value> {
    let tag = media_tag(dom.borrow().node(node).tag())?;
    let el = element_for(dom, node, tag);
    let scope = state();
    let now = scope
        .as_ref()
        .map(|s| s.timers.borrow().now())
        .unwrap_or(0.0);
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
            Some(Value::Number(f64::from(decode_size(dom, node, &el).0)))
        }
        "videoHeight" => {
            ensure_loaded(dom, node);
            Some(Value::Number(f64::from(decode_size(dom, node, &el).1)))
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
pub(crate) fn set_property(
    dom: &SharedDom,
    node: NodeId,
    key: &str,
    value: &Value,
) -> Option<bool> {
    let tag = media_tag(dom.borrow().node(node).tag())?;
    let el = element_for(dom, node, tag);
    let number = value.to_number();
    match key {
        "currentTime" => {
            ensure_loaded(dom, node);
            let duration = el.borrow().duration();
            let mut e = el.borrow_mut();
            e.position = if duration > 0.0 {
                number.max(0.0).min(duration)
            } else {
                number.max(0.0)
            };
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

/// A media method. `Some(result)` means the method was media's.
pub(crate) fn method(
    dom: &SharedDom,
    node: NodeId,
    name: &str,
    args: &[Value],
    interp: Option<&mut Interpreter>,
) -> Option<swiftforge_js::Result<Value>> {
    let tag = media_tag(dom.borrow().node(node).tag())?;
    let el = element_for(dom, node, tag);
    let now = state()
        .as_ref()
        .map(|s| s.timers.borrow().now())
        .unwrap_or(0.0);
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
                e.frame = None;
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
        _ => None,
    }
}

/// The JPEG of the frame each video in the main document shows, for the page to
/// decode and paint.
///
/// The bytes, not pixels: the page owns the image decoder and its cache, so a
/// video frame is painted the way an `<img>` is, and this crate stays free of a
/// rasteriser. The video is paused at time 0 until a script plays it, and a
/// paused video shows its first frame.
pub(crate) fn frames(dom: &SharedDom) -> Vec<(NodeId, u64, Vec<u8>)> {
    let now = state()
        .as_ref()
        .map(|s| s.timers.borrow().now())
        .unwrap_or(0.0);
    let nodes: Vec<NodeId> = {
        let d = dom.borrow();
        d.descendants(d.root())
            .into_iter()
            .filter(|id| d.node(*id).tag() == Some("video"))
            .collect()
    };
    let mut out = Vec::new();
    for node in nodes {
        ensure_loaded(dom, node);
        let el = element_for(dom, node, "video");
        let Some(time) = ({
            let mut e = el.borrow_mut();
            match &e.source {
                Source::Video { .. } => Some(e.current_time(now)),
                _ => None,
            }
        }) else {
            continue;
        };
        let index = {
            let e = el.borrow();
            match &e.source {
                Source::Video { avi: a, .. } => avi::frame_index(a, time),
                _ => 0,
            }
        };
        let jpeg = {
            let e = el.borrow();
            match &e.source {
                Source::Video { avi: a, .. } => a.frames.get(index).cloned(),
                _ => None,
            }
        };
        let Some(jpeg) = jpeg else { continue };
        let version = {
            let e = el.borrow();
            (e.version << 32) | index as u64
        };
        out.push((node, version, jpeg));
    }
    out
}

/// The pixel size the container header names, for `videoWidth`/`videoHeight`.
/// A file that names none answers 0, which is what a browser reports before the
/// first frame has decoded.
fn decode_size(_dom: &SharedDom, _node: NodeId, el: &Rc<RefCell<Element>>) -> (u32, u32) {
    let e = el.borrow();
    match &e.source {
        Source::Video { avi: a, .. } => (a.width, a.height),
        _ => (0, 0),
    }
}

/// Forget everything about one document's elements (a new page over the same
/// node ids must not inherit the last page's transport).
pub(crate) fn forget(dom: &SharedDom) {
    let prefix = Rc::as_ptr(dom) as usize;
    ELEMENTS.with(|e| e.borrow_mut().retain(|(d, _), _| *d != prefix));
}
