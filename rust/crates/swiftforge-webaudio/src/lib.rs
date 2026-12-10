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
//! `decodeAudioData` decodes PCM WAVE (the container decode is
//! `swiftforge-media-codec`), and an `AudioBufferSourceNode` plays that buffer
//! through the same graph, so a page can schedule a clip and measure it at an
//! analyser.
//!
//! The family lives in its own crate (ADR 0051). It reads the document's
//! virtual clock and nothing else, so the page that owns a document answers one
//! method — [`Host::now_ms`] — and this crate never names the host state object.
//!
//! This file is the module root and holds only what the whole crate shares: the
//! host contract, the sample rate and the graph's block size, the two analyser
//! limits, and the installer that defines `AudioContext`. The work lives next
//! door — `graph.rs` renders the graph, `bind.rs` builds the context object,
//! `nodes.rs` gives nodes, buffers and params their JS surface.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_js::{Function, Interpreter, Value};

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
}

/// A page's host, shared by every context this crate builds for it.
pub type HostRef = Rc<dyn Host>;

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
pub fn install(global: &Rc<RefCell<swiftforge_js::runtime::Scope>>, host: &HostRef) {
    let ctor_state = host.clone();
    let constructor = Value::Function(Rc::new(Function::Native(Box::new(
        move |_i: &mut Interpreter, _this: Value, _args: Vec<Value>| {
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
    F: Fn(&mut Interpreter, Value, Vec<Value>) -> swiftforge_js::Result<Value> + 'static,
{
    Value::Function(Rc::new(Function::Native(Box::new(f))))
}
