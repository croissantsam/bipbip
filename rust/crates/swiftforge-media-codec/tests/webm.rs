//! WebM and Matroska demuxing: the video track, its samples and the
//! configuration a platform decoder needs.
//!
//! Fixtures are one second of a solid red 64x64 picture at 10 fps, one key
//! frame and nine predicted samples (`fixtures/media/README.md`). A container
//! that is half-read would give a page a wrong size, a wrong duration or a
//! sample that starts mid-frame, so each answer here is checked against the
//! file's own header.

use swiftforge_media_codec::mp4::Codec;
use swiftforge_media_codec::webm;

const VP9: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../fixtures/media/red-vp9.webm"
));
const VP8: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../fixtures/media/red-vp8.webm"
));
const AV1: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../fixtures/media/red-av1.webm"
));
const H264_MKV: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../fixtures/media/red-h264.mkv"
));

fn samples_are_whole(track: &swiftforge_media_codec::mp4::VideoTrack, file: &[u8]) {
    for index in 0..track.samples.len() {
        let bytes = track
            .sample_bytes(file, index)
            .unwrap_or_else(|| panic!("sample {index} is outside the file"));
        assert!(!bytes.is_empty(), "sample {index} is empty");
    }
}

#[test]
fn a_webm_names_its_video_track_size_duration_and_samples() {
    assert!(webm::is_webm(VP9), "a WebM header was not recognised");
    let track = webm::video_track(VP9).expect("no video track");
    assert_eq!(track.codec, Codec::Vp9);
    assert_eq!((track.width, track.height), (64, 64));
    assert!(
        (track.duration - 1.0).abs() < 0.01,
        "duration {} is not the file's one second",
        track.duration
    );
    assert_eq!(track.samples.len(), 10, "one second at 10 fps");
    assert!(track.samples[0].key, "the first frame is the key frame");
    assert!(
        track.samples[1..].iter().all(|s| !s.key),
        "only the first frame is a random access point"
    );
    assert!(
        track.samples.windows(2).all(|w| w[1].cts > w[0].cts),
        "the samples are not in presentation order"
    );
    samples_are_whole(&track, VP9);
    assert!(
        track.config.is_empty(),
        "VP9 in WebM carries no configuration record"
    );
}

#[test]
fn a_matroska_h264_track_carries_the_record_a_decoder_needs() {
    assert!(webm::is_webm(H264_MKV), "a Matroska header was not recognised");
    let track = webm::video_track(H264_MKV).expect("no video track");
    assert_eq!(track.codec, Codec::H264);
    assert_eq!((track.width, track.height), (64, 64));
    assert_eq!(
        track.config.first(),
        Some(&1),
        "the CodecPrivate is not an avcC record"
    );
    assert!(
        track.parameter_sets.len() >= 2,
        "the record names no SPS/PPS pair"
    );
    assert_eq!(track.nal_length_size, 4);
    assert_eq!(track.samples.len(), 10);
    assert!(track.samples[0].key);
    samples_are_whole(&track, H264_MKV);
}

#[test]
fn a_webm_av1_track_carries_its_configuration_record() {
    let track = webm::video_track(AV1).expect("no video track");
    assert_eq!(track.codec, Codec::Av1);
    assert_eq!((track.width, track.height), (64, 64));
    assert!(
        !track.config.is_empty(),
        "AV1 in WebM stores its av1C record in CodecPrivate"
    );
    assert_eq!(track.samples.len(), 10);
    samples_are_whole(&track, AV1);
}

#[test]
fn a_webm_vp8_track_is_named_without_a_decoder_configuration() {
    let track = webm::video_track(VP8).expect("no video track");
    assert_eq!(track.codec, Codec::Vp8);
    assert_eq!((track.width, track.height), (64, 64));
    assert!(
        track.config.is_empty(),
        "VP8 in WebM carries no configuration record"
    );
    assert_eq!(track.samples.len(), 10);
    samples_are_whole(&track, VP8);
}

/// A file that is cut short, or is not a container at all, must answer "no
/// track" instead of panicking: a page can hand the engine any bytes it likes,
/// and a panic here would take the tab with it.
#[test]
fn truncated_and_random_bytes_do_not_panic() {
    for (name, file) in [
        ("webm vp9", VP9),
        ("webm vp8", VP8),
        ("webm av1", AV1),
        ("matroska h264", H264_MKV),
    ] {
        // Every prefix, so an element that ends mid-payload is read too.
        for len in 0..file.len() {
            let _ = webm::is_webm(&file[..len]);
            let _ = webm::video_track(&file[..len]);
        }
        // One byte at a time replaced by the value that most often breaks a
        // variable-size integer: a size of all ones, and a zero.
        for at in 0..file.len() {
            for byte in [0x00, 0xFF] {
                let mut bytes = file.to_vec();
                bytes[at] = byte;
                let _ = webm::is_webm(&bytes);
                let _ = webm::video_track(&bytes);
                assert!(true, "{name}: no panic on byte {at}");
            }
        }
    }
    // Deterministic pseudo-random buffers, including sizes that look like an
    // EBML header, so the walk meets element ids and sizes it never saw.
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for _ in 0..2_000 {
        let len = (next() % 512) as usize;
        let mut bytes: Vec<u8> = (0..len).map(|_| (next() & 0xFF) as u8).collect();
        if len > 4 {
            bytes[..4].copy_from_slice(&[0x1A, 0x45, 0xDF, 0xA3]);
        }
        let _ = webm::is_webm(&bytes);
        let _ = webm::video_track(&bytes);
    }
}

#[test]
fn a_file_that_is_not_webm_or_matroska_names_no_track() {
    assert!(!webm::is_webm(b"not an EBML file"));
    assert!(webm::video_track(b"not an EBML file").is_none());
    // A truncated header describes no samples, so it is refused rather than
    // read as an empty video.
    assert!(webm::video_track(&VP9[..100]).is_none());
}
