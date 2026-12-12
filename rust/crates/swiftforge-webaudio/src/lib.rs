//! Web Audio: the oscillator → gain → analyser graph, rendered sample by sample.
//!
//! What is real: the graph is rendered at the context's sample rate from the
//! host's virtual clock, so an `AnalyserNode` answers the spectrum of what its
//! inputs actually produced, and an oscillator's peak sits in the bin that
//! holds its frequency. `swiftforge-host-tests/tests/webaudio.rs` pins that.
//!
//! What is present: the destination's mix reaches a real output device when the
//! host opened one (`Host::audio_output`, ADR 0078), and the page's frame pump
//! calls [`pump`] to render every live context, so a page that plays sound needs
//! no clock read. A renderer process cannot open a device (ADR 0010), so a
//! brokered page has none until the browser process supplies the sink. What is
//! absent, and stays absent rather than faked: a graph with no device stops at
//! its analysers; the mix is mono; parameter automation is not scheduled, so `setValueAtTime` sets the value now and the ramp methods
//! are missing rather than silently ignored; `MediaElementSource` and the
//! panner/convolver nodes do not exist.
//!
//! `decodeAudioData` decodes PCM WAVE (the container decode is
//! `swiftforge-media-codec`), and an `AudioBufferSourceNode` plays that buffer
//! through the same graph, so a page can schedule a clip and measure it at an
//! analyser.
//!
//! The family lives in its own crate (ADR 0051). It reads the document's
//! virtual clock and the output device, so the page that owns a document answers
//! two methods — [`Host::now_ms`] and [`Host::audio_output`] — and this crate
//! never names the host state object.
//!
//! This file is the module root and holds only what the whole crate shares: the
//! host contract, the sample rate and the graph's block size, the two analyser
//! limits, and the installer that defines `AudioContext`. The work lives next
//! door — `graph.rs` renders the graph, `bind.rs` builds the context object,
//! `nodes.rs` gives nodes, buffers and params their JS surface.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use swiftforge_js::{Function, Value};

mod bind;
mod dsp;
mod graph;
mod nodes;

/// What this crate needs from the page that owns it: the document's virtual
/// clock, which is the same clock `setTimeout` and `performance` reads. A
/// context anchored to it renders exactly the samples its `currentTime` says it
/// did, so a test advances audio the way it advances a timer.
pub trait Host {
    /// Milliseconds on the document's virtual clock.
    fn now_ms(&self) -> f64;

    /// The output device the destination's mix plays through. `None` is a host
    /// with no open device: the graph still renders for its analysers.
    fn audio_output(&self) -> Option<Rc<dyn Sink>> {
        None
    }
}

/// The audio device contract, re-exported so a host names one crate.
pub use swiftforge_audio_out::Sink;

thread_local! {
    /// Every context built on this thread, weakly: a context the page dropped
    /// does not keep its graph, its nodes or its device alive.
    static GRAPHS: RefCell<Vec<Weak<graph::Graph>>> = RefCell::new(Vec::new());
}

/// Record a context so the frame pump can render it.
pub(crate) fn register(graph: &Rc<graph::Graph>) {
    GRAPHS.with(|graphs| graphs.borrow_mut().push(Rc::downgrade(graph)));
}

/// Render every live context to the page's clock.
///
/// The host calls this once per frame, before it paints. A page that plays
/// sound therefore produces samples while its script never reads
/// `AudioContext.currentTime`; the device drains them on its own thread.
pub fn pump() {
    for graph in live_graphs() {
        graph.run_to_now();
    }
}

/// Whether any live context is playing: a running graph with a device and a
/// source that has not stopped. The host asks this before it decides a frame is
/// not due, so a playing page keeps producing samples.
pub fn is_playing() -> bool {
    live_graphs().iter().any(|graph| graph.is_playing())
}

/// Every context still alive on this thread, pruning the ones the page dropped.
fn live_graphs() -> Vec<Rc<graph::Graph>> {
    GRAPHS.with(|graphs| {
        let mut graphs = graphs.borrow_mut();
        graphs.retain(|graph| graph.strong_count() > 0);
        graphs.iter().filter_map(Weak::upgrade).collect()
    })
}

/// The rate every context runs at, in Hz.
const SAMPLE_RATE: f64 = 44100.0;

/// Frames one render pass produces, the spec's render quantum.
const QUANTUM: usize = 128;

/// The default `AnalyserNode.fftSize`.
const DEFAULT_FFT: usize = 2048;

type NodeId = usize;

/// The default `AnalyserNode` floor and ceiling, in dB.
const MIN_DECIBELS: f64 = -100.0;
const MAX_DECIBELS: f64 = -30.0;

/// Install `AudioContext`, with `webkitAudioContext` as the same constructor:
/// pages that predate the unprefixed name call the prefixed one.
pub fn install(global: &Rc<RefCell<swiftforge_js::runtime::Scope>>, host: &Rc<dyn Host>) {
    let ctor_state = host.clone();
    let constructor = Value::Function(Rc::new(Function::Native(Box::new(
        move |_i: &mut dyn swiftforge_js::runtime::native::NativeHost, _this: Value, _args: Vec<Value>| {
            Ok(bind::build_context(&ctor_state))
        },
    ))));
    global
        .borrow_mut()
        .define("AudioContext".to_string(), constructor.clone());
    global
        .borrow_mut()
        .define("webkitAudioContext".to_string(), constructor);
}

/// A `Function` value from a Rust closure, for modules that build many.
fn native<F>(f: F) -> Value
where
    F: Fn(&mut dyn swiftforge_js::runtime::native::NativeHost, Value, Vec<Value>) -> swiftforge_js::Result<Value> + 'static,
{
    Value::Function(Rc::new(Function::Native(Box::new(f))))
}
