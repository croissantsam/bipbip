//! Web Audio is proven where a page can measure it: an oscillator at 440 Hz
//! must put its energy in the bin that holds 440 Hz, on the graph the page
//! built (`oscillator → gain → analyser`). A context that answered objects but
//! rendered nothing would leave every bin at the floor.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_html::parse;
use swiftforge_js::Interpreter;
use swiftforge_webapi::{EventLoop, WebContext};

fn setup(html: &str) -> (WebContext, Interpreter<'static>) {
    let parsed = parse(html);
    let dom = Rc::new(RefCell::new(parsed));
    let ctx = WebContext::new_with_dom(dom);
    let ctx = Box::leak(Box::new(ctx));
    let mut interp = Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    (WebContext::from_state(ctx.state.clone()), interp)
}

fn run(ctx: &WebContext, interp: &mut Interpreter<'static>, src: &str) {
    let prog = swiftforge_js::parse(src).expect("script parses");
    EventLoop::run(interp, ctx, &prog).expect("script runs");
}

#[test]
fn an_oscillator_reaches_an_analyser_at_its_frequency() {
    // The context's clock is the host's virtual clock, so a `setTimeout` of
    // 200 ms gives the graph 200 ms of samples to render. The peak must be the
    // oscillator's frequency, not the middle of the spectrum, and it must stand
    // well above a bin far from it — a graph that summed nothing would answer
    // the floor everywhere.
    let (ctx, mut interp) = setup("<body></body>");
    run(
        &ctx,
        &mut interp,
        "\
var audio = new AudioContext();
if (audio.sampleRate !== 44100) { throw new Error('sampleRate ' + audio.sampleRate); }
if (audio.state !== 'running') { throw new Error('state ' + audio.state); }
if (!audio.destination) { throw new Error('no destination'); }
var osc = audio.createOscillator();
if (osc.type !== 'sine') { throw new Error('default type ' + osc.type); }
osc.type = 'square';
if (osc.type !== 'square') { throw new Error('type did not take: ' + osc.type); }
osc.type = 'sine';
osc.frequency.value = 440;
var gain = audio.createGain();
if (gain.gain.value !== 1) { throw new Error('gain ' + gain.gain.value); }
var analyser = audio.createAnalyser();
if (analyser.fftSize !== 2048) { throw new Error('default fftSize ' + analyser.fftSize); }
if (analyser.frequencyBinCount !== 1024) {
  throw new Error('frequencyBinCount ' + analyser.frequencyBinCount);
}
// The default ceiling (-30 dB) saturates every strong bin, so a page that wants
// to compare bins widens it. That the setting is live is part of the check.
if (analyser.maxDecibels !== -30) { throw new Error('maxDecibels ' + analyser.maxDecibels); }
analyser.maxDecibels = 0;
analyser.minDecibels = -140;
analyser.smoothingTimeConstant = 0;
if (analyser.maxDecibels !== 0) { throw new Error('maxDecibels did not take'); }
osc.connect(gain).connect(analyser);
analyser.connect(audio.destination);
osc.start();
setTimeout(function () {
  var bins = new Float32Array(analyser.frequencyBinCount);
  analyser.getFloatFrequencyData(bins);
  var peak = 0;
  for (var i = 1; i < bins.length; i++) {
    if (bins[i] > bins[peak]) { peak = i; }
  }
  var hz = peak * audio.sampleRate / analyser.fftSize;
  if (Math.abs(hz - 440) > 30) {
    throw new Error('the peak sits at ' + hz + ' Hz, not 440');
  }
  if (!(bins[peak] > -60)) {
    throw new Error('the peak is silent: ' + bins[peak] + ' dB');
  }
  var far = bins[300];
  if (!(bins[peak] - far > 20)) {
    throw new Error('the spectrum is flat: peak ' + bins[peak] + ' dB, far bin ' + far + ' dB');
  }
  if (audio.currentTime < 0.19) {
    throw new Error('currentTime did not advance: ' + audio.currentTime);
  }
  document.title = String(Math.round(hz));
}, 200);
",
    );
    let title = ctx.state.dom.borrow().title();
    let hz: f64 = title.parse().expect("the page put the peak frequency in its title");
    assert!(
        (hz - 440.0).abs() <= 30.0,
        "the analyser answered a peak at {hz} Hz"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_rendered_graph_reaches_the_output_device() {
    // The mix leaves the graph: a 440 Hz oscillator at a quiet gain, connected
    // to the context's destination, is handed to the machine's output device
    // and the device drains it. The counters prove the samples came from the
    // mix (not the silence that fills an idle queue), and the peak proves the
    // mix was not silent.
    let (ctx, mut interp) = setup("<body></body>");
    let device = swiftforge_audio_out::open(44100)
        .expect("this machine has an audio output device for the test");
    assert_eq!(device.sample_rate(), 44100);
    ctx.set_audio_output(Some(device.clone()));

    run(
        &ctx,
        &mut interp,
        "\
var audio = new AudioContext();
var osc = audio.createOscillator();
osc.frequency.value = 440;
var gain = audio.createGain();
gain.gain.value = 0.05;
osc.connect(gain).connect(audio.destination);
osc.start();
setTimeout(function () { document.title = 'rendered'; }, 250);
",
    );
    assert_eq!(ctx.state.dom.borrow().title(), "rendered");
    // The frame pump is what renders the graph; the page itself never reads
    // its clock. This call stands in for the frame a shell would draw.
    swiftforge_webaudio::pump();

    // The graph rendered 250 ms at once; the device plays it in real time. Half
    // a second is enough for more than a tenth of a second to leave the mix.
    std::thread::sleep(std::time::Duration::from_millis(500));
    let played = device.played_samples();
    assert!(
        played >= 4410,
        "the device took {played} samples from the mix, not a tenth of a second"
    );
    assert!(
        device.peak() > 0.01,
        "the mix reached the device silent: peak {}",
        device.peak()
    );
}

#[test]
fn a_gain_at_zero_silences_the_analyser() {
    // The same graph with the gain at 0 must read the floor: if `connect` or
    // the gain were ignored, the tone would still arrive and this would fail.
    let (ctx, mut interp) = setup("<body></body>");
    run(
        &ctx,
        &mut interp,
        "\
var audio = new AudioContext();
var osc = audio.createOscillator();
osc.frequency.value = 1000;
var gain = audio.createGain();
gain.gain.setValueAtTime(0, audio.currentTime);
var analyser = audio.createAnalyser();
osc.connect(gain).connect(analyser);
osc.start();
setTimeout(function () {
  var bins = new Float32Array(analyser.frequencyBinCount);
  analyser.getFloatFrequencyData(bins);
  for (var i = 0; i < bins.length; i++) {
    if (bins[i] > -100) { throw new Error('bin ' + i + ' is not silent: ' + bins[i]); }
  }
  document.title = 'silent';
}, 100);
",
    );
    assert_eq!(ctx.state.dom.borrow().title(), "silent");
}
