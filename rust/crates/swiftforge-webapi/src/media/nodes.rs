//! The JS surface of a node, an `AudioBuffer` and an `AudioParam`: the
//! properties and methods a page reads and calls.

use std::cell::Cell;
use std::rc::Rc;

use swiftforge_js::{Function, Value};

use super::dsp::Wave;
use super::graph::{Analyser, AudioBufferData, Graph, Kind};
use super::{native, NodeId, MIN_DECIBELS, MAX_DECIBELS};

/// An `AudioBuffer` object over `data`, registered so a source node can find it.
pub(super) fn audio_buffer_value(graph: &Rc<Graph>, data: Rc<AudioBufferData>) -> Value {
    let buffer = Value::object();
    let frames = data.channels.first().map(|c| c.len()).unwrap_or(0);
    {
        let mut o = buffer.as_object().borrow_mut();
        o.class = "AudioBuffer".to_string();
        o.set("sampleRate", Value::Number(data.sample_rate));
        o.set("length", Value::Number(frames as f64));
        o.set("numberOfChannels", Value::Number(data.channels.len() as f64));
        o.set(
            "duration",
            Value::Number(if data.sample_rate > 0.0 {
                frames as f64 / data.sample_rate
            } else {
                0.0
            }),
        );
    }
    graph
        .buffers
        .borrow_mut()
        .insert(Rc::as_ptr(match &buffer { Value::Object(o) => o, _ => unreachable!() }) as usize, data.clone());
    {
        let data = data.clone();
        buffer.as_object().borrow_mut().set(
            "getChannelData",
            native(move |_i, _t, args| {
                let index = args.first().map(|v| v.to_number() as usize).unwrap_or(0);
                let samples = data
                    .channels
                    .get(index)
                    .cloned()
                    .unwrap_or_else(|| vec![0.0; data.channels.first().map(|c| c.len()).unwrap_or(0)]);
                let array = Value::array(samples.iter().map(|s| Value::Number(f64::from(*s))).collect());
                if let Value::Object(o) = &array {
                    o.borrow_mut().class = "Float32Array".to_string();
                }
                Ok(array)
            }),
        );
    }
    buffer
}

/// A node value with the behaviour every node shares: `connect` answers the
/// destination (so `a.connect(b).connect(c)` chains), `disconnect` drops its
/// edges, and `context` is the context it came from.
pub(super) fn make_node(graph: &Rc<Graph>, id: NodeId, class: &str) -> Value {
    let node = Value::object();
    node.as_object().borrow_mut().class = class.to_string();
    graph.register(id, &node);
    {
        let graph = graph.clone();
        node.as_object().borrow_mut().set(
            "connect",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                let Some(target) = args.first() else {
                    return Ok(Value::Undefined);
                };
                if let Some(destination) = graph.id_of(target) {
                    graph.connect(id, destination);
                }
                Ok(target.clone())
            })))),
        );
    }
    {
        let graph = graph.clone();
        node.as_object().borrow_mut().set(
            "disconnect",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                graph.disconnect(id);
                Ok(Value::Undefined)
            })))),
        );
    }
    node
}

/// `OscillatorNode.type` plus `start`/`stop`. The oscillator starts at the next
/// render quantum rather than at a `when` time: parameter scheduling is absent.
pub(super) fn bind_type(graph: &Rc<Graph>, id: NodeId, node: &Value) {
    {
        let graph = graph.clone();
        node.as_object().borrow_mut().set_accessor(
            "type",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                let name = graph
                    .read_oscillator(id, |w| w)
                    .unwrap_or(Wave::Sine)
                    .name();
                Ok(Value::string(name))
            })))),
        );
    }
    {
        let graph = graph.clone();
        node.as_object().borrow_mut().set_setter(
            "type",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                if let Some(v) = args.first() {
                    let wave = Wave::from_name(&v.to_string());
                    graph.edit_oscillator(id, |w| *w = wave);
                }
                Ok(Value::Undefined)
            })))),
        );
    }
    {
        let graph = graph.clone();
        node.as_object().borrow_mut().set(
            "start",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                if let Some(Kind::Oscillator { playing, .. }) =
                    graph.nodes.borrow_mut().get_mut(id).map(|n| &mut n.kind)
                {
                    *playing = true;
                }
                Ok(Value::Undefined)
            })))),
        );
    }
    {
        let graph = graph.clone();
        node.as_object().borrow_mut().set(
            "stop",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                if let Some(Kind::Oscillator { playing, .. }) =
                    graph.nodes.borrow_mut().get_mut(id).map(|n| &mut n.kind)
                {
                    *playing = false;
                }
                Ok(Value::Undefined)
            })))),
        );
    }
}

/// An `AudioParam` over `slot`: `value` reads and writes the live number.
pub(super) fn audio_param(slot: Rc<Cell<f64>>, default: f64) -> Value {
    let param = Value::object();
    {
        let mut o = param.as_object().borrow_mut();
        o.class = "AudioParam".to_string();
        o.set("defaultValue", Value::Number(default));
        o.set("minValue", Value::Number(-3.402_823_466_385_288_6e38));
        o.set("maxValue", Value::Number(3.402_823_466_385_288_6e38));
    }
    {
        let slot = slot.clone();
        param.as_object().borrow_mut().set_accessor(
            "value",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                Ok(Value::Number(slot.get()))
            })))),
        );
    }
    {
        let slot = slot.clone();
        param.as_object().borrow_mut().set_setter(
            "value",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                if let Some(v) = args.first() {
                    slot.set(v.to_number());
                }
                Ok(Value::Undefined)
            })))),
        );
    }
    {
        let set_now = slot.clone();
        param.as_object().borrow_mut().set(
            "setValueAtTime",
            Value::Function(Rc::new(Function::Native(Box::new(
                move |_i, _t, args| {
                    if let Some(v) = args.first() {
                        set_now.set(v.to_number());
                    }
                    Ok(Value::Undefined)
                },
            )))),
        );
    }
    param
}

/// `AnalyserNode`: `fftSize`, `frequencyBinCount`, `smoothingTimeConstant` and
/// the three read methods.
pub(super) fn bind_analyser(graph: &Rc<Graph>, id: NodeId, node: &Value) {
    // The three settings are live: a page that widens the ceiling or removes
    // the smoothing changes the numbers the next read answers, instead of
    // writing to a property nothing reads.
    for (name, read, write) in [
        (
            "minDecibels",
            (|a: &Analyser| a.min_decibels) as fn(&Analyser) -> f64,
            (|a: &mut Analyser, v: f64| a.min_decibels = v) as fn(&mut Analyser, f64),
        ),
        (
            "maxDecibels",
            (|a: &Analyser| a.max_decibels) as fn(&Analyser) -> f64,
            (|a: &mut Analyser, v: f64| a.max_decibels = v) as fn(&mut Analyser, f64),
        ),
        (
            "smoothingTimeConstant",
            (|a: &Analyser| a.smoothing) as fn(&Analyser) -> f64,
            (|a: &mut Analyser, v: f64| a.smoothing = v.clamp(0.0, 1.0)) as fn(&mut Analyser, f64),
        ),
    ] {
        {
            let graph = graph.clone();
            node.as_object().borrow_mut().set_accessor(
                name,
                Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                    Ok(Value::Number(graph.read_analyser(id, read).unwrap_or(0.0)))
                })))),
            );
        }
        {
            let graph = graph.clone();
            node.as_object().borrow_mut().set_setter(
                name,
                Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                    if let Some(v) = args.first() {
                        graph.edit_analyser(id, |a| write(a, v.to_number()));
                    }
                    Ok(Value::Undefined)
                })))),
            );
        }
    }
        {
        let graph = graph.clone();
        node.as_object().borrow_mut().set_accessor(
            "fftSize",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                Ok(Value::Number(graph.fft_size(id) as f64))
            }))) ),
        );
    }
    {
        // A setter, not a data write: the getter above shadows data, and an
        // out-of-range or non-power-of-two size is ignored, as in a browser.
        let graph = graph.clone();
        node.as_object().borrow_mut().set_setter(
            "fftSize",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                if let Some(v) = args.first() {
                    graph.set_fft_size(id, v.to_number() as usize);
                }
                Ok(Value::Undefined)
            })))),
        );
    }
    {
        let graph = graph.clone();
        node.as_object().borrow_mut().set_accessor(
            "frequencyBinCount",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                Ok(Value::Number((graph.fft_size(id) / 2) as f64))
            })))),
        );
    }
    {
        let graph = graph.clone();
        node.as_object().borrow_mut().set(
            "getFloatFrequencyData",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                let bins = graph.frequency_data(id);
                if let Some(target) = args.first() {
                    write_elements(target, &bins);
                }
                Ok(Value::Undefined)
            })))),
        );
    }
    {
        let graph = graph.clone();
        node.as_object().borrow_mut().set(
            "getByteFrequencyData",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                let (floor, ceiling) = graph
                    .read_analyser(id, |a| (a.min_decibels, a.max_decibels))
                    .unwrap_or((MIN_DECIBELS, MAX_DECIBELS));
                let span = (ceiling - floor).max(1.0);
                let bins: Vec<f64> = graph
                    .frequency_data(id)
                    .iter()
                    .map(|db| (db.clamp(floor, ceiling) - floor) / span * 255.0)
                    .collect();
                if let Some(target) = args.first() {
                    write_elements(target, &bins);
                }
                Ok(Value::Undefined)
            })))),
        );
    }
    {
        let graph = graph.clone();
        node.as_object().borrow_mut().set(
            "getFloatTimeDomainData",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, args| {
                graph.run_to_now();
                let size = graph.fft_size(id);
                let samples: Vec<f64> = {
                    let nodes = graph.nodes.borrow();
                    match nodes.get(id).map(|n| &n.kind) {
                        Some(Kind::Analyser(analyser)) => {
                            let mut out = vec![0.0; size];
                            let window: Vec<f32> = analyser.window.iter().copied().collect();
                            let start = size.saturating_sub(window.len());
                            for (i, sample) in window.iter().enumerate() {
                                if start + i < size {
                                    out[start + i] = f64::from(*sample);
                                }
                            }
                            out
                        }
                        _ => vec![0.0; size],
                    }
                };
                if let Some(target) = args.first() {
                    write_elements(target, &samples);
                }
                Ok(Value::Undefined)
            })))),
        );
    }
}

/// Write `values` into the elements of a typed array or plain array, stopping
/// at its length: a shorter destination keeps its length, as a real one does.
fn write_elements(target: &Value, values: &[f64]) {
    let Value::Object(object) = target else {
        return;
    };
    let mut o = object.borrow_mut();
    let typed = o.class.starts_with("Float") || o.class.starts_with("Int") || o.class.starts_with("Uint");
    for (i, value) in values.iter().enumerate() {
        if i >= o.elements.len() {
            break;
        }
        // A float array stores the value rounded to single precision, the way
        // its own element store does.
        let stored = if typed && o.class.starts_with("Float32") {
            f64::from(*value as f32)
        } else {
            *value
        };
        o.elements[i] = Value::Number(stored);
    }
}
