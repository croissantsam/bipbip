//! The audio and video containers the engine decodes whole.
//!
//! Two formats are real, and only these: PCM `WAVE` (audio) and MJPEG `AVI`
//! (video), both of which the engine decodes in Rust, plus the ISO base media
//! (`.mp4`) demuxer, which finds the video track a platform decoder takes. They
//! live here, not inside a binding, because two families read them: Web Audio's
//! `decodeAudioData` (`swiftforge-webaudio`) and the `<video>`/`<audio>` element
//! (`swiftforge-media`). Each keeps one dependency edge to this crate, and this
//! crate has none of its own.
//!
//! A container that is not one of these is refused, so the caller reports
//! `MEDIA_ERR_SRC_NOT_SUPPORTED` or a rejected promise instead of playing
//! silence a page would read as success.

pub mod avi;
pub mod mp4;
pub mod wav;
