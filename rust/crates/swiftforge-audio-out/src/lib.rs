//! Real audio output through the operating system's audio service.
//!
//! The engine renders the Web Audio graph itself; this crate hands the mix to
//! the OS so samples leave the machine. On macOS that service is AudioToolbox's
//! `AudioQueue` (an OS service under AGENTS.md rule 1, documented in ADR 0078).
//! The crate bundles no mixer, no resampler and no decoder: it accepts mono
//! `f32` frames at the rate it opened with, and the device plays them.
//!
//! A build or a machine without the service answers [`open`] with an error, so
//! the caller reports that it has no output rather than a silent device. The
//! audio graph keeps rendering to its analysers either way.
//!
//! What this slice does, and only this: a mono output queue with a ring buffer,
//! four buffers of 1024 frames, and counters a host can read back
//! (`played_frames`, `played_samples` for the frames that came from the mix,
//! and the peak the mix reached). A buffer the ring cannot fill plays silence,
//! so a page that stops rendering underruns instead of stalling.

#[cfg(target_os = "macos")]
mod queue;

/// A device the rendered mix plays through.
///
/// One sink per output. The engine writes a render quantum at a time; the
/// device drains it on its own thread, so [`Sink::write`] never blocks on the
/// audio hardware.
pub trait Sink {
    /// Hand `samples` (mono, at [`Sink::sample_rate`]) to the device. Samples
    /// that do not fit wait in order; a device that starves plays silence.
    fn write(&self, samples: &[f32]);

    /// Frames the device took from the mix: what a page actually rendered.
    fn played_samples(&self) -> u64;

    /// The rate the device was opened with.
    fn sample_rate(&self) -> u32;

    /// The largest absolute sample the mix has written so far.
    fn peak(&self) -> f32;
}

/// Open the default output device at `sample_rate`.
///
/// `Err` names why this build or this machine has no output. The caller must
/// report it; a page must not believe it has a speaker that is not there.
#[cfg(target_os = "macos")]
pub fn open(sample_rate: u32) -> Result<std::rc::Rc<dyn Sink>, String> {
    queue::Device::open(sample_rate).map(|device| std::rc::Rc::new(device) as std::rc::Rc<dyn Sink>)
}

/// Open the default output device at `sample_rate`.
#[cfg(not(target_os = "macos"))]
pub fn open(_sample_rate: u32) -> Result<std::rc::Rc<dyn Sink>, String> {
    Err("this build has no audio output device: the macOS audio service is absent".to_string())
}
