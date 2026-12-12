//! The element's sound as samples, for a captured stream's audio track.
//!
//! A confined renderer opens no output device (ADR 0010): the sound leaves
//! through the shell's platform player. The samples are still the element's own
//! — a WAVE source decodes to its PCM — so an audio track on
//! `captureStream()` carries real samples, not a placeholder.
//!
//! The element state owns the transport, so this module only reads it. It
//! exists apart from `element.rs` because that file is at its size limit.

use swiftforge_dom::NodeId;

use crate::element::element_for;
use crate::SharedDom;

/// The element's sound: its sample rate and mono samples in `-1.0..=1.0`.
///
/// `None` when the element has no PCM to give: no source, a video container,
/// or a live stream from another element.
pub fn audio_at(dom: &SharedDom, node: NodeId) -> Option<(u32, Vec<f32>)> {
    let el = element_for(dom, node);
    let el = el.borrow();
    let wav = el.source.audio()?;
    Some((wav.sample_rate, wav.samples.clone()))
}
