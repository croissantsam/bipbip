//! WebM and Matroska (EBML) demuxing: the video track a platform decoder takes.
//!
//! The file is a tree of EBML elements: an `EBML` header names the document
//! type (`webm` or `matroska`), the `Segment` holds `Info` (the timecode scale
//! and the duration) and `Tracks` (each track's number, type, codec and private
//! configuration), then one `Cluster` per group of blocks. A `SimpleBlock` or a
//! `BlockGroup` carries one frame: its track number, its time relative to the
//! cluster and, in the block's flags, whether it is a key frame.
//!
//! Only what a decoder needs is read: the first video track, its size, its
//! codec, the configuration record its `CodecPrivate` carries (`avcC`, `hvcC`,
//! `av1C`) and its samples. A file with no video track, or with a video block
//! this reader cannot split (lacing), is refused rather than half-read.
//!
//! VP8 and VP9 carry no configuration record in WebM, and the engine's platform
//! decoder needs one; the track is still named, with its size, its duration and
//! its samples, and the shell's platform player shows the picture. That limit is
//! reported by the caller, never hidden here.

use crate::mp4::{Codec, Sample, VideoTrack};

const EBML: u32 = 0x1A45_DFA3;
const DOC_TYPE: u32 = 0x4282;
const SEGMENT: u32 = 0x1853_8067;
const INFO: u32 = 0x1549_A966;
const TIMECODE_SCALE: u32 = 0x2AD7_B1;
const DURATION: u32 = 0x4489;
const TRACKS: u32 = 0x1654_AE6B;
const TRACK_ENTRY: u32 = 0xAE;
const TRACK_NUMBER: u32 = 0xD7;
const TRACK_TYPE: u32 = 0x83;
const CODEC_ID: u32 = 0x86;
const CODEC_PRIVATE: u32 = 0x63A2;
const VIDEO: u32 = 0xE0;
const PIXEL_WIDTH: u32 = 0xB0;
const PIXEL_HEIGHT: u32 = 0xBA;
const CLUSTER: u32 = 0x1F43_B675;
const CLUSTER_TIMECODE: u32 = 0xE7;
const SIMPLE_BLOCK: u32 = 0xA3;
const BLOCK_GROUP: u32 = 0xA0;
const BLOCK: u32 = 0xA1;
const REFERENCE_BLOCK: u32 = 0xFB;

/// One EBML element: its identifier and the byte range of its payload.
#[derive(Clone, Copy, Debug)]
struct Elem {
    id: u32,
    start: usize,
    end: usize,
}

fn payload<'a>(data: &'a [u8], el: &Elem) -> &'a [u8] {
    &data[el.start..el.end]
}

/// A variable-size integer: its value and how many bytes it took.
///
/// An identifier keeps its marker bit (`0x1A45DFA3` is `EBML`); a size drops it.
/// A value whose bits are all one is the "unknown size" marker and answers
/// `None` inside the outer `Some`.
fn read_vint(data: &[u8], at: usize, keep_marker: bool) -> Option<(u64, usize)> {
    let first = *data.get(at)?;
    let len = first.leading_zeros() as usize + 1;
    if len > 8 {
        return None;
    }
    let mut value = u64::from(first);
    for i in 1..len {
        value = (value << 8) | u64::from(*data.get(at + i)?);
    }
    if !keep_marker {
        let marker = 1u64 << (7 * len);
        if value < marker {
            return None;
        }
        value &= marker - 1;
    }
    Some((value, len))
}

fn read_size(data: &[u8], at: usize) -> Option<(Option<u64>, usize)> {
    let first = *data.get(at)?;
    let len = first.leading_zeros() as usize + 1;
    if len > 8 {
        return None;
    }
    let (value, used) = read_vint(data, at, false)?;
    let marker = 1u64 << (7 * len);
    let unknown = value == marker - 1;
    Some((if unknown { None } else { Some(value) }, used))
}

/// The elements that fill `data[from..to]`. A malformed element ends the walk:
/// a truncated file describes no more than it holds.
fn elements(data: &[u8], from: usize, to: usize) -> Vec<Elem> {
    let mut out = Vec::new();
    let mut at = from;
    while at < to {
        let Some((id, id_len)) = read_vint(data, at, true) else {
            break;
        };
        let Ok(id) = u32::try_from(id) else { break };
        let Some((size, size_len)) = read_size(data, at + id_len) else {
            break;
        };
        let start = at + id_len + size_len;
        let end = match size {
            Some(size) => {
                match usize::try_from(size).ok().and_then(|s| start.checked_add(s)) {
                    Some(end) if end <= to => end,
                    _ => break,
                }
            }
            // An unknown size runs to the end of its parent. That is right for
            // the segment, and for a cluster only when it is the last one; the
            // files a site serves carry sizes, and a streamed tail is refused
            // by the sample checks rather than guessed.
            None => to,
        };
        out.push(Elem { id, start, end });
        at = end;
    }
    out
}

fn child(data: &[u8], parent: &Elem, id: u32) -> Option<Elem> {
    elements(data, parent.start, parent.end)
        .into_iter()
        .find(|e| e.id == id)
}

fn children(data: &[u8], parent: &Elem, id: u32) -> Vec<Elem> {
    elements(data, parent.start, parent.end)
        .into_iter()
        .filter(|e| e.id == id)
        .collect()
}

/// An unsigned big-endian integer, up to eight bytes.
fn uint(data: &[u8], el: &Elem) -> Option<u64> {
    let bytes = payload(data, el);
    if bytes.is_empty() || bytes.len() > 8 {
        return None;
    }
    Some(bytes.iter().fold(0u64, |acc, b| (acc << 8) | u64::from(*b)))
}

/// A float of four or eight bytes. Matroska allows both.
fn float(data: &[u8], el: &Elem) -> Option<f64> {
    match payload(data, el) {
        bytes if bytes.len() == 4 => Some(f64::from(f32::from_be_bytes(
            bytes.try_into().ok()?,
        ))),
        bytes if bytes.len() == 8 => Some(f64::from_be_bytes(bytes.try_into().ok()?)),
        _ => None,
    }
}

/// A UTF-8 string with its padding removed.
fn text(data: &[u8], el: &Elem) -> Option<String> {
    let bytes = payload(data, el);
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    std::str::from_utf8(&bytes[..end]).ok().map(str::to_string)
}

/// Whether `bytes` is a WebM or Matroska file: an EBML header whose document
/// type is one of the two.
pub fn is_webm(bytes: &[u8]) -> bool {
    let top = elements(bytes, 0, bytes.len());
    let Some(ebml) = top.iter().find(|e| e.id == EBML) else {
        return false;
    };
    child(bytes, ebml, DOC_TYPE)
        .and_then(|e| text(bytes, &e))
        .map(|kind| kind == "webm" || kind == "matroska")
        .unwrap_or(false)
}

/// The codec a Matroska `CodecID` names, when this engine knows it.
fn codec_of(id: &str) -> Option<Codec> {
    match id {
        "V_VP8" => Some(Codec::Vp8),
        "V_VP9" => Some(Codec::Vp9),
        "V_AV1" => Some(Codec::Av1),
        "V_MPEG4/ISO/AVC" => Some(Codec::H264),
        "V_MPEGH/ISO/HEVC" => Some(Codec::Hevc),
        _ => None,
    }
}

/// The video track of a WebM or Matroska file, or `None` when it has none this
/// crate reads.
pub fn video_track(bytes: &[u8]) -> Option<VideoTrack> {
    let top = elements(bytes, 0, bytes.len());
    let segment = top.iter().find(|e| e.id == SEGMENT)?;
    let sections = elements(bytes, segment.start, segment.end);

    let (scale, duration_units) = match sections.iter().find(|e| e.id == INFO) {
        Some(info) => {
            let scale = child(bytes, info, TIMECODE_SCALE)
                .and_then(|e| uint(bytes, &e))
                .filter(|n| *n > 0)
                .unwrap_or(1_000_000);
            let duration = child(bytes, info, DURATION).and_then(|e| float(bytes, &e));
            (scale, duration)
        }
        None => (1_000_000, None),
    };

    let tracks = sections.iter().find(|e| e.id == TRACKS)?;
    let (number, mut track) = read_video_track(bytes, tracks, scale, duration_units)?;

    let clusters = children(bytes, segment, CLUSTER);
    if clusters.is_empty() {
        return None;
    }
    track.samples = read_samples(bytes, &clusters, number, scale)?;
    if track.samples.is_empty() {
        return None;
    }
    if track.duration <= 0.0 {
        // No `Info` duration: the last sample names the length the file has,
        // plus one default frame when the track declares one.
        let last = track.samples.iter().map(|s| s.cts).fold(0.0, f64::max);
        track.duration = last;
    }
    Some(track)
}

/// The first video track of the `Tracks` section, with its number.
fn read_video_track(
    bytes: &[u8],
    tracks: &Elem,
    scale: u64,
    duration_units: Option<f64>,
) -> Option<(u64, VideoTrack)> {
    for entry in children(bytes, tracks, TRACK_ENTRY) {
        if child(bytes, &entry, TRACK_TYPE).and_then(|e| uint(bytes, &e)) != Some(1) {
            continue;
        }
        let Some(number) = child(bytes, &entry, TRACK_NUMBER).and_then(|e| uint(bytes, &e)) else {
            continue;
        };
        let Some(codec_id) = child(bytes, &entry, CODEC_ID).and_then(|e| text(bytes, &e)) else {
            continue;
        };
        let Some(codec) = codec_of(&codec_id) else {
            continue;
        };
        let Some(video) = child(bytes, &entry, VIDEO) else {
            continue;
        };
        let width = child(bytes, &video, PIXEL_WIDTH)
            .and_then(|e| uint(bytes, &e))
            .unwrap_or(0) as u32;
        let height = child(bytes, &video, PIXEL_HEIGHT)
            .and_then(|e| uint(bytes, &e))
            .unwrap_or(0) as u32;
        let private = child(bytes, &entry, CODEC_PRIVATE)
            .map(|e| payload(bytes, &e).to_vec())
            .unwrap_or_default();
        let (config, parameter_sets, nal_length_size) = match codec {
            // Matroska stores the `avcC`/`hvcC` record in `CodecPrivate`, the
            // same bytes an MP4 sample entry carries.
            Codec::H264 => {
                let (sets, length) = crate::mp4::read_avcc(&private);
                (private, sets, length)
            }
            Codec::Hevc => (private.clone(), crate::mp4::read_hvcc(&private), 4),
            // AV1 stores the `av1C` record itself; VP8/VP9 store nothing.
            _ => (private, Vec::new(), 4),
        };
        let duration = match duration_units {
            Some(units) if units.is_finite() && units > 0.0 => {
                units * scale as f64 / 1_000_000_000.0
            }
            _ => 0.0,
        };
        let track = VideoTrack {
            codec,
            width,
            height,
            duration,
            config,
            parameter_sets,
            nal_length_size,
            samples: Vec::new(),
        };
        return Some((number, track));
    }
    None
}

/// Every video sample of `clusters`, in file order.
///
/// A block of another track is skipped. A laced video block is refused: its
/// frames share one block, and reading one of them as the whole block would
/// hand the decoder a picture that is not there.
fn read_samples(
    bytes: &[u8],
    clusters: &[Elem],
    number: u64,
    scale: u64,
) -> Option<Vec<Sample>> {
    let mut samples = Vec::new();
    for cluster in clusters {
        let cluster_time = child(bytes, cluster, CLUSTER_TIMECODE)
            .and_then(|e| uint(bytes, &e))
            .unwrap_or(0) as f64;
        for el in elements(bytes, cluster.start, cluster.end) {
            match el.id {
                SIMPLE_BLOCK => {
                    let block = block_sample(bytes, &el, number, cluster_time, scale, None)?;
                    samples.extend(block);
                }
                BLOCK_GROUP => {
                    let key = child(bytes, &el, REFERENCE_BLOCK).is_none();
                    let Some(block) = child(bytes, &el, BLOCK) else {
                        continue;
                    };
                    let sample =
                        block_sample(bytes, &block, number, cluster_time, scale, Some(key));
                    samples.extend(sample?);
                }
                _ => {}
            }
        }
    }
    Some(samples)
}

/// One block as a sample, an empty list when it belongs to another track, and
/// `None` when it is a video block this reader cannot split (lacing).
fn block_sample(
    bytes: &[u8],
    el: &Elem,
    number: u64,
    cluster_time: f64,
    scale: u64,
    key: Option<bool>,
) -> Option<Vec<Sample>> {
    let (track, track_len) = read_vint(bytes, el.start, false)?;
    if track != number {
        return Some(Vec::new());
    }
    let at = el.start + track_len;
    let relative = i16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?);
    let flags = *bytes.get(at + 2)?;
    if flags & 0x06 != 0 {
        // Lacing: the block holds more than one frame.
        return None;
    }
    let payload_at = at + 3;
    if payload_at > el.end {
        return None;
    }
    let when = ((cluster_time + f64::from(relative)).max(0.0)) * scale as f64 / 1_000_000_000.0;
    Some(vec![Sample {
        offset: payload_at as u64,
        size: (el.end - payload_at) as u32,
        dts: when,
        cts: when,
        key: key.unwrap_or(flags & 0x80 != 0),
    }])
}
