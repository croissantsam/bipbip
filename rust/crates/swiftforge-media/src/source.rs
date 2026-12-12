//! An element's source: a container read to samples, or a live stream.
//!
//! The state record in `element` owns the transport; this module owns what the
//! transport plays. A coded track (MP4, WebM, Matroska) keeps its bytes and
//! decodes a sample when the playhead reaches it; a `srcObject` stream asks its
//! host for the current picture each time the page paints.
//!
//! Splitting this out keeps `element.rs` under the file limit while the stream
//! source is added: the element never learns where a picture came from.

use std::rc::Rc;

use swiftforge_media_codec::avi::Avi;
use swiftforge_media_codec::mp4::{self, Codec, VideoTrack};
use swiftforge_media_codec::wav;
use swiftforge_media_codec::webm;
use swiftforge_video_decode::{Decoder, Frame};

/// A live picture from a `srcObject` stream: its size, its RGBA bytes and the
/// time the source reports. `None` while the stream has no picture.
pub type StreamSource = Rc<dyn Fn() -> Option<(u32, u32, Vec<u8>, f64)>>;

/// The decoded source of an element.
pub(crate) enum Source {
    /// No source yet, or a source that failed (`error` says which).
    None,
    /// An MJPEG AVI: its frames, in order.
    Video { avi: Avi, duration: f64 },
    /// PCM audio: the decoded wave, so a captured stream's audio track has the
    /// element's own samples and not a placeholder.
    Audio { wav: wav::Wav },
    /// A coded video track (MP4, WebM or Matroska) the platform decoder takes.
    /// The file's bytes stay here because a sample is decoded when the playhead
    /// reaches it, not when the source loads.
    Coded {
        track: VideoTrack,
        /// `None` when the platform decoder would not start: the metadata is
        /// there, the picture is not (the shell's player draws it, ADR 0066).
        decoder: Option<Decoder>,
        data: Vec<u8>,
        /// The picture in hand: which sample it is, and the picture itself.
        frame: Option<(usize, Frame)>,
        /// The last sample the decoder has already seen, so playing forward
        /// decodes each sample once instead of from the key frame every time.
        decoded_upto: Option<usize>,
        /// Bumped every time a different picture is decoded, so the page's
        /// damage diff sees the new pixels.
        version: u64,
    },
    /// A live stream (`video.srcObject = mediaStream`): the picture comes from
    /// the stream each time it is asked for, and the element owns no file.
    Stream {
        source: StreamSource,
        /// The last picture handed out, so repainting the same one keeps its
        /// version and fires no frame callback.
        frame: Option<Frame>,
        version: u64,
    },
}

impl Source {
    /// How long the source runs. A live stream has no end.
    pub(crate) fn duration(&self) -> f64 {
        match self {
            Source::Video { duration, .. } => *duration,
            Source::Audio { wav } => wav.duration(),
            Source::Coded { track, .. } => track.duration,
            Source::Stream { .. } => f64::INFINITY,
            Source::None => 0.0,
        }
    }

    /// `HAVE_NOTHING` until a source loads, then `HAVE_ENOUGH_DATA`. A failed
    /// source stays at 0: it has no data, only an `error`. A video whose decoder
    /// could not start has its container's metadata and no picture, which is
    /// `HAVE_METADATA` (ADR 0066: the shell plays that one). A stream with no
    /// picture yet is `HAVE_CURRENT_DATA` only when it has one.
    pub(crate) fn ready_state(&self) -> f64 {
        match self {
            Source::None => 0.0,
            Source::Coded { decoder: None, .. } => 1.0,
            Source::Stream { frame: None, .. } => 2.0,
            _ => 4.0,
        }
    }

    /// The pixel size the source names, for `videoWidth`/`videoHeight`. A source
    /// that names none answers 0, as a browser does before the first frame.
    pub(crate) fn decode_size(&self) -> (u32, u32) {
        match self {
            Source::Video { avi: a, .. } => (a.width, a.height),
            Source::Coded { track, .. } => (track.width, track.height),
            Source::Stream {
                frame: Some(frame), ..
            } => (frame.width, frame.height),
            _ => (0, 0),
        }
    }

    /// The element's own sound, when its source carries PCM.
    pub(crate) fn audio(&self) -> Option<&wav::Wav> {
        match self {
            Source::Audio { wav } => Some(wav),
            _ => None,
        }
    }

    /// The picture the element shows at `seconds`, decoding what is missing.
    ///
    /// Playing forward decodes only the samples between the picture in hand and
    /// the target. A seek backwards resets the decoder, because the pictures in
    /// hand refer to frames it no longer has. A stream ignores `seconds`: its
    /// source decides which picture is current.
    pub(crate) fn picture_at(&mut self, seconds: f64) -> Option<(u64, u32, u32, Vec<u8>)> {
        match self {
            Source::Coded {
                track,
                decoder,
                data,
                frame,
                decoded_upto,
                version,
            } => {
                // No decoder, no picture: the container was read, the frames
                // were not.
                let decoder = decoder.as_mut()?;
                let target = track.sample_at(seconds)?;
                if let Some((index, have)) = frame.as_ref() {
                    if *index == target {
                        return Some((*version, have.width, have.height, have.rgba.clone()));
                    }
                }
                // Continue from the picture in hand, or restart at the key frame
                // before the target: a picture refers to the ones decoded before
                // it.
                let from = match decoded_upto {
                    Some(seen) if *seen < target && frame.is_some() => *seen + 1,
                    _ => {
                        decoder.reset();
                        *decoded_upto = None;
                        track.key_before(target)?
                    }
                };
                let mut decoded = frame.as_ref().map(|(_, picture)| picture.clone());
                for i in from..=target {
                    let bytes = track.sample_bytes(data, i)?;
                    match decoder.decode(bytes) {
                        Ok(Some(picture)) => decoded = Some(picture),
                        Ok(None) => {}
                        Err(_) => break,
                    }
                    *decoded_upto = Some(i);
                }
                let picture = decoded?;
                *version += 1;
                let answer = (*version, picture.width, picture.height, picture.rgba.clone());
                *frame = Some((target, picture));
                Some(answer)
            }
            Source::Stream {
                source,
                frame,
                version,
            } => {
                let (width, height, rgba, _time) = source()?;
                if let Some(have) = frame {
                    if have.width == width && have.height == height && have.rgba == rgba {
                        return Some((*version, width, height, rgba));
                    }
                }
                *version += 1;
                *frame = Some(Frame {
                    width,
                    height,
                    rgba: rgba.clone(),
                });
                Some((*version, width, height, rgba))
            }
            _ => None,
        }
    }
}

/// Load the video track of an MP4. The bytes stay with the source: a sample is
/// decoded when the playhead reaches it.
pub(crate) fn load_mp4(bytes: Vec<u8>) -> Result<Source, String> {
    let track = mp4::video_track(&bytes)
        .ok_or_else(|| "the MP4 carries no video track this engine reads".to_string())?;
    if !swiftforge_video_decode::is_supported(track.codec) {
        return Err(format!(
            "{} video is not decodable on this machine",
            track.codec.name()
        ));
    }
    // The decoder is only for the picture. A confined renderer cannot start the
    // codec service, and the shell's player draws that picture instead (ADR
    // 0066), so a decoder that refuses leaves the metadata and no error.
    let decoder = Decoder::new(&track).ok();
    Ok(Source::Coded {
        track,
        decoder,
        data: bytes,
        frame: None,
        decoded_upto: None,
        version: 0,
    })
}

/// Load the video track of a WebM or Matroska file.
///
/// The container is read for every track this crate names. The picture needs a
/// decoder and the configuration record it takes: H.264 and HEVC carry theirs
/// in `CodecPrivate` (the same `avcC`/`hvcC` an MP4 has), AV1 its `av1C`. VP8
/// and VP9 carry none, so the decoder stays absent while the metadata, the
/// duration and the samples are real; the shell's platform player shows the
/// picture (ADR 0066).
pub(crate) fn load_webm(bytes: Vec<u8>) -> Result<Source, String> {
    let track = webm::video_track(&bytes)
        .ok_or_else(|| "the file has no WebM/Matroska video track this engine reads".to_string())?;
    if !swiftforge_video_decode::is_supported(track.codec)
        && !matches!(track.codec, Codec::Vp8 | Codec::Vp9)
    {
        return Err(format!(
            "{} video is not decodable on this machine",
            track.codec.name()
        ));
    }
    let decoder = if track.config.is_empty() {
        None
    } else {
        Decoder::new(&track).ok()
    };
    Ok(Source::Coded {
        track,
        decoder,
        data: bytes,
        frame: None,
        decoded_upto: None,
        version: 0,
    })
}
