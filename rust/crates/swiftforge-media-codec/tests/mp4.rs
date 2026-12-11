//! The MP4 demuxer against real files.
//!
//! The fixtures are one second of a solid red 64x64 picture at 10 fps, written
//! by ffmpeg from `color=c=red:s=64x64:r=10:d=1` with `-g 10` (one key frame,
//! the other nine samples predicted) and `-movflags +faststart`:
//!
//! ```text
//! ffmpeg -f lavfi -i color=c=red:s=64x64:r=10:d=1 -pix_fmt yuv420p \
//!        -c:v libx264 -profile:v baseline -g 10 -movflags +faststart red-h264.mp4
//! ffmpeg -f lavfi -i color=c=red:s=64x64:r=10:d=1 -pix_fmt yuv420p \
//!        -c:v libvpx-vp9 -g 10 red-vp9.mp4
//! ffmpeg -f lavfi -i color=c=red:s=64x64:r=10:d=1 -pix_fmt yuv420p \
//!        -c:v libsvtav1 -cpu-used 8 -g 10 red-av1.mp4
//! ```
//!
//! They are test inputs, not build output: the decode tests read the same bytes.

use swiftforge_media_codec::mp4::{is_mp4, video_track, Codec};

const H264: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../fixtures/media/red-h264.mp4"
));
const VP9: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../fixtures/media/red-vp9.mp4"
));
const AV1: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../fixtures/media/red-av1.mp4"
));

#[test]
fn an_h264_mp4_names_its_track_and_every_sample() {
    // The element reads duration, size and samples from here: a demuxer that
    // guessed one of them would play the wrong slice of the file.
    assert!(is_mp4(H264));
    let track = video_track(H264).expect("the H.264 fixture demuxes");
    assert_eq!(track.codec, Codec::H264);
    assert_eq!((track.width, track.height), (64, 64));
    assert!((track.duration - 1.0).abs() < 0.001, "one second: {}", track.duration);
    assert_eq!(track.samples.len(), 10, "ten frames at 10 fps");
    assert_eq!(track.nal_length_size, 4, "an avcC stream is length-prefixed");
    assert_eq!(track.parameter_sets.len(), 2, "one SPS and one PPS");
    assert_eq!(track.parameter_sets[0][0] & 0x1f, 7, "the first set is an SPS");
    assert_eq!(track.parameter_sets[1][0] & 0x1f, 8, "the second is a PPS");
    assert!(track.samples[0].key, "the first sample is the key frame");
    assert!(track.samples[1..].iter().all(|s| !s.key), "-g 10 writes one");
    assert!(
        track.samples[0].cts.abs() < 0.001,
        "presentation starts at zero: {}",
        track.samples[0].cts
    );
    let last = track.samples.last().expect("samples");
    assert!((last.cts - 0.9).abs() < 0.001, "the last frame is at 0.9 s: {}", last.cts);
    // Every sample must point at bytes the file really holds.
    for sample in &track.samples {
        let bytes = track
            .sample_bytes(H264, track.samples.iter().position(|s| s == sample).unwrap())
            .expect("the sample's bytes are in the file");
        assert!(!bytes.is_empty());
    }
}

#[test]
fn a_vp9_and_an_av1_mp4_are_named_by_their_sample_entry() {
    // VP9 and AV1 cannot reach a decoder without their configuration record, so
    // the entry name and the record are one fact: a track that named the codec
    // and lost the record would fail at the first frame instead of here.
    let vp9 = video_track(VP9).expect("the VP9 fixture demuxes");
    assert_eq!(vp9.codec, Codec::Vp9);
    assert_eq!((vp9.width, vp9.height), (64, 64));
    assert!(vp9.config.len() >= 12, "a vpcC record: {} bytes", vp9.config.len());

    let av1 = video_track(AV1).expect("the AV1 fixture demuxes");
    assert_eq!(av1.codec, Codec::Av1);
    assert_eq!((av1.width, av1.height), (64, 64));
    assert!(!av1.config.is_empty(), "an av1C record");
}

#[test]
fn a_time_maps_to_the_sample_that_covers_it() {
    let track = video_track(H264).expect("demux");
    assert_eq!(track.sample_at(0.0), Some(0));
    assert_eq!(track.sample_at(0.05), Some(0), "the first frame lasts 0.1 s");
    assert_eq!(track.sample_at(0.35), Some(3));
    assert_eq!(track.sample_at(5.0), Some(9), "past the end stays on the last frame");
    assert_eq!(track.key_before(7), Some(0), "the only key frame is the first");
}

#[test]
fn a_file_that_is_not_an_mp4_is_refused() {
    assert!(!is_mp4(b"RIFF\x00\x00\x00\x00WAVEfmt "));
    assert!(video_track(b"not a file at all").is_none());
}
