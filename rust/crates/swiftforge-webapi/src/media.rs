//! Web Audio: the oscillator → gain → analyser graph, rendered sample by sample.
//!
//! What is real: the graph is rendered at the context's sample rate from the
//! host's virtual clock, so an `AnalyserNode` answers the spectrum of what its
//! inputs actually produced, and an oscillator's peak sits in the bin that
//! holds its frequency. `swiftforge-webapi/tests/webaudio.rs` pins that.
//!
//! What is absent, and stays absent rather than faked: there is no output
//! device (a renderer process cannot open one — ADR 0010), so samples reach the
//! graph's analysers and stop there; the mix is mono; parameter automation is
//! not scheduled, so `setValueAtTime` sets the value now and the ramp methods
//! are missing rather than silently ignored; `MediaElementSource` and the
//! panner/convolver nodes do not exist.
//!
//! `decodeAudioData` decodes PCM WAVE (`media/wav.rs`), and a
//! `AudioBufferSourceNode` plays that buffer through the same graph, so a page
//! can schedule a clip and measure it at an analyser. A `<video>`/`<audio>`
//! element is `media/element.rs`; it decodes MJPEG AVI and PCM WAVE too.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use swiftforge_js::{Function, Interpreter, Object, Value};

use crate::context::WebState;

mod avi;
mod dsp;
pub(crate) mod element;
mod wav;

use dsp::Wave;

/// The rate every context runs at, in Hz.
const SAMPLE_RATE: f64 = 44100.0;

/// Frames one render pass produces, the spec's render quantum.
const QUANTUM: usize = 128;

/// The default `AnalyserNode.fftSize`.
const DEFAULT_FFT: usize = 2048;

type NodeId = usize;

/// One vertex of the graph. Edges live in `inputs`, and rendering pulls from a
/// node's inputs, so a cycle contributes silence instead of hanging.
struct Node {
    kind: Kind,
    inputs: Vec<NodeId>,
}

enum Kind {
    Destination,
    Oscillator {
        wave: Cell<Wave>,
        frequency: Rc<Cell<f64>>,
        /// Turns (`0.0..1.0`) consumed so far, so a block continues the last.
        phase: f64,
        playing: bool,
    },
    Gain {
        gain: Rc<Cell<f64>>,
    },
    /// An `AudioBufferSourceNode`: its samples, the read position in them, and
    /// whether `start` has been called.
    Buffer {
        data: Rc<RefCell<Option<Rc<AudioBufferData>>>>,
        /// Read position in samples of the buffer.
        cursor: f64,
        playing: Rc<Cell<bool>>,
    },
    Analyser(Analyser),
}

/// The samples of one `AudioBuffer`, mono (the graph's mix) plus the channels
/// the page reads through `getChannelData`.
struct AudioBufferData {
    sample_rate: f64,
    channels: Vec<Vec<f32>>,
}

/// The last `fft` samples an analyser received, the magnitudes it answered last
/// time (the smoothing constant blends the two), and the dB floor and ceiling
/// its readings are clamped to — the values `minDecibels`/`maxDecibels` carry.
struct Analyser {
    fft: usize,
    smoothing: f64,
    min_decibels: f64,
    max_decibels: f64,
    window: VecDeque<f32>,
    magnitudes: Vec<f64>,
}

impl Analyser {
    fn new() -> Self {
        Analyser {
            fft: DEFAULT_FFT,
            smoothing: 0.8,
            min_decibels: MIN_DECIBELS,
            max_decibels: MAX_DECIBELS,
            window: VecDeque::with_capacity(DEFAULT_FFT),
            magnitudes: Vec::new(),
        }
    }

    fn push(&mut self, block: &[f32]) {
        for sample in block {
            if self.window.len() == self.fft {
                self.window.pop_front();
            }
            self.window.push_back(*sample);
        }
    }

    /// Bins `0..fft/2` as decibels, blended by `smoothingTimeConstant`.
    fn frequency_data(&mut self) -> Vec<f64> {
        let samples: Vec<f32> = self.window.iter().copied().collect();
        let fresh = dsp::magnitudes(&samples, self.fft);
        self.magnitudes = if self.magnitudes.len() == fresh.len() && self.smoothing > 0.0 {
            self.magnitudes
                .iter()
                .zip(fresh.iter())
                .map(|(old, new)| self.smoothing * old + (1.0 - self.smoothing) * new)
                .collect()
        } else {
            fresh
        };
        self.magnitudes
            .iter()
            .map(|m| {
                let db = 20.0 * m.max(1e-7).log10();
                db.clamp(self.min_decibels, self.max_decibels)
            })
            .collect()
    }
}

/// The default `AnalyserNode` floor and ceiling, in dB.
const MIN_DECIBELS: f64 = -100.0;
const MAX_DECIBELS: f64 = -30.0;

/// One `AudioContext`: its graph, its clock and the JS object it handed out.
struct Graph {
    nodes: RefCell<Vec<Node>>,
    /// JS object address -> node id, so `connect` and `disconnect` can be
    /// called with the values the page holds.
    ids: RefCell<HashMap<usize, NodeId>>,
    /// `AudioBuffer` data by the address of the object that carries it, so a
    /// source node can be handed the buffer the page built or decoded.
    buffers: RefCell<HashMap<usize, Rc<AudioBufferData>>>,
    rendered: Cell<u64>,
    running: Cell<bool>,
    /// The virtual clock reading when the context was created, in ms.
    started_ms: Cell<f64>,
    state: Rc<WebState>,
}

impl Graph {
    fn new(state: Rc<WebState>) -> Graph {
        // Slot 0 is the destination, so it exists before any node connects.
        let nodes = vec![Node {
            kind: Kind::Destination,
            inputs: Vec::new(),
        }];
        let started = state.timers.borrow().now();
        Graph {
            nodes: RefCell::new(nodes),
            ids: RefCell::new(HashMap::new()),
            buffers: RefCell::new(HashMap::new()),
            rendered: Cell::new(0),
            running: Cell::new(true),
            started_ms: Cell::new(started),
            state,
        }
    }

    fn now_ms(&self) -> f64 {
        self.state.timers.borrow().now()
    }

    fn current_time(&self) -> f64 {
        ((self.now_ms() - self.started_ms.get()).max(0.0)) / 1000.0
    }

    fn add(&self, kind: Kind) -> NodeId {
        let mut nodes = self.nodes.borrow_mut();
        nodes.push(Node {
            kind,
            inputs: Vec::new(),
        });
        nodes.len() - 1
    }

    fn connect(&self, source: NodeId, destination: NodeId) {
        // The edge is stored on the *destination*: rendering pulls its inputs.
        // One edge per pair, so a repeated `connect` does not double the signal.
        if source == destination {
            return;
        }
        let mut nodes = self.nodes.borrow_mut();
        if source >= nodes.len() || destination >= nodes.len() {
            return;
        }
        if !nodes[destination].inputs.contains(&source) {
            nodes[destination].inputs.push(source);
        }
    }

    fn disconnect(&self, source: NodeId) {
        for node in self.nodes.borrow_mut().iter_mut() {
            node.inputs.retain(|id| *id != source);
        }
    }

    fn id_of(&self, value: &Value) -> Option<NodeId> {
        let Value::Object(object) = value else {
            return None;
        };
        self.ids
            .borrow()
            .get(&(Rc::as_ptr(object) as usize))
            .copied()
    }

    fn register(&self, id: NodeId, value: &Value) {
        if let Value::Object(object) = value {
            self.ids
                .borrow_mut()
                .insert(Rc::as_ptr(object) as usize, id);
        }
    }

    /// Render every frame the clock has reached. Called before any read of the
    /// graph's output, so a page that only listens still gets a graph that
    /// produced the samples its `currentTime` says it did.
    fn run_to_now(&self) {
        if !self.running.get() {
            return;
        }
        let elapsed_ms = (self.now_ms() - self.started_ms.get()).max(0.0);
        let target = (elapsed_ms * SAMPLE_RATE / 1000.0) as u64;
        let mut done = self.rendered.get();
        while done + QUANTUM as u64 <= target {
            self.render_quantum();
            done += QUANTUM as u64;
            self.rendered.set(done);
        }
    }

    fn render_quantum(&self) {
        let mut nodes = self.nodes.borrow_mut();
        let count = nodes.len();
        let mut blocks: Vec<Option<Vec<f32>>> = (0..count).map(|_| None).collect();
        for id in 0..count {
            let mut visiting = vec![false; count];
            pull(&mut nodes, id, &mut blocks, &mut visiting);
        }
        for (id, node) in nodes.iter_mut().enumerate() {
            if let Kind::Analyser(analyser) = &mut node.kind {
                if let Some(block) = &blocks[id] {
                    analyser.push(block);
                }
            }
        }
    }

    fn fft_size(&self, id: NodeId) -> usize {
        match self.nodes.borrow().get(id).map(|n| &n.kind) {
            Some(Kind::Analyser(analyser)) => analyser.fft,
            _ => DEFAULT_FFT,
        }
    }

    fn set_fft_size(&self, id: NodeId, size: usize) {
        if !(32..=32768).contains(&size) || !size.is_power_of_two() {
            return;
        }
        if let Some(Kind::Analyser(analyser)) = self.nodes.borrow_mut().get_mut(id).map(|n| &mut n.kind)
        {
            analyser.fft = size;
            analyser.window = VecDeque::with_capacity(size);
            analyser.magnitudes.clear();
        }
    }

    /// Edit one analyser's own settings; `None` when `id` is not an analyser.
    fn edit_analyser(&self, id: NodeId, edit: impl FnOnce(&mut Analyser)) {
        if let Some(Kind::Analyser(analyser)) = self.nodes.borrow_mut().get_mut(id).map(|n| &mut n.kind)
        {
            edit(analyser);
        }
    }

    /// Read one analyser's own settings; `None` when `id` is not an analyser.
    fn read_analyser<T>(&self, id: NodeId, read: impl FnOnce(&Analyser) -> T) -> Option<T> {
        match self.nodes.borrow().get(id).map(|n| &n.kind) {
            Some(Kind::Analyser(analyser)) => Some(read(analyser)),
            _ => None,
        }
    }

    /// Edit one oscillator's waveform; a no-op for any other node.
    fn edit_oscillator(&self, id: NodeId, edit: impl FnOnce(&mut Wave)) {
        if let Some(Kind::Oscillator { wave, .. }) =
            self.nodes.borrow_mut().get_mut(id).map(|n| &mut n.kind)
        {
            let mut current = wave.get();
            edit(&mut current);
            wave.set(current);
        }
    }

    /// Read one oscillator's waveform; `None` for any other node.
    fn read_oscillator<T>(&self, id: NodeId, read: impl FnOnce(Wave) -> T) -> Option<T> {
        match self.nodes.borrow().get(id).map(|n| &n.kind) {
            Some(Kind::Oscillator { wave, .. }) => Some(read(wave.get())),
            _ => None,
        }
    }

    fn frequency_data(&self, id: NodeId) -> Vec<f64> {
        self.run_to_now();
        let mut nodes = self.nodes.borrow_mut();
        match nodes.get_mut(id).map(|n| &mut n.kind) {
            Some(Kind::Analyser(analyser)) => analyser.frequency_data(),
            _ => Vec::new(),
        }
    }
}

/// The block `id` produces: its own signal plus the sum of its inputs, with a
/// gain applied afterwards. A cycle contributes silence rather than recursing.
fn pull(
    nodes: &mut Vec<Node>,
    id: NodeId,
    blocks: &mut Vec<Option<Vec<f32>>>,
    visiting: &mut Vec<bool>,
) -> Vec<f32> {
    if let Some(block) = &blocks[id] {
        return block.clone();
    }
    if visiting[id] {
        return vec![0.0; QUANTUM];
    }
    visiting[id] = true;
    let mut out = vec![0.0f32; QUANTUM];
    if let Some(node) = nodes.get_mut(id) {
        match &mut node.kind {
            Kind::Oscillator {
                wave,
                frequency,
                phase,
                playing,
            } => {
                if *playing {
                    let step = frequency.get() / SAMPLE_RATE;
                    for sample in out.iter_mut() {
                        *sample = wave.get().sample(*phase) as f32;
                        *phase = (*phase + step).fract();
                    }
                }
            }
            Kind::Buffer {
                data,
                cursor,
                playing,
            } => {
                let buffer = data.borrow().clone();
                if playing.get() {
                    if let Some(buffer) = buffer {
                        // The buffer's own rate is honoured by stepping through
                        // it: a 22.05 kHz clip plays at its own pitch, not a
                        // slowed-down 44.1 kHz one.
                        let step = buffer.sample_rate / SAMPLE_RATE;
                        for sample in out.iter_mut() {
                            let index = *cursor;
                            let i = index as usize;
                            if i >= buffer.channels[0].len() {
                                playing.set(false);
                                break;
                            }
                            let channel = &buffer.channels[0];
                            let next = channel.get(i + 1).copied().unwrap_or(channel[i]);
                            let frac = (index - i as f64) as f32;
                            *sample = channel[i] + (next - channel[i]) * frac;
                            *cursor += step;
                        }
                    }
                }
            }
            Kind::Gain { .. } | Kind::Analyser(_) | Kind::Destination => {}
        }
    }
    let inputs = nodes.get(id).map(|n| n.inputs.clone()).unwrap_or_default();
    for source in inputs {
        let block = pull(nodes, source, blocks, visiting);
        for (sum, sample) in out.iter_mut().zip(block.iter()) {
            *sum += *sample;
        }
    }
    if let Some(node) = nodes.get(id) {
        if let Kind::Gain { gain } = &node.kind {
            let level = gain.get() as f32;
            for sample in out.iter_mut() {
                *sample *= level;
            }
        }
    }
    visiting[id] = false;
    blocks[id] = Some(out.clone());
    out
}

/// Install `AudioContext`, with `webkitAudioContext` as the same constructor:
/// pages that predate the unprefixed name call the prefixed one.
pub(crate) fn install(global: &Rc<RefCell<swiftforge_js::runtime::Scope>>, state: &Rc<WebState>) {
    let ctor_state = state.clone();
    let constructor = Value::Function(Rc::new(Function::Native(Box::new(
        move |_i: &mut Interpreter, _this: Value, _args: Vec<Value>| {
            Ok(build_context(&ctor_state))
        },
    ))));
    global
        .borrow_mut()
        .define("AudioContext".to_string(), constructor.clone());
    global
        .borrow_mut()
        .define("webkitAudioContext".to_string(), constructor);
}

/// One `AudioContext` object, with its `destination` and node factories.
fn build_context(state: &Rc<WebState>) -> Value {
    let graph = Rc::new(Graph::new(state.clone()));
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
                let decoded = wav::decode(string_bytes(&bytes)).map(|w| {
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
                Ok(promise)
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

/// An `AudioBuffer` object over `data`, registered so a source node can find it.
fn audio_buffer_value(graph: &Rc<Graph>, data: Rc<AudioBufferData>) -> Value {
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
fn make_node(graph: &Rc<Graph>, id: NodeId, class: &str) -> Value {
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
fn bind_type(graph: &Rc<Graph>, id: NodeId, node: &Value) {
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
fn audio_param(slot: Rc<Cell<f64>>, default: f64) -> Value {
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
fn bind_analyser(graph: &Rc<Graph>, id: NodeId, node: &Value) {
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

/// A `Function` value from a Rust closure, for modules that build many.
#[allow(dead_code)]
fn native<F>(f: F) -> Value
where
    F: Fn(&mut Interpreter, Value, Vec<Value>) -> swiftforge_js::Result<Value> + 'static,
{
    Value::Function(Rc::new(Function::Native(Box::new(f))))
}
