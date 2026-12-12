//! `captureStream()`: a live `MediaStream` whose video track shows an element.
//!
//! A `<video>`'s picture can leave the element: `captureStream()` answers a
//! `MediaStream` with one live `MediaStreamTrack` of kind `video`, and a
//! `MediaStreamTrackProcessor` reads that track as `VideoFrame`s — the same
//! frame object WebCodecs answers, so a page has one frame type.
//!
//! The crate takes the pictures through a closure its host supplies, so it does
//! not know a document, a clock or a decoder. The element keeps its own
//! playhead: a read gives the picture at that playhead.
//!
//! What this slice does, and only this: the stream and track object model
//! (`id`, `kind`, `label`, `enabled`, `muted`, `readyState`, `getSettings`,
//! `stop`, `getVideoTracks`/`getAudioTracks`/`getTracks`/`getTrackById`,
//! `active`, and the `addtrack`/`ended`/`inactive` events), plus a
//! `MediaStreamTrackProcessor` whose `readable.getReader().read()` answers the
//! element's current picture.
//!
//! The element's sound leaves too: when its source carries PCM, the stream has
//! one audio track at the element's own rate, beside the video track.
//!
//! Limits, reported rather than hidden: there is no frame queue, so a read
//! between two pictures answers the same picture again, and a read before the
//! element has one rejects with `InvalidStateError`; no reader answers an audio
//! track yet, so a page cannot pull its samples out; a compressed container's
//! audio (AAC, Opus) is not decoded here, so such an element captures video
//! only; `captureStream()` on an `<audio>` does not exist; and `MediaRecorder`
//! and `RTCPeerConnection` have no consumer here yet. A stream does play in a
//! `<video srcObject>`: the media crate takes the pictures through
//! [`first_track_frame`], so the element never depends on this crate.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use swiftforge_js::{Error, Function, NativeHost, Value};
use swiftforge_video_decode::Frame;

/// What a capture source answers: the picture, its size, and the element's
/// playhead in seconds.
pub type Captured = Option<(u32, u32, Vec<u8>, f64)>;

/// The picture source the host hands the crate.
pub type Source = Rc<dyn Fn() -> Captured>;

/// The sound source the host hands the crate: the element's sample rate and
/// its mono samples in `-1.0..=1.0`.
pub type AudioSource = Rc<dyn Fn() -> Option<(u32, Vec<f32>)>>;

/// One live track's state. `stop()` removes it, which is how `readyState`,
/// `active` and a reader learn that the track ended; there is no second
/// `ended` flag to keep in step.
struct Track {
    /// The picture source of a video track. An audio track has samples but no
    /// reader yet, so it holds none.
    source: Option<Source>,
    /// The sound source of an audio track: a recorder pulls its samples here.
    audio: Option<AudioSource>,
    /// The stream that owns it, for `inactive`.
    stream: Value,
}

thread_local! {
    static TRACKS: RefCell<HashMap<u64, Track>> = RefCell::new(HashMap::new());
    /// Stream id to the track ids it holds, the video track first.
    static STREAMS: RefCell<HashMap<u64, Vec<u64>>> = RefCell::new(HashMap::new());
    /// `(target id, event type, callback)`: one list for tracks and streams.
    static LISTENERS: RefCell<Vec<(u64, String, Value)>> = RefCell::new(Vec::new());
    static NEXT: Cell<u64> = const { Cell::new(1) };
}

/// Install `MediaStreamTrackProcessor`, the one constructor a page writes.
pub fn install(global: &swiftforge_js::runtime::Env) {
    let processor = Value::Function(Rc::new(Function::Native(Box::new(
        |_it: &mut dyn NativeHost, _this: Value, args: Vec<Value>| {
            let init = args
                .first()
                .ok_or_else(|| Error::new("TypeError: MediaStreamTrackProcessor needs a track"))?;
            let track = field(Some(init), "track").ok_or_else(|| {
                Error::new("TypeError: MediaStreamTrackProcessor needs a track")
            })?;
            let id = field(Some(&track), "__sfCaptureTrack")
                .map(|v| v.to_number() as u64)
                .ok_or_else(|| {
                    Error::new("TypeError: MediaStreamTrackProcessor needs a MediaStreamTrack")
                })?;
            Ok(processor_value(id))
        },
    ))));
    global
        .borrow_mut()
        .define("MediaStreamTrackProcessor".to_string(), processor);
}

/// The source a `MediaStream` object names, for an element's `srcObject`.
pub fn stream_id(value: &Value) -> Option<u64> {
    field(Some(value), "__sfCaptureStream").map(|v| v.to_number() as u64)
}

/// The current picture of a stream's first live video track, with the track's
/// playhead in seconds. `None` when the stream is stopped or has no picture.
pub fn first_track_frame(stream_id: u64) -> Option<(u32, u32, Vec<u8>, f64)> {
    let ids = STREAMS.with(|s| s.borrow().get(&stream_id).cloned())?;
    let source = TRACKS.with(|t| {
        let tracks = t.borrow();
        ids.iter()
            .find_map(|id| tracks.get(id).and_then(|track| track.source.clone()))
    })?;
    source()
}

/// How many tracks, streams and listeners this thread still holds: a
/// diagnostic for the host's tests, so `stop()` releasing them is visible.
/// The sound a stream carries, for a recorder: its rate and mono samples.
/// `None` when the stream has no audio track, or the element has no PCM.
pub fn recording_audio(stream_id: u64) -> Option<(u32, Vec<f32>)> {
    let ids = STREAMS.with(|s| s.borrow().get(&stream_id).cloned())?;
    TRACKS.with(|t| {
        let tracks = t.borrow();
        ids.iter().find_map(|id| {
            tracks
                .get(id)
                .and_then(|track| track.audio.as_ref())
                .and_then(|source| source())
        })
    })
}

pub fn live_tracks() -> usize {
    TRACKS.with(|t| t.borrow().len())
}

pub fn live_streams() -> usize {
    STREAMS.with(|s| s.borrow().len())
}

pub fn live_listeners() -> usize {
    LISTENERS.with(|l| l.borrow().len())
}

fn next_id() -> u64 {
    NEXT.with(|n| {
        let id = n.get();
        n.set(id + 1);
        id
    })
}

fn field(object: Option<&Value>, name: &str) -> Option<Value> {
    match object {
        Some(Value::Object(o)) => o.borrow().get(name).cloned(),
        _ => None,
    }
}

fn target_id(target: &Value) -> Option<u64> {
    field(Some(target), "__sfCapture")
        .or_else(|| field(Some(target), "__sfCaptureStream"))
        .map(|v| v.to_number() as u64)
}

/// Make an object an event target: `addEventListener`, `removeEventListener`
/// and the `on<type>` attributes.
fn event_target(object: &Value) {
    let add = Value::Function(Rc::new(Function::Native(Box::new(
        |_it: &mut dyn NativeHost, this: Value, args: Vec<Value>| {
            let kind = args.first().map(|v| v.to_string()).unwrap_or_default();
            let callback = args.get(1).cloned().unwrap_or(Value::Undefined);
            if matches!(callback, Value::Function(_)) {
                if let Some(id) = target_id(&this) {
                    LISTENERS.with(|l| l.borrow_mut().push((id, kind, callback)));
                }
            }
            Ok(Value::Undefined)
        },
    ))));
    let remove = Value::Function(Rc::new(Function::Native(Box::new(
        |_it: &mut dyn NativeHost, this: Value, args: Vec<Value>| {
            let kind = args.first().map(|v| v.to_string()).unwrap_or_default();
            let callback = args.get(1).cloned().unwrap_or(Value::Undefined);
            if let Some(id) = target_id(&this) {
                LISTENERS.with(|l| {
                    l.borrow_mut().retain(|(target, name, cb)| {
                        !(*target == id && *name == kind && same(cb, &callback))
                    })
                });
            }
            Ok(Value::Undefined)
        },
    ))));
    object
        .as_object()
        .borrow_mut()
        .set("addEventListener", add);
    object
        .as_object()
        .borrow_mut()
        .set("removeEventListener", remove);
}

fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Function(x), Value::Function(y)) => Rc::ptr_eq(x, y),
        _ => false,
    }
}

/// Call `kind`'s listeners on `target`, after its `on<kind>` attribute.
fn fire(it: &mut dyn NativeHost, target: &Value, kind: &str, extra: Option<(&str, Value)>) {
    let event = Value::object();
    {
        let mut e = event.as_object().borrow_mut();
        e.class = "Event".to_string();
        e.set("type", Value::string(kind));
        e.set("target", target.clone());
        if let Some((name, value)) = extra {
            e.set(name, value);
        }
    }
    let attribute = field(Some(target), &format!("on{kind}"));
    if let Some(callback @ Value::Function(_)) = attribute {
        let _ = it.invoke(target.clone(), callback, vec![event.clone()]);
    }
    let Some(id) = target_id(target) else {
        return;
    };
    let callbacks: Vec<Value> = LISTENERS.with(|l| {
        l.borrow()
            .iter()
            .filter(|(target, name, _)| *target == id && name == kind)
            .map(|(_, _, cb)| cb.clone())
            .collect()
    });
    for callback in callbacks {
        let _ = it.invoke(target.clone(), callback, vec![event.clone()]);
    }
}

/// `video.captureStream()`: a new `MediaStream` with one live video track, and
/// one live audio track when the element has sound.
pub fn capture_stream(
    it: &mut dyn NativeHost,
    source: Source,
    settings: (u32, u32),
    label: String,
    audio: Option<AudioSource>,
) -> Value {
    let stream_id = next_id();
    let track_id = next_id();
    let audio_source = audio;
    let audio_rate = audio_source
        .as_ref()
        .and_then(|source| source().map(|(rate, _)| rate));

    let track = Value::object();
    {
        let mut o = track.as_object().borrow_mut();
        o.class = "MediaStreamTrack".to_string();
        o.set("__sfCapture", Value::Number(track_id as f64));
        o.set("__sfCaptureTrack", Value::Number(track_id as f64));
        o.set("id", Value::string(format!("track-{track_id}")));
        o.set("kind", Value::string("video"));
        o.set("label", Value::string(label.clone()));
        o.set("enabled", Value::Bool(true));
        o.set("muted", Value::Bool(false));
    }
    event_target(&track);
    {
        let ready_state = Value::Function(Rc::new(Function::Native(Box::new(
            move |_it: &mut dyn NativeHost, _this: Value, _args: Vec<Value>| {
                let live = TRACKS.with(|t| t.borrow().contains_key(&track_id));
                Ok(Value::string(if live { "live" } else { "ended" }))
            },
        ))));
        track
            .as_object()
            .borrow_mut()
            .set_accessor("readyState", ready_state);
    }
    {
        let size = settings;
        let get_settings = Value::Function(Rc::new(Function::Native(Box::new(
            move |_it: &mut dyn NativeHost, _this: Value, _args: Vec<Value>| {
                let out = Value::object();
                {
                    let mut o = out.as_object().borrow_mut();
                    o.class = "MediaTrackSettings".to_string();
                    o.set("width", Value::Number(f64::from(size.0)));
                    o.set("height", Value::Number(f64::from(size.1)));
                }
                Ok(out)
            },
        ))));
        track
            .as_object()
            .borrow_mut()
            .set("getSettings", get_settings);
    }
    let stream = {
        let for_stop = track.clone();
        let stop = Value::Function(Rc::new(Function::Native(Box::new(
            move |it: &mut dyn NativeHost, _this: Value, _args: Vec<Value>| {
                // `stop` releases what the track held: its source closure, its
                // stream entry and its listeners. A page that keeps the object
                // still reads `ended`, and a reader answers `done`.
                let Some(state) = TRACKS.with(|t| t.borrow_mut().remove(&track_id)) else {
                    return Ok(Value::Undefined);
                };
                fire(it, &for_stop, "ended", None);
                if matches!(state.stream, Value::Object(_)) {
                    fire(it, &state.stream, "inactive", None);
                }
                STREAMS.with(|s| {
                    let mut all = s.borrow_mut();
                    for ids in all.values_mut() {
                        ids.retain(|id| *id != track_id);
                    }
                    all.retain(|_, ids| !ids.is_empty());
                });
                LISTENERS.with(|l| {
                    l.borrow_mut().retain(|(target, _, _)| {
                        *target != track_id && *target != stream_id
                    })
                });
                Ok(Value::Undefined)
            },
        ))));
        track.as_object().borrow_mut().set("stop", stop);
        TRACKS.with(|t| {
            t.borrow_mut().insert(
                track_id,
                Track {
                    source: Some(source),
                    audio: None,
                    stream: Value::Undefined,
                },
            )
        });
        let sound = audio_rate.map(|rate| audio_track(stream_id, rate, &label, audio_source));
        let mut ids = vec![track_id];
        if let Some(audio) = &sound {
            ids.extend(track_id_of(audio));
        }
        let stream = build_stream(stream_id, &track, sound.as_ref());
        STREAMS.with(|s| s.borrow_mut().insert(stream_id, ids));
        (stream, sound)
    };
    fire(it, &stream.0, "addtrack", Some(("track", track.clone())));
    if let Some(audio) = &stream.1 {
        fire(it, &stream.0, "addtrack", Some(("track", audio.clone())));
    }
    stream.0
}

/// The id of a track object, for the stream's list.
fn track_id_of(track: &Value) -> Option<u64> {
    field(Some(track), "__sfCaptureTrack").map(|v| v.to_number() as u64)
}

/// One live audio track: the element's sound, at its own rate, mono.
///
/// No reader answers it yet — `MediaStreamTrackProcessor` reads video — so a
/// page cannot pull its samples out. The track object, its settings and its
/// `ended` are real, and the samples it names are the element's own.
fn audio_track(stream_id: u64, rate: u32, label: &str, source: Option<AudioSource>) -> Value {
    let track_id = next_id();
    let track = Value::object();
    {
        let mut o = track.as_object().borrow_mut();
        o.class = "MediaStreamTrack".to_string();
        o.set("__sfCapture", Value::Number(track_id as f64));
        o.set("__sfCaptureTrack", Value::Number(track_id as f64));
        o.set("id", Value::string(format!("track-{track_id}")));
        o.set("kind", Value::string("audio"));
        o.set("label", Value::string(label));
        o.set("enabled", Value::Bool(true));
        o.set("muted", Value::Bool(false));
    }
    event_target(&track);
    {
        let ready_state = Value::Function(Rc::new(Function::Native(Box::new(
            move |_it: &mut dyn NativeHost, _this: Value, _args: Vec<Value>| {
                let live = TRACKS.with(|t| t.borrow().contains_key(&track_id));
                Ok(Value::string(if live { "live" } else { "ended" }))
            },
        ))));
        track
            .as_object()
            .borrow_mut()
            .set_accessor("readyState", ready_state);
    }
    {
        let get_settings = Value::Function(Rc::new(Function::Native(Box::new(
            move |_it: &mut dyn NativeHost, _this: Value, _args: Vec<Value>| {
                let out = Value::object();
                {
                    let mut o = out.as_object().borrow_mut();
                    o.class = "MediaTrackSettings".to_string();
                    o.set("sampleRate", Value::Number(f64::from(rate)));
                    o.set("channelCount", Value::Number(1.0));
                }
                Ok(out)
            },
        ))));
        track
            .as_object()
            .borrow_mut()
            .set("getSettings", get_settings);
    }
    {
        let for_stop = track.clone();
        let stop = Value::Function(Rc::new(Function::Native(Box::new(
            move |it: &mut dyn NativeHost, _this: Value, _args: Vec<Value>| {
                let Some(state) = TRACKS.with(|t| t.borrow_mut().remove(&track_id)) else {
                    return Ok(Value::Undefined);
                };
                fire(it, &for_stop, "ended", None);
                if matches!(state.stream, Value::Object(_)) {
                    fire(it, &state.stream, "inactive", None);
                }
                STREAMS.with(|s| {
                    let mut all = s.borrow_mut();
                    for ids in all.values_mut() {
                        ids.retain(|id| *id != track_id);
                    }
                    all.retain(|_, ids| !ids.is_empty());
                });
                LISTENERS.with(|l| {
                    l.borrow_mut().retain(|(target, _, _)| {
                        *target != track_id && *target != stream_id
                    })
                });
                Ok(Value::Undefined)
            },
        ))));
        track.as_object().borrow_mut().set("stop", stop);
        TRACKS.with(|t| {
            t.borrow_mut().insert(
                track_id,
                Track {
                    source: None,
                    audio: source,
                    stream: Value::Undefined,
                },
            )
        });
    }
    track
}

/// Build the `MediaStream` object and connect it to its tracks: one video
/// track, and one audio track when the element has sound.
fn build_stream(stream_id: u64, track: &Value, audio: Option<&Value>) -> Value {
    let stream = Value::object();
    {
        let mut o = stream.as_object().borrow_mut();
        o.class = "MediaStream".to_string();
        o.set("__sfCapture", Value::Number(stream_id as f64));
        o.set("__sfCaptureStream", Value::Number(stream_id as f64));
        o.set("id", Value::string(format!("stream-{stream_id}")));
    }
    event_target(&stream);
    {
        let id = stream_id;
        let active = Value::Function(Rc::new(Function::Native(Box::new(
            move |_it: &mut dyn NativeHost, _this: Value, _args: Vec<Value>| {
                let live = STREAMS
                    .with(|s| s.borrow().get(&id).cloned())
                    .map(|ids| {
                        TRACKS.with(|t| {
                            let tracks = t.borrow();
                            ids.iter().any(|id| tracks.contains_key(id))
                        })
                    })
                    .unwrap_or(false);
                Ok(Value::Bool(live))
            },
        ))));
        stream.as_object().borrow_mut().set_accessor("active", active);
    }
    let video_tracks = Value::array(vec![track.clone()]);
    let audio_tracks = match audio {
        Some(track) => Value::array(vec![track.clone()]),
        None => Value::array(Vec::new()),
    };
    let all_tracks = {
        let mut all = vec![track.clone()];
        if let Some(audio) = audio {
            all.push(audio.clone());
        }
        Value::array(all)
    };
    for (name, list) in [("getVideoTracks", &video_tracks), ("getTracks", &all_tracks)] {
        let tracks = list.clone();
        let get = Value::Function(Rc::new(Function::Native(Box::new(
            move |_it: &mut dyn NativeHost, _this: Value, _args: Vec<Value>| {
                Ok(Value::array(match tracks.as_object().borrow().is_array {
                    true => tracks.as_object().borrow().elements.clone(),
                    false => Vec::new(),
                }))
            },
        ))));
        stream.as_object().borrow_mut().set(name, get);
    }
    {
        let tracks = audio_tracks.clone();
        let get = Value::Function(Rc::new(Function::Native(Box::new(
            move |_it: &mut dyn NativeHost, _this: Value, _args: Vec<Value>| {
                Ok(Value::array(match tracks.as_object().borrow().is_array {
                    true => tracks.as_object().borrow().elements.clone(),
                    false => Vec::new(),
                }))
            },
        ))));
        stream
            .as_object()
            .borrow_mut()
            .set("getAudioTracks", get);
    }
    {
        let tracks = all_tracks.clone();
        let by_id = Value::Function(Rc::new(Function::Native(Box::new(
            move |_it: &mut dyn NativeHost, _this: Value, args: Vec<Value>| {
                let wanted = args.first().map(|v| v.to_string()).unwrap_or_default();
                let found = tracks
                    .as_object()
                    .borrow()
                    .elements
                    .iter()
                    .find(|track| field(Some(track), "id").map(|v| v.to_string()) == Some(wanted.clone()))
                    .cloned()
                    .unwrap_or(Value::Null);
                Ok(found)
            },
        ))));
        stream.as_object().borrow_mut().set("getTrackById", by_id);
    }
    for value in [Some(track), audio] {
        let Some(value) = value else { continue };
        let Some(id) = track_id_of(value) else { continue };
        TRACKS.with(|t| {
            if let Some(track) = t.borrow_mut().get_mut(&id) {
                track.stream = stream.clone();
            }
        });
    }
    stream
}

/// `new MediaStreamTrackProcessor({ track })`: its `readable`.
fn processor_value(track_id: u64) -> Value {
    let processor = Value::object();
    {
        let mut o = processor.as_object().borrow_mut();
        o.class = "MediaStreamTrackProcessor".to_string();
    }
    let readable = Value::object();
    {
        let mut o = readable.as_object().borrow_mut();
        o.class = "ReadableStream".to_string();
    }
    let get_reader = Value::Function(Rc::new(Function::Native(Box::new(
        move |_it: &mut dyn NativeHost, _this: Value, _args: Vec<Value>| Ok(reader_value(track_id)),
    ))));
    readable.as_object().borrow_mut().set("getReader", get_reader);
    processor
        .as_object()
        .borrow_mut()
        .set("readable", readable);
    processor
}

/// The reader a page calls `read()` on: one promise per call.
fn reader_value(track_id: u64) -> Value {
    let reader = Value::object();
    {
        let mut o = reader.as_object().borrow_mut();
        o.class = "ReadableStreamDefaultReader".to_string();
    }
    let read = Value::Function(Rc::new(Function::Native(Box::new(
        move |it: &mut dyn NativeHost, _this: Value, _args: Vec<Value>| {
            let promise = it.new_promise();
            let source = TRACKS.with(|t| {
                t.borrow().get(&track_id).and_then(|track| track.source.clone())
            });
            let Some(source) = source else {
                it.resolve_promise(promise.clone(), chunk_result(None))?;
                return Ok(Value::Promise(promise));
            };
            match source() {
                Some((width, height, rgba, seconds)) => {
                    let frame = Frame {
                        width,
                        height,
                        rgba,
                    };
                    let value = swiftforge_webcodecs::video_frame_value(&frame, seconds * 1e6);
                    it.resolve_promise(promise.clone(), chunk_result(Some(value)))?;
                }
                None => {
                    it.reject_promise(
                        promise.clone(),
                        exception(
                            "InvalidStateError",
                            "the captured element has no picture yet",
                        ),
                    )?;
                }
            }
            Ok(Value::Promise(promise))
        },
    ))));
    reader
        .as_object()
        .borrow_mut()
        .set("read", read);
    let release = Value::Function(Rc::new(Function::Native(Box::new(
        |_it: &mut dyn NativeHost, _this: Value, _args: Vec<Value>| Ok(Value::Undefined),
    ))));
    reader
        .as_object()
        .borrow_mut()
        .set("releaseLock", release);
    reader
}

/// `{ value, done }`, the shape `read()` answers.
fn chunk_result(value: Option<Value>) -> Value {
    let out = Value::object();
    {
        let mut o = out.as_object().borrow_mut();
        match value {
            Some(value) => {
                o.set("value", value);
                o.set("done", Value::Bool(false));
            }
            None => {
                o.set("value", Value::Undefined);
                o.set("done", Value::Bool(true));
            }
        }
    }
    out
}

fn exception(name: &str, message: &str) -> Value {
    let error = Value::object();
    {
        let mut e = error.as_object().borrow_mut();
        e.class = "DOMException".to_string();
        e.set("name", Value::string(name));
        e.set("message", Value::string(message));
    }
    error
}
