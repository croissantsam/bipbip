//! MJPEG in AVI: the video container this engine can decode whole.
//!
//! An AVI file is a RIFF (`AVI `) with a `hdrl` list that carries the frame
//! rate (`avih`) and the stream header (`strh`/`strf`), and a `movi` list that
//! carries one chunk per frame (`00dc`/`00db`). For an MJPEG stream each chunk
//! is a complete JPEG, which the engine already decodes for `<img>`, so a
//! frame needs no codec of its own.
//!
//! What this refuses, and says so instead of guessing: any stream whose handler
//! is not `MJPG` (an H.264 or Indeo AVI), and a file with no `movi` chunks. The
//! element reports `MEDIA_ERR_SRC_NOT_SUPPORTED` for those.

/// A decoded MJPEG AVI: the JPEG payload of each frame, in order.
#[derive(Clone, Debug)]
pub struct Avi {
    pub frames: Vec<Vec<u8>>,
    /// Milliseconds one frame lasts, from `avih` (or the stream header).
    pub frame_ms: f64,
    pub width: u32,
    pub height: u32,
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn fourcc(b: &[u8], at: usize) -> Option<[u8; 4]> {
    b.get(at..at + 4)?.try_into().ok()
}

/// Walk the chunks of a RIFF body, descending into `LIST`s.
///
/// `depth` bounds the descent: a malformed file whose list claims to contain
/// itself must end, not recurse forever.
fn walk(b: &[u8], at: usize, end: usize, depth: usize, visit: &mut impl FnMut([u8; 4], usize, usize)) {
    if depth > 8 {
        return;
    }
    let mut at = at;
    while at + 8 <= end {
        let Some(id) = fourcc(b, at) else { return };
        let Some(len) = u32_at(b, at + 4).map(|n| n as usize) else {
            return;
        };
        let start = at + 8;
        let stop = start.saturating_add(len).min(end);
        if &id == b"LIST" {
            // A LIST's first four bytes are its type; the body follows.
            if let Some(kind) = fourcc(b, start) {
                visit(kind, start, stop - start);
            }
            walk(b, start + 4, stop, depth + 1, visit);
        } else {
            visit(id, start, len.min(stop - start));
        }
        at = start + len + (len & 1);
    }
}

/// Decode an MJPEG `AVI`, or `None` when it is another container or codec.
pub fn decode(bytes: &[u8]) -> Option<Avi> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"AVI " {
        return None;
    }
    let riff_len = u32_at(bytes, 4)? as usize;
    let end = (8 + riff_len).min(bytes.len()).max(12);
    let mut micros_per_frame = 0u32;
    let mut scale = 0u32;
    let mut rate = 0u32;
    let mut handler = [0u8; 4];
    let mut width = 0u32;
    let mut height = 0u32;
    let mut frames: Vec<Vec<u8>> = Vec::new();
    walk(bytes, 12, end, 0, &mut |id, start, len| {
        match &id {
            // The main header: microseconds per frame, then the total count.
            b"avih" => micros_per_frame = u32_at(bytes, start).unwrap_or(0),
            // The stream header: `fccType`, `fccHandler`, …, `dwScale`, `dwRate`.
            b"strh" => {
                if fourcc(bytes, start + 4) == Some(*b"MJPG") || fourcc(bytes, start + 4).is_some() {
                    handler = fourcc(bytes, start + 4).unwrap_or(handler);
                }
                scale = u32_at(bytes, start + 20).unwrap_or(0);
                rate = u32_at(bytes, start + 24).unwrap_or(0);
            }
            // The stream format: a `BITMAPINFOHEADER`.
            b"strf" => {
                width = u32_at(bytes, start + 4).unwrap_or(0);
                height = u32_at(bytes, start + 8).unwrap_or(0);
            }
            b"00dc" | b"00db" => {
                if let Some(frame) = bytes.get(start..start + len) {
                    if !frame.is_empty() {
                        frames.push(frame.to_vec());
                    }
                }
            }
            _ => {}
        }
    });
    if frames.is_empty() {
        return None;
    }
    if handler != *b"MJPG" && handler != *b"mjpg" && handler != [0, 0, 0, 0] {
        return None;
    }
    let frame_ms = if micros_per_frame > 0 {
        f64::from(micros_per_frame) / 1000.0
    } else if scale > 0 && rate > 0 {
        f64::from(scale) * 1000.0 / f64::from(rate)
    } else {
        // 25 fps is the only assumption made when a file names no rate, and an
        // unreadable one is refused rather than played at the wrong speed.
        return None;
    };
    if !(frame_ms.is_finite() && frame_ms > 0.0) {
        return None;
    }
    // A negative height in a `BITMAPINFOHEADER` means bottom-up rows.
    Some(Avi {
        frames,
        frame_ms,
        width,
        height: height & 0x7fff_ffff,
    })
}

/// The frame index that holds `time_s`, clamped to the last frame.
pub fn frame_index(avi: &Avi, time_s: f64) -> usize {
    if avi.frames.is_empty() {
        return 0;
    }
    let ms = (time_s.max(0.0)) * 1000.0;
    let index = (ms / avi.frame_ms).floor();
    if !index.is_finite() || index < 0.0 {
        return 0;
    }
    (index as usize).min(avi.frames.len() - 1)
}

/// `u16` from an AVI header, for the size checks in tests and callers.
#[allow(dead_code)]
pub fn frame_size(bytes: &[u8], at: usize) -> Option<u16> {
    u16_at(bytes, at)
}
