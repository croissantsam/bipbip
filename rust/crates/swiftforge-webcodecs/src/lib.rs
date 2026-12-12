//! WebCodecs: `VideoDecoder`, `EncodedVideoChunk` and `VideoFrame`.
//!
//! A page builds a decoder from a codec string and the configuration record its
//! container carries, hands it encoded chunks, and receives decoded frames. The
//! picture is the platform decoder's (`swiftforge-video-decode`), the same one
//! the element uses, so no second decoder and no second pixel format appear.
//!
//! What this slice does, and only this:
//!
//! - `new VideoDecoder({ output, error })`, `configure`, `decode`, `flush`,
//!   `close`, `decodeQueueSize` and `state`.
//! - `new EncodedVideoChunk({ type, timestamp, data })`, with its `type`,
//!   `timestamp`, `byteLength` and `duration`.
//! - `VideoFrame` with `codedWidth`/`codedHeight`, `displayWidth`/`displayHeight`,
//!   `format`, `timestamp`, `duration`, `allocationSize()`, `copyTo()` and
//!   `close()`. A frame is also a canvas `drawImage` source: `frame_pixels`
//!   hands its pixels over, so a page paints what a captured track gave it.
//!
//! Hours and seconds are not mixed: WebCodecs timestamps are microseconds,
//! exactly as the page passed them.
//!
//! Limits, reported here rather than hidden: the output callback runs inside
//! `decode`, not on a decoder queue thread, so `flush` has nothing to wait for
//! and answers an already-settled promise; there is no `VideoEncoder`, no
//! `AudioDecoder`/`AudioEncoder`, no `VideoFrame` constructor from an image or a
//! canvas, and no `copyTo` options for a cropped or resized copy.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use swiftforge_js::{Error, Function, Interpreter, Value};
use swiftforge_media_codec::mp4::{self, Codec, VideoTrack};
use swiftforge_video_decode::{Decoder, Frame};

thread_local! {
    /// The encoded chunks a page made, keyed by the number on the object.
    static CHUNKS: RefCell<HashMap<u64, Vec<u8>>> = RefCell::new(HashMap::new());
    /// The decoded pictures a page holds, keyed the same way. `close()` drops
    /// one, which is what a page that decodes in a loop must do.
    static FRAMES: RefCell<HashMap<u64, Frame>> = RefCell::new(HashMap::new());
    /// The configured decoders, one platform session each.
    static DECODERS: RefCell<HashMap<u64, Decoder>> = RefCell::new(HashMap::new());
    static NEXT: Cell<u64> = const { Cell::new(1) };
}

/// Install `VideoDecoder`, `EncodedVideoChunk` and `VideoFrame` as globals.
pub fn install(global: &swiftforge_js::runtime::Env) {
    let decoder_ctor = Value::Function(Rc::new(Function::Native(Box::new(
        |_it: &mut dyn swiftforge_js::runtime::native::NativeHost, _this: Value, args: Vec<Value>| {
            Ok(build_decoder(args.first()))
        },
    ))));
    global
        .borrow_mut()
        .define("VideoDecoder".to_string(), decoder_ctor);

    let chunk_ctor = Value::Function(Rc::new(Function::Native(Box::new(
        |_it: &mut dyn swiftforge_js::runtime::native::NativeHost, _this: Value, args: Vec<Value>| args
            .first()
            .ok_or_else(|| Error::new("TypeError: EncodedVideoChunk needs an init object"))
            .and_then(build_chunk),
    ))));
    global
        .borrow_mut()
        .define("EncodedVideoChunk".to_string(), chunk_ctor);
}

fn next_id() -> u64 {
    NEXT.with(|n| {
        let id = n.get();
        n.set(id + 1);
        id
    })
}

/// One field of a page's options object.
fn field(object: Option<&Value>, name: &str) -> Option<Value> {
    match object {
        Some(Value::Object(o)) => o.borrow().get(name).cloned(),
        _ => None,
    }
}

/// The bytes of an `ArrayBuffer`, a byte typed array or an array of numbers.
fn bytes_of(value: Option<&Value>) -> Option<Vec<u8>> {
    let Value::Object(object) = value? else {
        return None;
    };
    let object = object.borrow();
    match object.class.as_str() {
        "Uint8Array" | "Uint8ClampedArray" | "Int8Array" | "ArrayBuffer" => {
            Some(object.elements.iter().map(|v| v.to_number() as u8).collect())
        }
        _ => None,
    }
}

/// The codec a `codecs=` token or a `codec:` string names.
fn codec_of(name: &str) -> Option<Codec> {
    let name = name.trim().trim_matches('"').to_ascii_lowercase();
    if name.starts_with("avc1") || name.starts_with("avc3") {
        Some(Codec::H264)
    } else if name.starts_with("hvc1") || name.starts_with("hev1") {
        Some(Codec::Hevc)
    } else if name == "vp8" || name.starts_with("vp08") {
        Some(Codec::Vp8)
    } else if name.starts_with("vp09") || name.starts_with("vp9") {
        Some(Codec::Vp9)
    } else if name.starts_with("av01") {
        Some(Codec::Av1)
    } else {
        None
    }
}

/// `new EncodedVideoChunk({ type, timestamp, duration, data })`.
fn build_chunk(init: &Value) -> swiftforge_js::Result<Value> {
    let data = bytes_of(Some(init))
        .or_else(|| bytes_of(field(Some(init), "data").as_ref()))
        .ok_or_else(|| Error::new("TypeError: EncodedVideoChunk needs a data buffer"))?;
    if data.is_empty() {
        return Err(Error::new("TypeError: an EncodedVideoChunk needs bytes"));
    }
    let kind = field(Some(init), "type")
        .map(|v| v.to_string())
        .unwrap_or_default();
    if kind != "key" && kind != "delta" {
        return Err(Error::new(
            "TypeError: an EncodedVideoChunk is type 'key' or 'delta'",
        ));
    }
    let timestamp = field(Some(init), "timestamp")
        .map(|v| v.to_number())
        .unwrap_or(0.0);
    let duration = field(Some(init), "duration")
        .map(|v| v.to_number())
        .unwrap_or(0.0);
    let id = next_id();
    CHUNKS.with(|c| c.borrow_mut().insert(id, data));
    let chunk = Value::object();
    {
        let mut o = chunk.as_object().borrow_mut();
        o.class = "EncodedVideoChunk".to_string();
        o.set("__sfChunk", Value::Number(id as f64));
        o.set("type", Value::string(kind));
        o.set("timestamp", Value::Number(timestamp));
        o.set("duration", Value::Number(duration));
        o.set(
            "byteLength",
            Value::Number(CHUNKS.with(|c| c.borrow().get(&id).map_or(0, |b| b.len())) as f64),
        );
    }
    Ok(chunk)
}

/// `new VideoDecoder({ output, error })`.
fn build_decoder(init: Option<&Value>) -> Value {
    let id = next_id();
    let decoder = Value::object();
    {
        let mut o = decoder.as_object().borrow_mut();
        o.class = "VideoDecoder".to_string();
        o.set("__sfDecoder", Value::Number(id as f64));
        o.set("__sfOutput", field(init, "output").unwrap_or(Value::Null));
        o.set("__sfError", field(init, "error").unwrap_or(Value::Null));
        o.set("state", Value::string("unconfigured"));
        o.set("decodeQueueSize", Value::Number(0.0));
    }

    let for_configure = decoder.clone();
    let configure = Value::Function(Rc::new(Function::Native(Box::new(
        move |_it: &mut dyn swiftforge_js::runtime::native::NativeHost, _this: Value, args: Vec<Value>| {
            let config = args
                .first()
                .ok_or_else(|| Error::new("TypeError: configure needs a config object"))?;
            let track = decoder_config(config)?;
            let platform = Decoder::new(&track).map_err(|why| Error::new(&why))?;
            DECODERS.with(|d| d.borrow_mut().insert(id, platform));
            for_configure
                .as_object()
                .borrow_mut()
                .set("state", Value::string("configured"));
            Ok(Value::Undefined)
        },
    ))));
    decoder.as_object().borrow_mut().set("configure", configure);

    let for_decode = decoder.clone();
    let decode = Value::Function(Rc::new(Function::Native(Box::new(
        move |it: &mut dyn swiftforge_js::runtime::native::NativeHost, _this: Value, args: Vec<Value>| {
            let chunk = args
                .first()
                .ok_or_else(|| Error::new("TypeError: decode needs an EncodedVideoChunk"))?;
            let chunk_id = field(Some(chunk), "__sfChunk")
                .map(|v| v.to_number() as u64)
                .ok_or_else(|| Error::new("TypeError: decode needs an EncodedVideoChunk"))?;
            // The bytes leave the registry here, so a long playback that makes
            // one chunk per picture holds only the chunk in hand. A chunk is
            // decoded once; its `byteLength` stays readable afterwards.
            let Some(bytes) = CHUNKS.with(|c| c.borrow_mut().remove(&chunk_id)) else {
                return Err(Error::new(
                    "TypeError: the chunk was already decoded; its bytes are released",
                ));
            };
            let mut picture = None;
            let result = DECODERS.with(|d| {
                let mut decoders = d.borrow_mut();
                match decoders.get_mut(&id) {
                    Some(decoder) => match decoder.decode(&bytes) {
                        Ok(frame) => {
                            picture = frame;
                            Ok(())
                        }
                        Err(why) => Err(why),
                    },
                    None => Err("the decoder is not configured".to_string()),
                }
            });
            if let Err(why) = result {
                return refuse(it, &for_decode, &why);
            }
            if let Some(frame) = picture {
                let timestamp = field(Some(chunk), "timestamp")
                    .map(|v| v.to_number())
                    .unwrap_or(0.0);
                let value = video_frame_value(&frame, timestamp);
                if let Some(callback @ Value::Function(_)) =
                    field(Some(&for_decode), "__sfOutput")
                {
                    it.invoke(Value::Undefined, callback, vec![value])?;
                }
            }
            Ok(Value::Undefined)
        },
    ))));
    decoder.as_object().borrow_mut().set("decode", decode);

    let for_flush = decoder.clone();
    let flush = Value::Function(Rc::new(Function::Native(Box::new(
        move |it: &mut dyn swiftforge_js::runtime::native::NativeHost, _this: Value, _args: Vec<Value>| {
            let promise = it.new_promise();
            it.resolve_promise(promise.clone(), Value::Undefined)?;
            Ok(Value::Promise(promise))
        },
    ))));
    decoder.as_object().borrow_mut().set("flush", flush);

    let for_close = decoder.clone();
    let close = Value::Function(Rc::new(Function::Native(Box::new(
        move |_it: &mut dyn swiftforge_js::runtime::native::NativeHost, _this: Value, _args: Vec<Value>| {
            DECODERS.with(|d| d.borrow_mut().remove(&id));
            for_close
                .as_object()
                .borrow_mut()
                .set("state", Value::string("closed"));
            Ok(Value::Undefined)
        },
    ))));
    decoder.as_object().borrow_mut().set("close", close);
    decoder
}

/// The `VideoTrack` a `VideoDecoderConfig` names: the codec, its size, and the
/// `description` record a container would carry (`avcC`, `hvcC`, `av1C`).
fn decoder_config(config: &Value) -> swiftforge_js::Result<VideoTrack> {
    let codec_name = field(Some(config), "codec")
        .map(|v| v.to_string())
        .unwrap_or_default();
    let Some(codec) = codec_of(&codec_name) else {
        return Err(Error::new(&format!(
            "NotSupportedError: {codec_name} is not a codec this engine names"
        )));
    };
    if !swiftforge_video_decode::is_supported(codec) {
        return Err(Error::new(&format!(
            "NotSupportedError: {} decoding is not available on this machine",
            codec.name()
        )));
    }
    let description = bytes_of(field(Some(config), "description").as_ref()).unwrap_or_default();
    let (config_record, parameter_sets, nal_length_size) = match codec {
        Codec::H264 => {
            let (sets, length) = mp4::read_avcc(&description);
            (description, sets, length)
        }
        Codec::Hevc => (description.clone(), mp4::read_hvcc(&description), 4),
        _ => (description, Vec::new(), 4),
    };
    let number = |name: &str| {
        field(Some(config), name)
            .map(|v| v.to_number())
            .filter(|n| n.is_finite() && *n > 0.0)
            .unwrap_or(0.0) as u32
    };
    Ok(VideoTrack {
        codec,
        width: number("codedWidth"),
        height: number("codedHeight"),
        duration: 0.0,
        config: config_record,
        parameter_sets,
        nal_length_size,
        samples: Vec::new(),
    })
}

/// Tell the page the decoder failed: close it and call its `error` handler, the
/// way a browser does, instead of throwing from `decode`.
fn refuse(
    it: &mut dyn swiftforge_js::runtime::native::NativeHost,
    decoder: &Value,
    why: &str,
) -> swiftforge_js::Result<Value> {
    let id = field(Some(decoder), "__sfDecoder").map(|v| v.to_number() as u64);
    if let Some(id) = id {
        DECODERS.with(|d| d.borrow_mut().remove(&id));
    }
    {
        let mut o = decoder.as_object().borrow_mut();
        o.set("state", Value::string("closed"));
    }
    let error = dom_exception("EncodingError", why);
    if let Some(callback @ Value::Function(_)) = field(Some(decoder), "__sfError") {
        it.invoke(Value::Undefined, callback, vec![error])?;
    }
    Ok(Value::Undefined)
}

/// The pixels of a `VideoFrame` value the page holds: `(width, height, straight
/// RGBA)`, or `None` when the value is not a frame or the page closed it.
///
/// A canvas `drawImage(frame)` reads a frame through this, so the pixels stay in
/// WebCodecs and the canvas crate never names a `VideoFrame`.
pub fn frame_pixels(value: &Value) -> Option<(u32, u32, Vec<u8>)> {
    let Value::Object(o) = value else { return None };
    let id = match o.borrow().get("__sfFrame")? {
        Value::Number(n) => *n as u64,
        _ => return None,
    };
    FRAMES.with(|frames| {
        let frames = frames.borrow();
        let frame = frames.get(&id)?;
        Some((frame.width, frame.height, frame.rgba.clone()))
    })
}

/// The `VideoFrame` object for one decoded picture, at `timestamp_us`. The
/// capture family builds the same object for a frame it hands to a reader.
pub fn video_frame_value(frame: &Frame, timestamp_us: f64) -> Value {
    let id = next_id();
    FRAMES.with(|f| f.borrow_mut().insert(id, frame.clone()));
    let value = Value::object();
    {
        let mut o = value.as_object().borrow_mut();
        o.class = "VideoFrame".to_string();
        o.set("__sfFrame", Value::Number(id as f64));
        o.set("format", Value::string("RGBA"));
        o.set("codedWidth", Value::Number(f64::from(frame.width)));
        o.set("codedHeight", Value::Number(f64::from(frame.height)));
        o.set("displayWidth", Value::Number(f64::from(frame.width)));
        o.set("displayHeight", Value::Number(f64::from(frame.height)));
        o.set("timestamp", Value::Number(timestamp_us));
        o.set("duration", Value::Null);
    }

    let size = (frame.width as usize * frame.height as usize * 4) as f64;
    let allocation = Value::Function(Rc::new(Function::Native(Box::new(
        move |_it: &mut dyn swiftforge_js::runtime::native::NativeHost, _this: Value, _args: Vec<Value>| {
            Ok(Value::Number(size))
        },
    ))));
    value.as_object().borrow_mut().set("allocationSize", allocation);

    let copy = Value::Function(Rc::new(Function::Native(Box::new(
        move |it: &mut dyn swiftforge_js::runtime::native::NativeHost, _this: Value, args: Vec<Value>| {
            let promise = it.new_promise();
            let Some(mut target) = args.first().and_then(|v| match v {
                Value::Object(o) => Some(o.clone()),
                _ => None,
            }) else {
                it.reject_promise(
                    promise.clone(),
                    dom_exception("TypeError", "copyTo needs a destination buffer"),
                )?;
                return Ok(Value::Promise(promise));
            };
            let copied = FRAMES.with(|f| f.borrow().get(&id).map(|frame| frame.rgba.clone()));
            let Some(mut rgba) = copied else {
                it.reject_promise(
                    promise.clone(),
                    dom_exception("InvalidStateError", "the frame was closed"),
                )?;
                return Ok(Value::Promise(promise));
            };
            {
                let mut dest = target.borrow_mut();
                if dest.elements.len() < rgba.len() {
                    drop(dest);
                    it.reject_promise(
                        promise.clone(),
                        dom_exception("TypeError", "the destination buffer is too small"),
                    )?;
                    return Ok(Value::Promise(promise));
                }
                for (slot, byte) in dest.elements.iter_mut().zip(rgba.drain(..)) {
                    *slot = Value::Number(f64::from(byte));
                }
            }
            it.resolve_promise(promise.clone(), Value::Undefined)?;
            Ok(Value::Promise(promise))
        },
    ))));
    value.as_object().borrow_mut().set("copyTo", copy);

    let close = Value::Function(Rc::new(Function::Native(Box::new(
        move |_it: &mut dyn swiftforge_js::runtime::native::NativeHost, _this: Value, _args: Vec<Value>| {
            FRAMES.with(|f| f.borrow_mut().remove(&id));
            Ok(Value::Undefined)
        },
    ))));
    value.as_object().borrow_mut().set("close", close);
    value
}

fn dom_exception(name: &str, message: &str) -> Value {
    let error = Value::object();
    {
        let mut e = error.as_object().borrow_mut();
        e.class = "DOMException".to_string();
        e.set("name", Value::string(name));
        e.set("message", Value::string(message));
    }
    error
}
