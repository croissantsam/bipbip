//! `canPlayType`: which MIME type and codec this engine and machine can play.
//!
//! The answer asks the platform decoder (`swiftforge-video-decode`), so a build
//! without one answers "" instead of promising a picture it cannot show.

use swiftforge_media_codec::mp4::Codec;

/// The codec a `codecs=` parameter names, when this engine knows it.
fn codec_of(token: &str) -> Option<Codec> {
    let token = token.trim().trim_matches('"').to_ascii_lowercase();
    if token.starts_with("avc1") || token.starts_with("avc3") {
        Some(Codec::H264)
    } else if token.starts_with("hvc1") || token.starts_with("hev1") {
        Some(Codec::Hevc)
    } else if token == "vp8" || token.starts_with("vp08") {
        Some(Codec::Vp8)
    } else if token.starts_with("vp09") || token.starts_with("vp9") {
        Some(Codec::Vp9)
    } else if token.starts_with("av01") {
        Some(Codec::Av1)
    } else {
        None
    }
}

/// Which source a `canPlayType` answer reports for `kind` (`video`/`audio`).
///
/// "probably" means the container and the codec are both real on this machine:
/// the answer asks the decoder, so a build without one answers "" instead of
/// promising a picture it cannot show.
pub(crate) fn can_play(tag: &str, kind: &str) -> &'static str {
    let mut parts = kind.split(';');
    let mime = parts.next().unwrap_or("").trim().to_ascii_lowercase();
    let codecs = parts.find_map(|p| p.trim().strip_prefix("codecs="));
    match (tag, mime.as_str()) {
        ("video", "video/x-msvideo") | ("video", "video/avi") => "probably",
        ("audio", "audio/wav") | ("audio", "audio/x-wav") | ("audio", "audio/wave") => "probably",
        // An MP4 this engine can demux: a codec parameter it cannot decode is a
        // "", and a bare `video/mp4` is a "maybe" because the codec is unknown
        // until the file arrives.
        ("video", "video/mp4") => match codecs {
            Some(list) => {
                let supported = list
                    .split(',')
                    .filter_map(codec_of)
                    .any(swiftforge_video_decode::is_supported);
                if supported {
                    "probably"
                } else {
                    ""
                }
            }
            None => "maybe",
        },
        // The demuxer reads WebM and Matroska, so the container is real. The
        // engine decodes H.264, HEVC and AV1 from it; VP8 and VP9 carry no
        // configuration record, so the engine's own decoder cannot start and
        // the answer stays "maybe" (the shell's platform player may show it).
        ("video", "video/webm") | ("video", "video/x-matroska") | ("video", "video/mkv") => {
            match codecs {
                Some(list) => {
                    let named: Vec<Codec> = list.split(',').filter_map(codec_of).collect();
                    let tokens = list.split(',').filter(|t| !t.trim().is_empty()).count();
                    if named.is_empty() || named.len() != tokens {
                        ""
                    } else if named.iter().all(|c| {
                        matches!(c, Codec::H264 | Codec::Hevc | Codec::Av1)
                            && swiftforge_video_decode::is_supported(*c)
                    }) {
                        "probably"
                    } else {
                        "maybe"
                    }
                }
                None => "maybe",
            }
        }
        _ => "",
    }
}
