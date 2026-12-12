//! The `AudioContext` object a page gets: its clock, its `destination`, its node
//! factories and `decodeAudioData`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use swiftforge_js::{Function, Value};

use crate::Host;

use super::dsp::Wave;
use super::graph::{Analyser, AudioBufferData, Graph, Kind};
use super::nodes::{audio_buffer_value, audio_param, bind_analyser, bind_type, make_node};
use super::{native, SAMPLE_RATE};

/// One `AudioContext` object, with its `destination` and node factories.
pub(super) fn build_context(host: &Rc<dyn Host>) -> Value {
    let graph = Rc::new(Graph::new(host.clone()));
    crate::register(&graph);
    let context = Value::object();
    {
        let mut o = context.as_object().borrow_mut();
        o.class = "AudioContext".to_string();
        o.set("sampleRate", Value::Number(SAMPLE_RATE));
    }
    {
        let graph = graph.clone();
        context.as_object().borrow_mut().set_accessor(
            "currentTime",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                Ok(Value::Number(graph.current_time()))
            })))),
        );
    }
    {
        let graph = graph.clone();
        context.as_object().borrow_mut().set_accessor(
            "state",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                Ok(Value::string(if graph.running.get() {
                    "running"
                } else {
                    "suspended"
                }))
            })))),
        );
    }
    for (name, running) in [("resume", true), ("suspend", false)] {
        let graph = graph.clone();
        context.as_object().borrow_mut().set(
            name,
            Value::Function(Rc::new(Function::Native(Box::new(
                move |_i, _t, _a| {
                    graph.running.set(running);
                    // A resumed context renders from where it stopped by
                    // anchoring the clock to the frames already produced.
                    if running {
                        let elapsed = graph.rendered.get() as f64 * 1000.0 / SAMPLE_RATE;
                        graph.started_ms.set(graph.now_ms() - elapsed);
                    }
                    Ok(Value::Undefined)
                },
            )))),
        );
    }
    {
        let graph = graph.clone();
        context.as_object().borrow_mut().set(
            "close",
            Value::Function(Rc::new(Function::Native(Box::new(move |_i, _t, _a| {
                graph.running.set(false);
                Ok(Value::Undefined)
            })))),
        );
    }

    // The destination is a node like any other, so `analyser.connect(destination)`
    // and `destination.connect(...)` behave.
    let destination = make_node(&graph, 0, "AudioDestinationNode");
    context
        .as_object()
        .borrow_mut()
        .set("destination", destination);

    {
        let graph = graph.clone();
        context.as_object().borrow_mut().set(
            "createOscillator",
            Value::Function(Rc::new(Function::Native(Box::new(
                move |_i, _t, _a| {
                    let frequency = Rc::new(Cell::new(440.0));
                    let id = graph.add(Kind::Oscillator {
                        wave: Cell::new(Wave::Sine),
                        frequency: frequency.clone(),
                        phase: 0.0,
                        playing: false,
                    });
                    let node = make_node(&graph, id, "OscillatorNode");
                    node.as_object()
                        .borrow_mut()
                        .set("frequency", audio_param(frequency, 440.0));
                    bind_type(&graph, id, &node);
                    Ok(node)
                },
            )))),
        );
    }
    {
        let graph = graph.clone();
        context.as_object().borrow_mut().set(
            "createGain",
            Value::Function(Rc::new(Function::Native(Box::new(
                move |_i, _t, _a| {
                    let level = Rc::new(Cell::new(1.0));
                    let id = graph.add(Kind::Gain {
                        gain: level.clone(),
                    });
                    let node = make_node(&graph, id, "GainNode");
                    node.as_object()
                        .borrow_mut()
                        .set("gain", audio_param(level, 1.0));
                    Ok(node)
                },
            )))),
        );
    }
    {
        let graph = graph.clone();
        context.as_object().borrow_mut().set(
            "createAnalyser",
            Value::Function(Rc::new(Function::Native(Box::new(
                move |_i, _t, _a| {
                    let id = graph.add(Kind::Analyser(Analyser::new()));
                    let node = make_node(&graph, id, "AnalyserNode");
                    bind_analyser(&graph, id, &node);
                    Ok(node)
                },
            )))),
        );
    }
    {
        // `decodeAudioData` decodes PCM WAVE into an `AudioBuffer`. A format the
        // engine cannot decode rejects the promise instead of answering
        // silence, which a page would read as a clip that played.
        let graph = graph.clone();
        context.as_object().borrow_mut().set(
            "decodeAudioData",
            native(move |it, _t, args| {
                let promise = it.new_promise();
                let bytes = args.first().map(|v| v.to_string()).unwrap_or_default();
                let decoded = swiftforge_media_codec::wav::decode(string_bytes(&bytes)).map(|w| {
                    let channels = vec![w.samples];
                    Rc::new(AudioBufferData {
                        sample_rate: f64::from(w.sample_rate),
                        channels,
                    })
                });
                match decoded {
                    Some(data) => {
                        let buffer = audio_buffer_value(&graph, data);
                        it.resolve_promise(promise.clone(), buffer)?;
                    }
                    None => {
                        it.reject_promise(
                            promise.clone(),
                            Value::string("the bytes are not PCM WAVE audio".to_string()),
                        )?;
                    }
                }
                Ok(Value::Promise(promise))
            }),
        );
    }
    {
        let graph = graph.clone();
        context.as_object().borrow_mut().set(
            "createBuffer",
            native(move |_i, _t, args| {
                let channels = args.first().map(|v| v.to_number() as usize).unwrap_or(1).max(1);
                let length = args.get(1).map(|v| v.to_number() as usize).unwrap_or(0);
                let rate = args.get(2).map(|v| v.to_number()).unwrap_or(SAMPLE_RATE);
                let rate = if rate > 0.0 { rate } else { SAMPLE_RATE };
                let data = Rc::new(AudioBufferData {
                    sample_rate: rate,
                    channels: vec![vec![0.0; length]; channels],
                });
                Ok(audio_buffer_value(&graph, data))
            }),
        );
    }
    {
        let graph = graph.clone();
        context.as_object().borrow_mut().set(
            "createBufferSource",
            native(move |_i, _t, _a| {
                let data = Rc::new(RefCell::new(None));
                let playing = Rc::new(Cell::new(false));
                let id = graph.add(Kind::Buffer {
                    data: data.clone(),
                    cursor: 0.0,
                    playing: playing.clone(),
                });
                let node = make_node(&graph, id, "AudioBufferSourceNode");
                {
                    let graph = graph.clone();
                    let data = data.clone();
                    node.as_object().borrow_mut().set_setter(
                        "buffer",
                        native(move |_it, _t, args| {
                            let buffer = args.first().and_then(|v| match v {
                                Value::Object(o) => graph
                                    .buffers
                                    .borrow()
                                    .get(&(Rc::as_ptr(o) as usize))
                                    .cloned(),
                                _ => None,
                            });
                            *data.borrow_mut() = buffer;
                            if let Some(Kind::Buffer { cursor, .. }) =
                                graph.nodes.borrow_mut().get_mut(id).map(|n| &mut n.kind)
                            {
                                *cursor = 0.0;
                            }
                            Ok(Value::Undefined)
                        }),
                    );
                }
                {
                    let playing = playing.clone();
                    node.as_object().borrow_mut().set(
                        "start",
                        native(move |_i, _t, _a| {
                            playing.set(true);
                            Ok(Value::Undefined)
                        }),
                    );
                }
                {
                    let playing = playing.clone();
                    node.as_object().borrow_mut().set(
                        "stop",
                        native(move |_i, _t, _a| {
                            playing.set(false);
                            Ok(Value::Undefined)
                        }),
                    );
                }
                Ok(node)
            }),
        );
    }
    context
}
/// The bytes of a JS string as a byte array: `decodeAudioData` takes an
/// `ArrayBuffer` here as a string of its bytes, so a page and a test pass the
/// same thing.
fn string_bytes(text: &str) -> &[u8] {
    text.as_bytes()
}
