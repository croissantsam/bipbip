//! PCM WAV decoding: what `decodeAudioData` and an `<audio src="…wav">` need.
//!
//! A RIFF `WAVE` file carries an `fmt ` chunk (format, channels, rate, bits)
//! and a `data` chunk. Integer PCM (8, 16, 24, 32 bits) and 32-bit float are
//! read; several channels are averaged down to one, which is the mix the Web
//! Audio graph runs — no output device exists, so a stereo spread could not be
//! heard and a mono sum is what the analysers measure.
//!
//! Compressed WAV payloads (ADPCM, MP3-in-WAV, …) are refused rather than
//! guessed at: a decoder that read them as noise would answer a duration and a
//! spectrum the file never had.

/// A decoded wave: mono samples in `-1.0..=1.0`, at their own rate.
#[derive(Clone, Debug)]
pub struct Wav {
    pub sample_rate: u32,
    pub samples: Vec<f32>,
}

impl Wav {
    pub fn duration(&self) -> f64 {
        if self.sample_rate == 0 {
            0.0
        } else {
            self.samples.len() as f64 / f64::from(self.sample_rate)
        }
    }
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// Chunks of a RIFF body: `(id, payload offset, payload len)`.
fn chunks(b: &[u8], mut at: usize, end: usize) -> Vec<([u8; 4], usize, usize)> {
    let mut out = Vec::new();
    while at + 8 <= end {
        let Ok(id) = <[u8; 4]>::try_from(&b[at..at + 4]) else {
            break;
        };
        let Some(len) = u32_at(b, at + 4).map(|n| n as usize) else {
            break;
        };
        let start = at + 8;
        let stop = start.saturating_add(len).min(end);
        out.push((id, start, stop - start));
        // A chunk is padded to an even length.
        at = start + len + (len & 1);
    }
    out
}

/// Decode a PCM `WAVE` file, or `None` when it is not one this decoder reads.
pub fn decode(bytes: &[u8]) -> Option<Wav> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let riff_len = u32_at(bytes, 4)? as usize;
    let end = (8 + riff_len).min(bytes.len()).max(12);
    let mut format = None;
    let mut sample_rate = 0u32;
    let mut channels = 0u16;
    let mut bits = 0u16;
    let mut float = false;
    let mut data: Option<(usize, usize)> = None;
    for (id, start, len) in chunks(bytes, 12, end) {
        match &id {
            b"fmt " => {
                let code = u16_at(bytes, start)?;
                channels = u16_at(bytes, start + 2)?;
                sample_rate = u32_at(bytes, start + 4)?;
                bits = u16_at(bytes, start + 14)?;
                // 1 = integer PCM, 3 = IEEE float; anything else is compressed.
                float = code == 3;
                if code != 1 && code != 3 {
                    return None;
                }
                format = Some(code);
            }
            b"data" if data.is_none() => data = Some((start, len)),
            _ => {}
        }
    }
    format?;
    let (start, len) = data?;
    if channels == 0 || sample_rate == 0 || len == 0 {
        return None;
    }
    let bytes_per = usize::from(bits / 8);
    if bytes_per == 0 {
        return None;
    }
    let frames = len / (bytes_per * usize::from(channels));
    let mut samples = Vec::with_capacity(frames);
    let mut at = start;
    for _ in 0..frames {
        let mut sum = 0.0f64;
        for _ in 0..channels {
            let body = bytes.get(at..at + bytes_per)?;
            let value = if float {
                match bits {
                    32 => f32::from_le_bytes(body.try_into().ok()?) as f64,
                    64 => f64::from_le_bytes(body.try_into().ok()?),
                    _ => return None,
                }
            } else {
                match bits {
                    8 => (f64::from(body[0]) - 128.0) / 128.0,
                    16 => f64::from(i16::from_le_bytes(body.try_into().ok()?)) / 32768.0,
                    24 => {
                        let raw = i32::from_le_bytes([0, body[0], body[1], body[2]]) >> 8;
                        f64::from(raw) / 8_388_608.0
                    }
                    32 => f64::from(i32::from_le_bytes(body.try_into().ok()?)) / 2_147_483_648.0,
                    _ => return None,
                }
            };
            sum += value;
            at += bytes_per;
        }
        samples.push((sum / f64::from(channels)) as f32);
    }
    Some(Wav {
        sample_rate,
        samples,
    })
}
