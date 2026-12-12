//! The page host's half of the Web Audio contract (`swiftforge_webaudio::Host`).
//!
//! The audio graph lives in its own crate (ADR 0051). It reads two things from
//! the page that owns a document: the document's virtual clock, so a context
//! renders exactly the samples its `currentTime` reports, and the output device
//! the destination's mix plays through, when the host opened one (ADR 0078).
//! Nothing else of `WebState` crosses the boundary.

use std::rc::Rc;

use crate::context::{WebContext, WebState};

impl swiftforge_webaudio::Host for WebState {
    fn now_ms(&self) -> f64 {
        self.timers.borrow().now()
    }

    fn audio_output(&self) -> Option<Rc<dyn swiftforge_webaudio::Sink>> {
        self.audio_output.borrow().clone()
    }
}

impl WebContext {
    /// Install the output device Web Audio plays through.
    ///
    /// A renderer process cannot open a device (ADR 0010), so this is the
    /// browser process's job: it opens the sink and installs it before the
    /// page's `AudioContext` is created. `None` removes it, and the graph keeps
    /// rendering for its analysers only.
    pub fn set_audio_output(&self, output: Option<Rc<dyn swiftforge_webaudio::Sink>>) {
        *self.state.audio_output.borrow_mut() = output;
    }
}
