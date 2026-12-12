//! `Blob`: bytes a page holds, and the readers that take them back out.
//!
//! A recorder hands its output to the page as bytes, so the page needs an
//! object that keeps them: `size`, `type`, `text()`, `arrayBuffer()` and
//! `slice()`. Nothing here is fetched or decoded — the bytes are the ones the
//! caller put in.
//!
//! Limits, named rather than hidden: a blob lives in memory, so a part list
//! over [`MAX_BLOB_BYTES`] is refused with a `RangeError` instead of taking the
//! process down; there is no `File`, no `URL.createObjectURL` and no
//! `FileReader`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use swiftforge_js::{Error, Function, NativeHost, Value};

/// The largest blob this engine keeps: 64 MiB.
pub const MAX_BLOB_BYTES: usize = 64 * 1024 * 1024;

thread_local! {
    /// Each blob's bytes and type, keyed by the number on the object.
    static BLOBS: RefCell<HashMap<u64, (Vec<u8>, String)>> = RefCell::new(HashMap::new());
    static NEXT: Cell<u64> = const { Cell::new(1) };
}

/// Install `Blob` as a global.
pub fn install(global: &swiftforge_js::runtime::Env) {
    let ctor = Value::Function(Rc::new(Function::Native(Box::new(
        |_it: &mut dyn NativeHost, _this: Value, args: Vec<Value>| {
            let mut bytes = Vec::new();
            if let Some(Value::Object(parts)) = args.first() {
                for part in parts.borrow().elements.clone() {
                    bytes.extend(part_bytes(&part)?);
                    if bytes.len() > MAX_BLOB_BYTES {
                        return Err(Error::new("RangeError: the blob is too large"));
                    }
                }
            }
            let kind = match args.get(1) {
                Some(Value::Object(options)) => options
                    .borrow()
                    .get("type")
                    .map(|v| v.to_string().to_ascii_lowercase())
                    .unwrap_or_default(),
                _ => String::new(),
            };
            Ok(blob_value(bytes, kind))
        },
    ))));
    global
        .borrow_mut()
        .define("Blob".to_string(), ctor);
}

/// The bytes one part of a blob names: a string, an `ArrayBuffer` or a view.
fn part_bytes(part: &Value) -> Result<Vec<u8>, Error> {
    match part {
        Value::String(text) => Ok(text.as_bytes().to_vec()),
        Value::Object(o) => {
            let o = o.borrow();
            if o.elements.is_empty() && o.class == "Blob" {
                let id = o.get("__sfBlob").map(|v| v.to_number() as u64);
                return match id.and_then(|id| BLOBS.with(|b| b.borrow().get(&id).cloned())) {
                    Some((bytes, _)) => Ok(bytes),
                    None => Ok(Vec::new()),
                };
            }
            Ok(o.elements
                .iter()
                .map(|v| v.to_number().clamp(0.0, 255.0) as u8)
                .collect())
        }
        _ => Err(Error::new(
            "TypeError: a blob part must be a string, an ArrayBuffer or a view",
        )),
    }
}

/// One `Blob` object over `bytes`, with the type the page wrote.
pub(crate) fn blob_value(bytes: Vec<u8>, kind: String) -> Value {
    let id = NEXT.with(|n| {
        let id = n.get();
        n.set(id + 1);
        id
    });
    let size = bytes.len();
    BLOBS.with(|b| {
        b.borrow_mut().insert(id, (bytes, kind.clone()));
    });
    let blob = Value::object();
    {
        let mut o = blob.as_object().borrow_mut();
        o.class = "Blob".to_string();
        o.set("__sfBlob", Value::Number(id as f64));
        o.set("size", Value::Number(size as f64));
        o.set("type", Value::string(kind));
    }
    {
        let text = Value::Function(Rc::new(Function::Native(Box::new(
            move |it: &mut dyn NativeHost, _this: Value, _args: Vec<Value>| {
                let promise = it.new_promise();
                let bytes = blob_bytes(id);
                it.resolve_promise(
                    promise.clone(),
                    Value::string(String::from_utf8_lossy(&bytes).to_string()),
                )?;
                Ok(Value::Promise(promise))
            },
        ))));
        blob.as_object().borrow_mut().set("text", text);
    }
    {
        let buffer = Value::Function(Rc::new(Function::Native(Box::new(
            move |it: &mut dyn NativeHost, _this: Value, _args: Vec<Value>| {
                let promise = it.new_promise();
                it.resolve_promise(promise.clone(), array_buffer(&blob_bytes(id)))?;
                Ok(Value::Promise(promise))
            },
        ))));
        blob.as_object().borrow_mut().set("arrayBuffer", buffer);
    }
    {
        let slice = Value::Function(Rc::new(Function::Native(Box::new(
            move |_it: &mut dyn NativeHost, _this: Value, args: Vec<Value>| {
                let bytes = blob_bytes(id);
                let len = bytes.len() as i64;
                let mut start = args.first().map(|v| v.to_number() as i64).unwrap_or(0);
                if start < 0 {
                    start = (len + start).max(0);
                }
                let mut end = args.get(1).map(|v| v.to_number() as i64).unwrap_or(len);
                if end < 0 {
                    end = (len + end).max(0);
                }
                let start = start.min(len) as usize;
                let end = end.min(len).max(start as i64) as usize;
                let kind = match args.get(2) {
                    Some(Value::Undefined) | None => String::new(),
                    Some(v) => v.to_string().to_ascii_lowercase(),
                };
                Ok(blob_value(bytes[start..end].to_vec(), kind))
            },
        ))));
        blob.as_object().borrow_mut().set("slice", slice);
    }
    blob
}

/// A blob's bytes, or an empty list when the page already dropped it.
fn blob_bytes(id: u64) -> Vec<u8> {
    BLOBS.with(|b| {
        b.borrow()
            .get(&id)
            .map(|(bytes, _)| bytes.clone())
            .unwrap_or_default()
    })
}

/// A byte array in the shape the runtime's `ArrayBuffer` takes.
fn array_buffer(bytes: &[u8]) -> Value {
    let buffer = Value::array(
        bytes
            .iter()
            .map(|b| Value::Number(f64::from(*b)))
            .collect(),
    );
    {
        let mut o = buffer.as_object().borrow_mut();
        o.class = "ArrayBuffer".to_string();
        // Bytes live in `elements`, and an ArrayBuffer is not an array.
        o.is_array = false;
        o.set("byteLength", Value::Number(bytes.len() as f64));
    }
    buffer
}
