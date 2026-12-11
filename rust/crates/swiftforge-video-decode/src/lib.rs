//! Video decoding through the platform decoder: H.264, HEVC, VP9 and AV1.
//!
//! macOS ships a decoder for these four (VideoToolbox, an OS service: AGENTS.md
//! rule 1 allows one for a codec). The engine does not bundle a decoder and does
//! not fake one: a build or a machine without it answers [`is_supported`] false
//! and [`Decoder::new`] with an error, so a page hears
//! `MEDIA_ERR_SRC_NOT_SUPPORTED` instead of a picture that never comes.
//!
//! What the caller hands over is what a container knows: the codec, the size,
//! the configuration record (`avcC`/`hvcC`/`vpcC`/`av1C`) and the parameter sets
//! inside it. What comes back is one frame of straight RGBA, so no other crate
//! learns a pixel format.
//!
//! A session decodes in decode order from a key frame, so a seek decodes from
//! the last random access point at or before its target. [`Decoder::reset`]
//! drops the reference pictures, which is what a seek needs.

use std::sync::{Mutex, MutexGuard};

use swiftforge_media_codec::mp4::{Codec, VideoTrack};

#[cfg(target_os = "macos")]
mod toolbox;

mod colour;

/// One decoded picture: straight RGBA, `width * height * 4` bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Frame {
    /// The colour at a pixel, or `None` outside the picture.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let at = ((y * self.width + x) * 4) as usize;
        self.rgba.get(at..at + 4).map(|p| [p[0], p[1], p[2], p[3]])
    }
}

/// Whether this machine and build can decode `codec`.
///
/// H.264 and HEVC are part of every macOS that runs this shell. VP9 and AV1
/// need the supplemental decoder the OS reports, which is per machine: the
/// answer is asked of the OS, never assumed.
pub fn is_supported(codec: Codec) -> bool {
    #[cfg(target_os = "macos")]
    {
        match codec {
            Codec::H264 | Codec::Hevc => true,
            // VP8 has no decoder in VideoToolbox, on any macOS.
            Codec::Vp8 => false,
            Codec::Vp9 | Codec::Av1 => toolbox::supplemental_available(codec),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = codec;
        false
    }
}

/// The picture the output handler delivered during the decode call in flight.
///
/// One slot in a mutex rather than a thread-local: the platform may run the
/// handler on one of its own threads, where a thread-local would drop the
/// picture. A decode delivers the one picture it completes, so the last arrival
/// is the one to keep; the slot is emptied before the call, so nothing is
/// mistaken for the next sample's.
static PICTURE: Mutex<Option<Frame>> = Mutex::new(None);

/// One decode at a time, so two threads cannot empty or fill the slot above
/// under each other. It costs nothing while one decoder runs.
static DECODING: Mutex<()> = Mutex::new(());

/// The decoder's lock, ignoring a poisoned one: a panic elsewhere must not turn
/// a decode into a crash here.
fn lock<T>(mutex: &'static Mutex<T>) -> MutexGuard<'static, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A decoder for one track: the platform session and the codec it was built
/// from.
pub struct Decoder {
    #[cfg(target_os = "macos")]
    inner: toolbox::Session,
    codec: Codec,
}

impl Decoder {
    /// Build a decoder for `track`, or say why the platform will not.
    pub fn new(track: &VideoTrack) -> Result<Decoder, String> {
        #[cfg(target_os = "macos")]
        {
            Ok(Decoder {
                inner: toolbox::Session::new(track)?,
                codec: track.codec,
            })
        }
        #[cfg(not(target_os = "macos"))]
        {
            Err(no_decoder(track.codec))
        }
    }

    /// Decode one sample (one access unit, NAL-length prefixed). `Some` when
    /// this sample completed a picture: a stream with reordering holds pictures
    /// back, and the frame that arrives is not always this sample's.
    pub fn decode(&mut self, sample: &[u8]) -> Result<Option<Frame>, String> {
        if sample.is_empty() {
            return Err("an empty sample decodes to nothing".to_string());
        }
        #[cfg(target_os = "macos")]
        {
            let _one_at_a_time = lock(&DECODING);
            *lock(&PICTURE) = None;
            self.inner.decode(sample)?;
            Ok(lock(&PICTURE).take())
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = sample;
            Err(no_decoder(self.codec))
        }
    }

    /// Drop the reference pictures: the next sample must be a key frame. A seek
    /// decodes from its random access point after this.
    pub fn reset(&mut self) {
        #[cfg(target_os = "macos")]
        self.inner.reset();
    }
}

impl std::fmt::Debug for Decoder {
    /// A decoder prints as what it was built for: the session itself is an OS
    /// object with nothing to show.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Decoder")
            .field("codec", &self.codec)
            .finish()
    }
}

/// Why a build without the platform decoder cannot decode `codec`.
#[cfg(not(target_os = "macos"))]
fn no_decoder(codec: Codec) -> String {
    format!(
        "{} decoding needs the macOS VideoToolbox decoder, which this build does not have",
        codec.name()
    )
}

/// Hand a picture to the slot. Called from the platform output handler; never
/// panics, because it runs inside the decoder's call stack.
pub(crate) fn deliver(frame: Frame) {
    *lock(&PICTURE) = Some(frame);
}
