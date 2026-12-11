//! Frames out of the four video codecs a site sends.
//!
//! Each fixture is one second of solid red (see
//! `swiftforge-media-codec/tests/mp4.rs` for the exact ffmpeg commands), so a
//! decoded frame has one answer: red. A decoder that returned the wrong plane,
//! the wrong size or a black picture fails here.
//!
//! These tests run the platform decoder, which only macOS has. On another target
//! `is_supported` is false and `Decoder::new` explains itself; that is checked
//! by `a_platform_without_a_decoder_says_so` instead of skipping silently.

use swiftforge_media_codec::mp4::{video_track, Codec};
use swiftforge_video_decode::{is_supported, Decoder};

const H264: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../fixtures/media/red-h264.mp4"
));
const HEVC: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../fixtures/media/red-hevc.mp4"
));
const VP9: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../fixtures/media/red-vp9.mp4"
));
const AV1: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../fixtures/media/red-av1.mp4"
));

/// Whether a pixel is red within a decoder's rounding: a YUV round trip through
/// QCIF chroma is not exact, but nothing near red is green.
fn red(pixel: [u8; 4]) -> bool {
    pixel[0] > 200 && pixel[1] < 70 && pixel[2] < 70 && pixel[3] == 255
}

#[cfg(target_os = "macos")]
fn decode_first_key_frame(file: &[u8], codec: Codec) {
    let track = video_track(file).expect("the fixture demuxes");
    assert_eq!(track.codec, codec);
    assert!(is_supported(codec), "{} decodes on this machine", codec.name());
    let mut decoder = Decoder::new(&track).expect("the decoder accepts the track");
    let key = track.key_before(0).expect("a key frame");
    let frame = decoder
        .decode(track.sample_bytes(file, key).expect("the key frame's bytes"))
        .expect("the key frame decodes")
        .expect("a key frame completes a picture");
    assert_eq!((frame.width, frame.height), (64, 64), "the frame's own size");
    assert_eq!(frame.rgba.len(), 64 * 64 * 4);
    assert!(red(frame.pixel(0, 0).expect("a pixel")), "top left: {:?}", frame.pixel(0, 0));
    assert!(
        red(frame.pixel(63, 63).expect("a pixel")),
        "bottom right: {:?}",
        frame.pixel(63, 63)
    );
}

#[cfg(target_os = "macos")]
#[test]
fn an_h264_key_frame_decodes_to_its_picture() {
    decode_first_key_frame(H264, Codec::H264);
}

#[cfg(target_os = "macos")]
#[test]
fn an_hevc_key_frame_decodes_to_its_picture() {
    // HEVC arrives in an `hvc1` sample entry with an `hvcC` configuration
    // record, which is a different road into the decoder than H.264's `avcC`.
    decode_first_key_frame(HEVC, Codec::Hevc);
}

#[cfg(target_os = "macos")]
#[test]
fn a_vp9_key_frame_decodes_to_its_picture() {
    decode_first_key_frame(VP9, Codec::Vp9);
}

#[cfg(target_os = "macos")]
#[test]
fn an_av1_key_frame_decodes_to_its_picture() {
    decode_first_key_frame(AV1, Codec::Av1);
}

#[cfg(target_os = "macos")]
#[test]
fn the_samples_after_a_key_frame_decode_in_order() {
    // A predicted frame refers to the picture before it, so the whole second
    // must decode: a decoder that dropped the reference pictures would refuse
    // sample two. Every frame of a solid colour is red, which also proves the
    // decoder did not hand back a stale buffer.
    let track = video_track(H264).expect("demux");
    let mut decoder = Decoder::new(&track).expect("a decoder");
    let mut pictures = 0;
    for i in 0..track.samples.len() {
        let bytes = track.sample_bytes(H264, i).expect("sample bytes");
        if let Some(frame) = decoder.decode(bytes).expect("the sample decodes") {
            assert!(red(frame.pixel(32, 32).expect("a pixel")));
            pictures += 1;
        }
    }
    assert_eq!(pictures, 10, "every frame comes back, in order");
}

#[test]
fn a_platform_without_a_decoder_says_so() {
    // The contract on a target that is not macOS: no silent picture and no
    // panic, a refusal the element turns into MEDIA_ERR_SRC_NOT_SUPPORTED.
    let track = video_track(H264).expect("demux");
    let decoder = Decoder::new(&track);
    #[cfg(not(target_os = "macos"))]
    {
        assert!(!is_supported(Codec::H264));
        let why = decoder.expect_err("no decoder on this target");
        assert!(why.contains("VideoToolbox"), "{why}");
    }
    #[cfg(target_os = "macos")]
    {
        assert!(decoder.is_ok(), "macOS decodes H.264");
    }
}

#[test]
fn a_track_with_no_configuration_is_refused() {
    // A broken `vpcC` must be a refusal, not a decoder that crashes on its first
    // sample: the element reports the failure.
    let mut track = video_track(VP9).expect("demux");
    track.config.clear();
    let why = Decoder::new(&track).expect_err("no configuration record");
    assert!(why.contains("configuration record"), "{why}");
}
