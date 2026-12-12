//! The frame pump renders the page's audio.
//!
//! A page that plays a sound must produce samples while its script never reads
//! `AudioContext.currentTime`. The host's frame is the driver: it advances the
//! page clock, then the pump renders every live context. This test plays an
//! oscillator into a recording sink, never reads the clock from the page, and
//! checks that a plain frame delivered the samples.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use swiftforge_page::{InteractivePage, Viewport};
use swiftforge_webaudio::Sink;

const VIEWPORT: Viewport = Viewport {
    width: 400.0,
    height: 300.0,
};

/// A sink that keeps the mix, so a test can see what the frame delivered.
#[derive(Default)]
struct Recorder {
    samples: RefCell<Vec<f32>>,
}

impl Sink for Recorder {
    fn write(&self, samples: &[f32]) {
        self.samples.borrow_mut().extend_from_slice(samples);
    }

    fn played_samples(&self) -> u64 {
        self.samples.borrow().len() as u64
    }

    fn sample_rate(&self) -> u32 {
        44_100
    }

    fn peak(&self) -> f32 {
        self.samples
            .borrow()
            .iter()
            .fold(0.0, |peak, sample| peak.max(sample.abs()))
    }
}

#[test]
fn a_playing_page_renders_its_audio_without_reading_the_clock() {
    let mut page = InteractivePage::new("<p>sound</p>", VIEWPORT);
    page.render();
    let sink = Rc::new(Recorder::default());
    page.set_audio_output(Some(sink.clone() as Rc<dyn Sink>));

    page.run_script(
        "var audio = new AudioContext();\n\
         var oscillator = audio.createOscillator();\n\
         oscillator.frequency.value = 440;\n\
         oscillator.connect(audio.destination);\n\
         oscillator.start();",
    )
    .expect("the page starts an oscillator");

    // Nothing on the page moves and no timer waits, but it plays sound: the
    // host must still ask for a frame, or the graph would never be rendered.
    assert!(
        page.frame_due(0.0),
        "a page that plays sound asks for a frame"
    );

    // The script never reads `audio.currentTime`; this frame is the only
    // reason the graph advances.
    std::thread::sleep(Duration::from_millis(80));
    page.render();

    let samples = sink.played_samples();
    assert!(
        samples > 0,
        "the frame pump delivered no samples from the mix"
    );
    assert!(
        sink.peak() > 0.0,
        "the frame pump delivered silence, not the oscillator"
    );
}
