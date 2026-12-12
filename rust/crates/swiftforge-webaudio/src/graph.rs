//! The `AudioContext` graph: its nodes, its edges, and the block each node
//! produces.
//!
//! Edges live on the *destination* and rendering pulls from its inputs, so a
//! cycle contributes silence instead of recursing, and an analyser sees exactly
//! the samples its inputs produced.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use swiftforge_js::Value;

use crate::Host;

use super::dsp::{self, Wave};
use super::{NodeId, DEFAULT_FFT, MIN_DECIBELS, MAX_DECIBELS, QUANTUM, SAMPLE_RATE};

/// One vertex of the graph. Edges live in `inputs`, and rendering pulls from a
/// node's inputs, so a cycle contributes silence instead of hanging.
pub(super) struct Node {
    pub(super) kind: Kind,
    inputs: Vec<NodeId>,
}

pub(super) enum Kind {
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
pub(super) struct AudioBufferData {
    pub(super) sample_rate: f64,
    pub(super) channels: Vec<Vec<f32>>,
}

/// The last `fft` samples an analyser received, the magnitudes it answered last
/// time (the smoothing constant blends the two), and the dB floor and ceiling
/// its readings are clamped to — the values `minDecibels`/`maxDecibels` carry.
pub(super) struct Analyser {
    fft: usize,
    pub(super) smoothing: f64,
    pub(super) min_decibels: f64,
    pub(super) max_decibels: f64,
    pub(super) window: VecDeque<f32>,
    magnitudes: Vec<f64>,
}

impl Analyser {
    pub(super) fn new() -> Self {
        Analyser {
            fft: DEFAULT_FFT,
            smoothing: 0.8,
            min_decibels: MIN_DECIBELS,
            max_decibels: MAX_DECIBELS,
            window: VecDeque::with_capacity(DEFAULT_FFT),
            magnitudes: Vec::new(),
        }
    }

    pub(super) fn push(&mut self, block: &[f32]) {
        for sample in block {
            if self.window.len() == self.fft {
                self.window.pop_front();
            }
            self.window.push_back(*sample);
        }
    }

    /// Bins `0..fft/2` as decibels, blended by `smoothingTimeConstant`.
    pub(super) fn frequency_data(&mut self) -> Vec<f64> {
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

/// One `AudioContext`: its graph, its clock and the JS object it handed out.
pub(super) struct Graph {
    pub(super) nodes: RefCell<Vec<Node>>,
    /// JS object address -> node id, so `connect` and `disconnect` can be
    /// called with the values the page holds.
    ids: RefCell<HashMap<usize, NodeId>>,
    /// `AudioBuffer` data by the address of the object that carries it, so a
    /// source node can be handed the buffer the page built or decoded.
    pub(super) buffers: RefCell<HashMap<usize, Rc<AudioBufferData>>>,
    pub(super) rendered: Cell<u64>,
    pub(super) running: Cell<bool>,
    /// The virtual clock reading when the context was created, in ms.
    pub(super) started_ms: Cell<f64>,
    /// The page whose clock the graph renders against; nothing else of it is
    /// read (ADR 0051). The output device is asked of it, so a sink installed
    /// after the context was created is picked up by the next quantum.
    host: Rc<dyn Host>,
}

impl Graph {
    pub(super) fn new(host: Rc<dyn Host>) -> Graph {
        // Slot 0 is the destination, so it exists before any node connects.
        let nodes = vec![Node {
            kind: Kind::Destination,
            inputs: Vec::new(),
        }];
        let started = host.now_ms();
        Graph {
            nodes: RefCell::new(nodes),
            ids: RefCell::new(HashMap::new()),
            buffers: RefCell::new(HashMap::new()),
            rendered: Cell::new(0),
            running: Cell::new(true),
            started_ms: Cell::new(started),
            host,
        }
    }

    pub(super) fn now_ms(&self) -> f64 {
        self.host.now_ms()
    }

    /// Whether this graph is producing sound now: it runs, it has a device,
    /// and at least one source has been started and not stopped.
    pub(super) fn is_playing(&self) -> bool {
        if !self.running.get() || self.host.audio_output().is_none() {
            return false;
        }
        self.nodes.borrow().iter().any(|node| match &node.kind {
            Kind::Oscillator { playing, .. } => *playing,
            Kind::Buffer { playing, .. } => playing.get(),
            _ => false,
        })
    }

    pub(super) fn current_time(&self) -> f64 {
        ((self.now_ms() - self.started_ms.get()).max(0.0)) / 1000.0
    }

    pub(super) fn add(&self, kind: Kind) -> NodeId {
        let mut nodes = self.nodes.borrow_mut();
        nodes.push(Node {
            kind,
            inputs: Vec::new(),
        });
        nodes.len() - 1
    }

    pub(super) fn connect(&self, source: NodeId, destination: NodeId) {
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

    pub(super) fn disconnect(&self, source: NodeId) {
        for node in self.nodes.borrow_mut().iter_mut() {
            node.inputs.retain(|id| *id != source);
        }
    }

    pub(super) fn id_of(&self, value: &Value) -> Option<NodeId> {
        let Value::Object(object) = value else {
            return None;
        };
        self.ids
            .borrow()
            .get(&(Rc::as_ptr(object) as usize))
            .copied()
    }

    pub(super) fn register(&self, id: NodeId, value: &Value) {
        if let Value::Object(object) = value {
            self.ids
                .borrow_mut()
                .insert(Rc::as_ptr(object) as usize, id);
        }
    }

    /// Render every frame the clock has reached. Called before any read of the
    /// graph's output, so a page that only listens still gets a graph that
    /// produced the samples its `currentTime` says it did.
    pub(super) fn run_to_now(&self) {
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

    pub(super) fn render_quantum(&self) {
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
        // The destination's block is the mix the page hears. Handing it to the
        // device is the only place a quantum leaves the graph.
        if let (Some(output), Some(block)) = (self.host.audio_output(), &blocks[0]) {
            output.write(block);
        }
    }

    pub(super) fn fft_size(&self, id: NodeId) -> usize {
        match self.nodes.borrow().get(id).map(|n| &n.kind) {
            Some(Kind::Analyser(analyser)) => analyser.fft,
            _ => DEFAULT_FFT,
        }
    }

    pub(super) fn set_fft_size(&self, id: NodeId, size: usize) {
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
    pub(super) fn edit_analyser(&self, id: NodeId, edit: impl FnOnce(&mut Analyser)) {
        if let Some(Kind::Analyser(analyser)) = self.nodes.borrow_mut().get_mut(id).map(|n| &mut n.kind)
        {
            edit(analyser);
        }
    }

    /// Read one analyser's own settings; `None` when `id` is not an analyser.
    pub(super) fn read_analyser<T>(&self, id: NodeId, read: impl FnOnce(&Analyser) -> T) -> Option<T> {
        match self.nodes.borrow().get(id).map(|n| &n.kind) {
            Some(Kind::Analyser(analyser)) => Some(read(analyser)),
            _ => None,
        }
    }

    /// Edit one oscillator's waveform; a no-op for any other node.
    pub(super) fn edit_oscillator(&self, id: NodeId, edit: impl FnOnce(&mut Wave)) {
        if let Some(Kind::Oscillator { wave, .. }) =
            self.nodes.borrow_mut().get_mut(id).map(|n| &mut n.kind)
        {
            let mut current = wave.get();
            edit(&mut current);
            wave.set(current);
        }
    }

    /// Read one oscillator's waveform; `None` for any other node.
    pub(super) fn read_oscillator<T>(&self, id: NodeId, read: impl FnOnce(Wave) -> T) -> Option<T> {
        match self.nodes.borrow().get(id).map(|n| &n.kind) {
            Some(Kind::Oscillator { wave, .. }) => Some(read(wave.get())),
            _ => None,
        }
    }

    pub(super) fn frequency_data(&self, id: NodeId) -> Vec<f64> {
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
