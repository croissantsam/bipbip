//! The Web Animations bindings: `element.animate()` and `getAnimations()`.
//!
//! A page's keyframes and options are objects the interpreter holds; this
//! module reads them into the animation crate's plain model, where the page
//! samples them at every frame (ADR 0081). The animation object a page keeps
//! answers `playState` through a live accessor and its four methods; nothing
//! here runs page script.

use super::super::*;

use swiftforge_css::parse_value;
use swiftforge_web_animations as wa;

/// The member of a node the animation family serves, if `key` is one of its
/// own. `node` is `None` for the document, which only answers
/// `getAnimations()`.
pub(super) fn method(doc_key: usize, node: Option<NodeId>, key: &str) -> Option<Value> {
    match key {
        "animate" => Some(animate_method(doc_key, node?)),
        "getAnimations" => Some(animations_method(doc_key, node)),
        _ => None,
    }
}

/// `element.animate(keyframes, options)`: build the records and answer the
/// `Animation` object.
fn animate_method(doc_key: usize, node: NodeId) -> Value {
    native(move |_it, _this, args| {
        let keyframes = read_keyframes(args.first());
        let options = read_options(args.get(1));
        let id = wa::animate(doc_key, node, keyframes, options);
        Ok(animation_object(id))
    })
}

/// `element.getAnimations()` and `document.getAnimations()`.
fn animations_method(doc_key: usize, node: Option<NodeId>) -> Value {
    native(move |_it, _this, _args| {
        let objects = wa::animations(doc_key, node)
            .into_iter()
            .map(animation_object)
            .collect();
        Ok(Value::array(objects))
    })
}

/// One `Animation` object: a live `playState` and its four methods.
fn animation_object(id: u64) -> Value {
    let object = Value::object();
    {
        let mut o = object.as_object().borrow_mut();
        o.set_accessor(
            "playState",
            native(move |_it, _this, _args| Ok(Value::string(wa::play_state(id)))),
        );
        o.set(
            "finish",
            native(move |_it, _this, _args| {
                wa::finish(id);
                Ok(Value::Undefined)
            }),
        );
        o.set(
            "cancel",
            native(move |_it, _this, _args| {
                wa::cancel(id);
                Ok(Value::Undefined)
            }),
        );
        o.set(
            "pause",
            native(move |_it, _this, _args| {
                wa::pause(id);
                Ok(Value::Undefined)
            }),
        );
        o.set(
            "play",
            native(move |_it, _this, _args| {
                wa::play(id);
                Ok(Value::Undefined)
            }),
        );
    }
    object
}

/// A host function the interpreter can call; it needs no state of its own.
fn native<F>(f: F) -> Value
where
    F: Fn(&mut dyn swiftforge_js::NativeHost, Value, Vec<Value>) -> swiftforge_js::Result<Value>
        + 'static,
{
    Value::Function(std::rc::Rc::new(swiftforge_js::Function::Native(
        Box::new(f),
    )))
}

/// Read a keyframe list: an array of objects (or one object), each naming
/// declarations and optionally its offset. Missing offsets spread evenly, as
/// the standard says.
fn read_keyframes(value: Option<&Value>) -> Vec<wa::Keyframe> {
    let mut frames: Vec<Vec<(String, swiftforge_css::Value)>> = Vec::new();
    let mut offsets: Vec<Option<f32>> = Vec::new();
    let items = match value {
        Some(Value::Object(o)) if o.borrow().is_array => o.borrow().elements.clone(),
        Some(other) => vec![other.clone()],
        None => Vec::new(),
    };
    for item in &items {
        let Some(Value::Object(o)) = Some(item) else {
            continue;
        };
        let (values, offset) = {
            let o = o.borrow();
            let offset = o.get("offset").map(|v| v.to_string().parse::<f32>().unwrap_or(0.0));
            let mut values = Vec::new();
            for key in o.ordered().into_iter().map(|(k, _)| k) {
                if key == "offset" || key == "easing" || key == "composite" {
                    continue;
                }
                let Some(v) = o.get(&key).cloned() else {
                    continue;
                };
                let text = v.to_string();
                if let Some(parsed) = parse_value(&text) {
                    values.push((key, parsed));
                }
            }
            (values, offset)
        };
        frames.push(values);
        offsets.push(offset);
    }
    // The standard's offset rules: a named offset is its own; the first frame
    // is 0, the last is 1, and the ones between spread over what is left.
    let count = frames.len();
    let mut result = Vec::with_capacity(count);
    let mut last = 0.0f32;
    for (i, values) in frames.into_iter().enumerate() {
        let offset = match offsets[i] {
            Some(n) => n.clamp(0.0, 1.0),
            None if i == 0 => 0.0,
            None if i + 1 == count => 1.0,
            None => last,
        };
        last = offset;
        result.push(wa::Keyframe { offset, values });
    }
    result
}

/// Read the timing: a number is the duration, an object names the rest.
fn read_options(value: Option<&Value>) -> wa::Options {
    let mut options = wa::Options::default();
    let Some(value) = value else {
        return options;
    };
    if let Value::Number(ms) = value {
        options.duration = *ms as f32;
        return options;
    }
    let Value::Object(o) = value else {
        return options;
    };
    let o = o.borrow();
    let number = |key: &str| o.get(key).map(|v| v.to_string().parse::<f32>().unwrap_or(0.0));
    if let Some(duration) = number("duration") {
        options.duration = duration;
    }
    if let Some(delay) = number("delay") {
        options.delay = delay;
    }
    if let Some(iterations) = number("iterations") {
        options.iterations = iterations;
    }
    if let Some(fill) = o.get("fill") {
        options.fill = match fill.to_string().as_str() {
            "forwards" => wa::Fill::Forwards,
            "backwards" => wa::Fill::Backwards,
            "both" => wa::Fill::Both,
            _ => wa::Fill::None,
        };
    }
    if let Some(easing) = o.get("easing") {
        let easing = easing.to_string();
        options.easing = (!easing.is_empty()).then_some(easing);
    }
    options
}
