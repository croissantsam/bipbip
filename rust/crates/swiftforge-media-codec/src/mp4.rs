//! ISO base media (`.mp4`) demuxing: the video track a platform decoder takes.
//!
//! The box walk is the whole format: `moov` names the tracks, a `trak` whose
//! `hdlr` is `vide` is the picture, its `stbl` holds the sample table (where
//! each sample sits, how long it lasts, which are key frames) and the sample
//! entry carries the codec configuration record (`avcC`, `hvcC`, `vpcC`,
//! `av1C`) a decoder needs before its first sample.
//!
//! Only what a decoder needs is read: the video track, its codec, its size, its
//! duration and its samples. A file whose track is a codec this list does not
//! name is refused, so the caller reports `MEDIA_ERR_SRC_NOT_SUPPORTED` instead
//! of asking a decoder to guess. Fragmented MP4 (`moof`/`moov` without a sample
//! table) is refused too: its samples live in the fragments, not in `stbl`.

/// A video codec a container may name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    H264,
    Hevc,
    Vp8,
    Vp9,
    Av1,
}

impl Codec {
    /// The name a report and an error message use.
    pub fn name(self) -> &'static str {
        match self {
            Codec::H264 => "H.264",
            Codec::Hevc => "HEVC",
            Codec::Vp8 => "VP8",
            Codec::Vp9 => "VP9",
            Codec::Av1 => "AV1",
        }
    }

    /// The ISO sample entry a track of this codec uses.
    pub fn sample_entry(self) -> &'static str {
        match self {
            Codec::H264 => "avc1",
            Codec::Hevc => "hvc1",
            Codec::Vp8 => "vp08",
            Codec::Vp9 => "vp09",
            Codec::Av1 => "av01",
        }
    }
}

/// One coded sample, in decode order.
#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    /// Where the bytes start in the file.
    pub offset: u64,
    pub size: u32,
    /// Decode time, in seconds from the start of the track.
    pub dts: f64,
    /// Presentation time, in seconds. Equal to `dts` when the track has no
    /// composition offsets, and later than it when it has reordering.
    pub cts: f64,
    /// A random access point: decoding may start here.
    pub key: bool,
}

/// The picture a file carries, as its headers describe it.
#[derive(Clone, Debug)]
pub struct VideoTrack {
    pub codec: Codec,
    /// The size the presentation asks for, from `tkhd`.
    pub width: u32,
    pub height: u32,
    /// The track duration, in seconds.
    pub duration: f64,
    /// The codec configuration record's payload (`avcC`, `hvcC`, `vpcC`,
    /// `av1C`), without its box header.
    pub config: Vec<u8>,
    /// The parameter sets the record carries, for a codec that uses them:
    /// H.264 SPS/PPS, HEVC VPS/SPS/PPS.
    pub parameter_sets: Vec<Vec<u8>>,
    /// How many bytes prefix each NAL unit inside a sample (1, 2 or 4).
    pub nal_length_size: usize,
    pub samples: Vec<Sample>,
}

impl VideoTrack {
    /// The sample's bytes, when the file holds them all.
    pub fn sample_bytes<'a>(&self, file: &'a [u8], index: usize) -> Option<&'a [u8]> {
        let sample = self.samples.get(index)?;
        let start = usize::try_from(sample.offset).ok()?;
        let end = start.checked_add(sample.size as usize)?;
        file.get(start..end)
    }

    /// The sample whose presentation time covers `seconds`: the last one that
    /// starts at or before it. `None` when `seconds` is before the first frame.
    pub fn sample_at(&self, seconds: f64) -> Option<usize> {
        let mut found = None;
        for (i, sample) in self.samples.iter().enumerate() {
            if sample.cts <= seconds + 1e-9 {
                found = Some(i);
            }
        }
        found
    }

    /// The key frame a decoder must start from to present sample `index`: the
    /// last random access point in decode order at or before it.
    pub fn key_before(&self, index: usize) -> Option<usize> {
        self.samples
            .iter()
            .take(index + 1)
            .rposition(|s| s.key)
    }
}

/// One box: its type and the byte range of its payload.
#[derive(Clone, Copy, Debug)]
struct Entry {
    kind: [u8; 4],
    start: usize,
    end: usize,
}

impl Entry {
    fn payload<'a>(&self, data: &'a [u8]) -> &'a [u8] {
        &data[self.start..self.end]
    }
}

fn be16(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn be32(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

fn be64(data: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(data.get(at..at + 8)?.try_into().ok()?))
}

/// The boxes that fill `data[from..to]`. A box whose size runs past the end is
/// dropped, along with everything after it: a truncated file describes no more.
fn entries(data: &[u8], from: usize, to: usize) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut at = from;
    while at + 8 <= to {
        let Some(size32) = be32(data, at) else { break };
        let kind: [u8; 4] = match data.get(at + 4..at + 8).and_then(|k| k.try_into().ok()) {
            Some(k) => k,
            None => break,
        };
        let (header, size) = match size32 {
            0 => (8usize, to - at),
            1 => match be64(data, at + 8) {
                Some(size) if size >= 16 => (16usize, size as usize),
                _ => break,
            },
            n => (8usize, n as usize),
        };
        let end = match at.checked_add(size) {
            Some(end) if size >= header && end <= to => end,
            _ => break,
        };
        out.push(Entry {
            kind,
            start: at + header,
            end,
        });
        at = end;
    }
    out
}

fn child<'a>(data: &'a [u8], parent: &Entry, kind: &[u8; 4]) -> Option<Entry> {
    entries(data, parent.start, parent.end)
        .into_iter()
        .find(|e| &e.kind == kind)
}

fn children(data: &[u8], parent: &Entry) -> Vec<Entry> {
    entries(data, parent.start, parent.end)
}

/// Whether `bytes` starts with an ISO base media header (or a `moov` that comes
/// before the `ftyp`, as a streamed file writes it).
pub fn is_mp4(bytes: &[u8]) -> bool {
    matches!(&bytes.get(4..8), Some(b"ftyp") | Some(b"moov") | Some(b"free") | Some(b"mdat"))
        && entries(bytes, 0, bytes.len())
            .iter()
            .any(|e| &e.kind == b"moov")
}

/// The video track of an MP4 file, or `None` when it has none this crate reads.
pub fn video_track(bytes: &[u8]) -> Option<VideoTrack> {
    let top = entries(bytes, 0, bytes.len());
    let moov = top.iter().find(|e| &e.kind == b"moov")?;
    for trak in children(bytes, moov).iter().filter(|e| &e.kind == b"trak") {
        if let Some(track) = read_track(bytes, trak) {
            return Some(track);
        }
    }
    None
}

/// One `trak`, when it is a picture track with a sample table.
fn read_track(file: &[u8], trak: &Entry) -> Option<VideoTrack> {
    let mdia = child(file, trak, b"mdia")?;
    let hdlr = child(file, &mdia, b"hdlr")?;
    // `hdlr`: version/flags, pre_defined, handler_type.
    if &hdlr.payload(file).get(8..12)? != b"vide" {
        return None;
    }
    let mdhd = child(file, &mdia, b"mdhd")?;
    let (timescale, mdhd_duration) = read_mdhd(&mdhd.payload(file))?;
    if timescale == 0 {
        return None;
    }
    let tkhd = child(file, trak, b"tkhd")?;
    let (tkhd_w, tkhd_h) = read_tkhd_size(&tkhd.payload(file))?;
    let stbl = child(file, &child(file, &mdia, b"minf")?, b"stbl")?;

    let stsd = child(file, &stbl, b"stsd")?;
    let (codec, entry_w, entry_h, config, parameter_sets, nal_length_size) =
        read_sample_entry(file, &stsd)?;

    let sizes = read_stsz(&child(file, &stbl, b"stsz")?.payload(file))?;
    let chunk_offsets = match child(file, &stbl, b"stco") {
        Some(e) => read_stco(&e.payload(file))?,
        None => read_co64(&child(file, &stbl, b"co64")?.payload(file))?,
    };
    let per_chunk = child(file, &stbl, b"stsc")
        .map(|e| read_stsc(&e.payload(file), chunk_offsets.len()))
        .unwrap_or_default();
    let deltas = child(file, &stbl, b"stts").map(|e| read_stts(&e.payload(file))).unwrap_or_default();
    let cts_offsets = child(file, &stbl, b"ctts")
        .map(|e| read_ctts(&e.payload(file)))
        .unwrap_or_default();
    let sync = child(file, &stbl, b"stss").map(|e| read_stss(&e.payload(file)));

    let count = sizes.len();
    if count == 0 {
        return None;
    }
    let dts_ticks = cumulative_times(&deltas, count);
    let ts = f64::from(timescale);
    let mut samples = Vec::with_capacity(count);
    let mut index = 0usize;
    for (chunk, offset) in chunk_offsets.iter().enumerate() {
        let take = per_chunk.get(chunk).copied().unwrap_or(0);
        let mut at = *offset;
        for _ in 0..take {
            if index >= count {
                break;
            }
            let size = sizes[index];
            let dts = dts_ticks[index] / ts;
            let cts = (dts_ticks[index] + cts_offsets.get(index).copied().unwrap_or(0.0)) / ts;
            let key = match &sync {
                Some(list) => list.contains(&(index as u32 + 1)),
                // No `stss` means every sample is a random access point.
                None => true,
            };
            samples.push(Sample {
                offset: at,
                size,
                dts,
                cts,
                key,
            });
            at += u64::from(size);
            index += 1;
        }
        if index >= count {
            break;
        }
    }
    if samples.is_empty() {
        return None;
    }
    let duration = if mdhd_duration > 0.0 {
        mdhd_duration
    } else {
        samples.iter().map(|s| s.cts).fold(0.0, f64::max)
    };
    Some(VideoTrack {
        codec,
        width: if tkhd_w > 0 { tkhd_w } else { entry_w },
        height: if tkhd_h > 0 { tkhd_h } else { entry_h },
        duration,
        config,
        parameter_sets,
        nal_length_size,
        samples,
    })
}

/// `mdhd`: version, then a 32- or 64-bit creation/modification pair, then the
/// timescale and the duration in that timescale.
fn read_mdhd(payload: &[u8]) -> Option<(u32, f64)> {
    let version = *payload.first()?;
    let (timescale_at, duration_at) = if version == 1 { (20, 24) } else { (12, 16) };
    let timescale = be32(payload, timescale_at)?;
    let duration = if version == 1 {
        be64(payload, duration_at)? as f64
    } else {
        f64::from(be32(payload, duration_at)?)
    };
    if timescale == 0 {
        return None;
    }
    Some((
        timescale,
        if duration > 0.0 { duration / f64::from(timescale) } else { 0.0 },
    ))
}

/// `tkhd` ends with the presentation width and height, as 16.16 fixed point.
fn read_tkhd_size(payload: &[u8]) -> Option<(u32, u32)> {
    let len = payload.len();
    if len < 8 {
        return None;
    }
    let width = be32(payload, len - 8)? >> 16;
    let height = be32(payload, len - 4)? >> 16;
    Some((width, height))
}

/// What a sample entry names: the codec, the size it declares, the codec
/// configuration record and the parameter sets inside it.
#[allow(clippy::type_complexity)]
fn read_sample_entry(
    file: &[u8],
    stsd: &Entry,
) -> Option<(Codec, u32, u32, Vec<u8>, Vec<Vec<u8>>, usize)> {
    // version/flags, entry_count, then the first entry.
    let first = entries(file, stsd.start + 8, stsd.end).into_iter().next()?;
    let codec = match &first.kind {
        b"avc1" | b"avc3" => Codec::H264,
        b"hvc1" | b"hev1" => Codec::Hevc,
        b"vp09" => Codec::Vp9,
        b"av01" => Codec::Av1,
        _ => return None,
    };
    // The entry's own header (size + type) is inside the stsd payload, so the
    // fixed fields sit at fixed offsets from the entry's start: 32 for the
    // width, 34 for the height, and the box list begins after the 78 bytes of
    // `VisualSampleEntry` fields that follow the 8-byte header.
    let base = first.start - 8;
    let width = u32::from(be16(file, base + 32)?);
    let height = u32::from(be16(file, base + 34)?);
    let config_kind = match codec {
        Codec::H264 => b"avcC",
        Codec::Hevc => b"hvcC",
        Codec::Vp8 | Codec::Vp9 => b"vpcC",
        Codec::Av1 => b"av1C",
    };
    let config = entries(file, (base + 86).min(first.end), first.end)
        .into_iter()
        .find(|e| &e.kind == config_kind)
        .map(|e| e.payload(file).to_vec())
        .unwrap_or_default();
    let (parameter_sets, nal_length_size) = match codec {
        Codec::H264 => read_avcc(&config),
        Codec::Hevc => (read_hvcc(&config), 4),
        _ => (Vec::new(), 4),
    };
    Some((codec, width, height, config, parameter_sets, nal_length_size))
}

/// An `avcC` record: the NAL length size and the SPS/PPS pairs inside it.
///
/// Public because Matroska stores the same record in a track's `CodecPrivate`.
pub fn read_avcc(config: &[u8]) -> (Vec<Vec<u8>>, usize) {
    let mut sets = Vec::new();
    let length_size = match config.get(4) {
        Some(b) => usize::from(b & 0x03) + 1,
        None => 4,
    };
    let Some(sps_count) = config.get(5).map(|b| b & 0x1f) else {
        return (sets, length_size);
    };
    let mut at = 6usize;
    for _ in 0..sps_count {
        let Some(len) = be16(config, at).map(usize::from) else { break };
        let start = at + 2;
        if let Some(bytes) = config.get(start..start + len) {
            sets.push(bytes.to_vec());
        }
        at = start + len;
    }
    let pps_count = config.get(at).copied().unwrap_or(0);
    at += 1;
    for _ in 0..pps_count {
        let Some(len) = be16(config, at).map(usize::from) else { break };
        let start = at + 2;
        if let Some(bytes) = config.get(start..start + len) {
            sets.push(bytes.to_vec());
        }
        at = start + len;
    }
    (sets, length_size)
}

/// An `hvcC` record: its parameter set arrays, in the order they are stored
/// (VPS, SPS, PPS for a normal stream). Public for a Matroska `CodecPrivate`.
pub fn read_hvcc(config: &[u8]) -> Vec<Vec<u8>> {
    let mut sets = Vec::new();
    let Some(array_count) = config.get(22).copied() else {
        return sets;
    };
    let mut at = 23usize;
    for _ in 0..array_count {
        // One byte of `array_completeness` and NAL type, then a count.
        let Some(count) = be16(config, at + 1) else { break };
        at += 3;
        for _ in 0..count {
            let Some(len) = be16(config, at).map(usize::from) else { break };
            let start = at + 2;
            if let Some(bytes) = config.get(start..start + len) {
                sets.push(bytes.to_vec());
            }
            at = start + len;
        }
    }
    sets
}

/// The sample sizes.
fn read_stsz(payload: &[u8]) -> Option<Vec<u32>> {
    let fixed = be32(payload, 4)?;
    let count = be32(payload, 8)? as usize;
    if fixed != 0 {
        return Some(vec![fixed; count]);
    }
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        out.push(be32(payload, 12 + i * 4)?);
    }
    Some(out)
}

/// The chunk offsets of a 32-bit table.
fn read_stco(payload: &[u8]) -> Option<Vec<u64>> {
    let count = be32(payload, 4)? as usize;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        out.push(u64::from(be32(payload, 8 + i * 4)?));
    }
    Some(out)
}

/// The chunk offsets of a 64-bit table.
fn read_co64(payload: &[u8]) -> Option<Vec<u64>> {
    let count = be32(payload, 4)? as usize;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        out.push(be64(payload, 8 + i * 8)?);
    }
    Some(out)
}

/// How many samples each chunk holds, one entry per chunk.
fn read_stsc(payload: &[u8], chunks: usize) -> Vec<u32> {
    let mut out = vec![0u32; chunks];
    let Some(count) = be32(payload, 4).map(|n| n as usize) else {
        return out;
    };
    let mut runs = Vec::with_capacity(count);
    for i in 0..count {
        let at = 8 + i * 12;
        let (Some(first), Some(per)) = (be32(payload, at), be32(payload, at + 4)) else {
            break;
        };
        runs.push((first.max(1) as usize, per));
    }
    for (i, (first, per)) in runs.iter().enumerate() {
        let next = runs.get(i + 1).map(|r| r.0).unwrap_or(chunks + 1);
        for chunk in *first..next.min(chunks + 1) {
            if let Some(slot) = out.get_mut(chunk - 1) {
                *slot = *per;
            }
        }
    }
    out
}

/// The sample durations, expanded to one entry per sample.
fn read_stts(payload: &[u8]) -> Vec<f64> {
    let mut out = Vec::new();
    let Some(count) = be32(payload, 4).map(|n| n as usize) else {
        return out;
    };
    for i in 0..count {
        let at = 8 + i * 8;
        let (Some(samples), Some(delta)) = (be32(payload, at), be32(payload, at + 4)) else {
            break;
        };
        for _ in 0..samples {
            out.push(f64::from(delta));
        }
    }
    out
}

/// The composition offsets, expanded to one entry per sample; a missing offset
/// is zero.
fn read_ctts(payload: &[u8]) -> Vec<f64> {
    let mut out = Vec::new();
    let version = payload.first().copied().unwrap_or(0);
    let Some(count) = be32(payload, 4).map(|n| n as usize) else {
        return out;
    };
    for i in 0..count {
        let at = 8 + i * 8;
        let (Some(samples), Some(raw)) = (be32(payload, at), be32(payload, at + 4)) else {
            break;
        };
        // Version 1 offsets are signed; version 0 wrote them unsigned.
        let offset = if version == 1 {
            f64::from(raw as i32)
        } else {
            f64::from(raw)
        };
        for _ in 0..samples {
            out.push(offset);
        }
    }
    out
}

/// The random access point numbers (1-based).
fn read_stss(payload: &[u8]) -> Vec<u32> {
    let mut out = Vec::new();
    let Some(count) = be32(payload, 4).map(|n| n as usize) else {
        return out;
    };
    for i in 0..count {
        if let Some(n) = be32(payload, 8 + i * 4) {
            out.push(n);
        }
    }
    out
}

/// Decode times: the cumulative sum of the per-sample durations.
fn cumulative_times(deltas: &[f64], count: usize) -> Vec<f64> {
    let mut out = Vec::with_capacity(count);
    let mut at = 0.0;
    for i in 0..count {
        out.push(at);
        at += deltas.get(i).copied().unwrap_or(0.0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_that_runs_past_the_end_stops_the_walk() {
        // The walker trusts sizes less than the file: a truncated `moov` must
        // not read the bytes after it.
        let mut data = vec![0u8; 8];
        data[3] = 100;
        data[4..8].copy_from_slice(b"moov");
        assert!(entries(&data, 0, data.len()).is_empty());
    }

    #[test]
    fn an_avcc_record_names_its_length_size_and_both_parameter_sets() {
        let mut config = vec![1, 0x42, 0xc0, 0x0a, 0xff, 0xe1];
        config.extend_from_slice(&3u16.to_be_bytes());
        config.extend_from_slice(&[0x67, 0x42, 0xc0]);
        config.push(1);
        config.extend_from_slice(&2u16.to_be_bytes());
        config.extend_from_slice(&[0x68, 0xcb]);
        let (sets, length) = read_avcc(&config);
        assert_eq!(length, 4);
        assert_eq!(sets, vec![vec![0x67, 0x42, 0xc0], vec![0x68, 0xcb]]);
    }
}
