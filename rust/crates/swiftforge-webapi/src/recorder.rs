//! `MediaRecorder`: a stream's sound, recorded into a `Blob`.
//!
//! The engine has no encoder (ADR 0073), so this slice records sound: the
//! element's PCM, written as one `audio/wav` blob. The bytes are the samples
//! the stream carries, so nothing is invented.
//!
//! Limits, named rather than hidden: a video recording needs an encoder this
//! engine does not have, so a `video/*` type is refused by an `Error` whose
//! message starts with `NotSupportedError` (the engine's constructor errors are
//! `Error` objects, not `DOMException`s yet); `start(timeslice)` records the whole take and hands it
//! over at `stop()`, so no chunk arrives on a timer; `pause`, `resume` and
//! `DataavailableEvent`'s timecode are absent, and only the `on<event>`
//! attributes fire — there is no `addEventListener` on a recorder yet.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use swiftforge_js::{Error, Function, NativeHost, Value};

use crate::blob::blob_value;

thread_local! {
    /// The recorders a page made, keyed by the number on the object.
    static RECORDERS: RefCell<HashMap<u64, Recorder>> = RefCell::new(HashMap::new());
    static NEXT: Cell<u64> = const { Cell::new(1) };
}

/// One recorder: the stream it records and whether it is running.
struct Recorder {
    stream: u64,
    recording: bool,
}

/// Install `MediaRecorder` as a global.
pub fn install(global: &swiftforge_js::runtime::Env) {
    let ctor = Value::Function(Rc::new(Function::Native(Box::new(
        |_it: &mut dyn NativeHost, _this: Value, args: Vec<Value>| {
            let stream = args.first().cloned().unwrap_or(Value::Undefined);
            let Some(id) = swiftforge_capture::stream_id(&stream) else {
                return Err(Error::new("TypeError: MediaRecorder needs a MediaStream"));
            };
            let asked = match args.get(1) {
                Some(Value::Object(o)) => o
                    .borrow()
                    .get("mimeType")
                    .map(|v| v.to_string().to_ascii_lowercase()),
                _ => None,
            };
            let kind = match asked {
                Some(kind) if !kind.is_empty() => {
                    if kind != "audio/wav" {
                        return Err(Error::new(
                            "NotSupportedError: this engine records audio/wav only",
                        ));
                    }
                    kind
                }
                _ => "audio/wav".to_string(),
            };
            Ok(recorder_value(id, stream, kind))
        },
    ))));
    global
        .borrow_mut()
        .define("MediaRecorder".to_string(), ctor);
}

/// One recorder object over the stream `stream`.
fn recorder_value(stream: u64, stream_value: Value, kind: String) -> Value {
    let rec_id = NEXT.with(|n| {
        let id = n.get();
        n.set(id + 1);
        id
    });
    RECORDERS.with(|r| {
        r.borrow_mut().insert(
            rec_id,
            Recorder {
                stream,
                recording: false,
            },
        );
    });
    let recorder = Value::object();
    {
        let mut o = recorder.as_object().borrow_mut();
        o.class = "MediaRecorder".to_string();
        o.set("__sfRecorder", Value::Number(rec_id as f64));
        o.set("mimeType", Value::string(kind.clone()));
        o.set("stream", stream_value);
        for name in ["onstart", "onstop", "ondataavailable", "onerror"] {
            o.set(name, Value::Null);
        }
    }
    {
        let state = Value::Function(Rc::new(Function::Native(Box::new(
            move |_it: &mut dyn NativeHost, _this: Value, _args: Vec<Value>| {
                Ok(Value::string(recorder_state(rec_id)))
            },
        ))));
        recorder
            .as_object()
            .borrow_mut()
            .set_accessor("state", state);
    }
    {
        let this = recorder.clone();
        let start = Value::Function(Rc::new(Function::Native(Box::new(
            move |it: &mut dyn NativeHost, _this: Value, _args: Vec<Value>| {
                if recorder_state(rec_id) == "recording" {
                    return Err(Error::new("InvalidStateError: the recorder is running"));
                }
                RECORDERS.with(|r| {
                    if let Some(rec) = r.borrow_mut().get_mut(&rec_id) {
                        rec.recording = true;
                    }
                });
                fire(it, &this, "start", None);
                Ok(Value::Undefined)
            },
        ))));
        recorder.as_object().borrow_mut().set("start", start);
    }
    {
        let this = recorder.clone();
        let kind = kind.clone();
        let stop = Value::Function(Rc::new(Function::Native(Box::new(
            move |it: &mut dyn NativeHost, _this: Value, _args: Vec<Value>| {
                if recorder_state(rec_id) != "recording" {
                    return Err(Error::new(
                        "InvalidStateError: the recorder is not running",
                    ));
                }
                RECORDERS.with(|r| {
                    if let Some(rec) = r.borrow_mut().get_mut(&rec_id) {
                        rec.recording = false;
                    }
                });
                let bytes = match swiftforge_capture::recording_audio(stream) {
                    Some((rate, samples)) => wav(rate, &samples),
                    None => Vec::new(),
                };
                let data = blob_value(bytes, kind.clone());
                fire(it, &this, "dataavailable", Some(("data", data)));
                fire(it, &this, "stop", None);
                Ok(Value::Undefined)
            },
        ))));
        recorder.as_object().borrow_mut().set("stop", stop);
    }
    {
        let this = recorder.clone();
        let kind = kind.clone();
        let request = Value::Function(Rc::new(Function::Native(Box::new(
            move |it: &mut dyn NativeHost, _this: Value, _args: Vec<Value>| {
                let bytes = match swiftforge_capture::recording_audio(stream) {
                    Some((rate, samples)) => wav(rate, &samples),
                    None => Vec::new(),
                };
                let data = blob_value(bytes, kind.clone());
                fire(it, &this, "dataavailable", Some(("data", data)));
                Ok(Value::Undefined)
            },
        ))));
        recorder
            .as_object()
            .borrow_mut()
            .set("requestData", request);
    }
    recorder
}

/// The recorder's `state`, read from its record.
fn recorder_state(rec_id: u64) -> &'static str {
    let running = RECORDERS.with(|r| {
        r.borrow()
            .get(&rec_id)
            .map(|rec| rec.recording)
            .unwrap_or(false)
    });
    if running {
        "recording"
    } else {
        "inactive"
    }
}

/// One event at the recorder: its `on<kind>` attribute, when the page set one.
fn fire(it: &mut dyn NativeHost, recorder: &Value, kind: &str, extra: Option<(&str, Value)>) {
    let event = Value::object();
    {
        let mut e = event.as_object().borrow_mut();
        e.class = "Event".to_string();
        e.set("type", Value::string(kind));
        e.set("target", recorder.clone());
        if let Some((name, value)) = extra {
            e.set(name, value);
        }
    }
    let attribute = match recorder.as_object().borrow().get(&format!("on{kind}")) {
        Some(Value::Function(callback)) => Value::Function(callback.clone()),
        _ => return,
    };
    let _ = it.invoke(recorder.clone(), attribute, vec![event]);
}

/// The samples as one PCM `WAVE` file: mono, 16-bit, at their own rate.
fn wav(rate: u32, samples: &[f32]) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + samples.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        let value = (sample.clamp(-1.0, 1.0) * 32767.0) as i16;
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}
