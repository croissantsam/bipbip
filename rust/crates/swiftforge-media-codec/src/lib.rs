//! The audio and video containers the engine decodes whole.
//!
//! Two formats are real, and only these: PCM `WAVE` (audio) and MJPEG `AVI`
//! (video). They live here, not inside a binding, because two families read
//! them: Web Audio's `decodeAudioData` (`swiftforge-webaudio`) and the
//! `<video>`/`<audio>` element (`swiftforge-media`). Each keeps one dependency
//! edge to this crate, and this crate has none of its own.
//!
//! A container that is not one of these two is refused, so the caller reports
//! `MEDIA_ERR_SRC_NOT_SUPPORTED` or a rejected promise instead of playing
//! silence a page would read as success.

pub mod avi;
pub mod wav;
