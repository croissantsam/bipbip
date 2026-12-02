//! Length-prefixed postcard framing.
//!
//! Frame = `u32` little-endian payload length, then that many postcard bytes.
//! A frame is rejected when the length is zero, larger than
//! [`MAX_FRAME_BYTES`], or the buffer is short — all before allocating.

use std::io::{Read, Write};

use crate::message::{Direction, Message};

/// Largest frame the decoder will accept, in bytes.
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// Errors from encoding, decoding, or transporting messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IpcError {
    /// The message could not be serialized.
    Encode(String),
    /// The payload was not a valid message.
    Decode(String),
    /// The announced frame length exceeds [`MAX_FRAME_BYTES`].
    Oversized { len: usize, max: usize },
    /// The buffer ended before the announced frame did.
    Truncated { expected: usize, got: usize },
    /// The underlying reader or writer failed.
    Io(String),
    /// A message was sent from the side that is not allowed to send it.
    WrongDirection {
        expected: Direction,
        got: Direction,
    },
    /// The peer hung up.
    Disconnected,
}

impl std::fmt::Display for IpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IpcError::Encode(s) => write!(f, "ipc encode error: {s}"),
            IpcError::Decode(s) => write!(f, "ipc decode error: {s}"),
            IpcError::Oversized { len, max } => {
                write!(f, "ipc frame too large: {len} bytes (max {max})")
            }
            IpcError::Truncated { expected, got } => {
                write!(f, "ipc frame truncated: expected {expected} bytes, got {got}")
            }
            IpcError::Io(s) => write!(f, "ipc io error: {s}"),
            IpcError::WrongDirection { expected, got } => {
                write!(f, "ipc wrong direction: expected {expected:?}, got {got:?}")
            }
            IpcError::Disconnected => f.write_str("ipc peer disconnected"),
        }
    }
}

impl std::error::Error for IpcError {}

/// Serialize a message into one frame.
pub fn encode_frame(msg: &Message) -> Result<Vec<u8>, IpcError> {
    let payload = postcard::to_allocvec(msg).map_err(|e| IpcError::Encode(e.to_string()))?;
    if payload.is_empty() {
        return Err(IpcError::Encode("empty message payload".into()));
    }
    if payload.len() > MAX_FRAME_BYTES {
        return Err(IpcError::Oversized {
            len: payload.len(),
            max: MAX_FRAME_BYTES,
        });
    }
    let mut out = Vec::with_capacity(4 + payload.len());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&payload);
    Ok(out)
}

/// Decode one frame from the start of `buf`, returning the message and how many
/// bytes it consumed.
pub fn decode_frame(buf: &[u8]) -> Result<(Message, usize), IpcError> {
    if buf.len() < 4 {
        return Err(IpcError::Truncated {
            expected: 4,
            got: buf.len(),
        });
    }
    let len = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    if len == 0 {
        return Err(IpcError::Decode("zero-length frame".into()));
    }
    if len > MAX_FRAME_BYTES {
        return Err(IpcError::Oversized {
            len,
            max: MAX_FRAME_BYTES,
        });
    }
    if buf.len() < 4 + len {
        return Err(IpcError::Truncated {
            expected: 4 + len,
            got: buf.len(),
        });
    }
    let msg = postcard::from_bytes(&buf[4..4 + len])
        .map_err(|e| IpcError::Decode(e.to_string()))?;
    Ok((msg, 4 + len))
}

/// Reads a stream of frames.
pub struct FrameReader<R> {
    inner: R,
}

impl<R: Read> FrameReader<R> {
    pub fn new(inner: R) -> Self {
        FrameReader { inner }
    }

    /// Read the next frame. `Ok(None)` means the peer closed the stream cleanly
    /// between frames.
    pub fn read_frame(&mut self) -> Result<Option<Message>, IpcError> {
        let mut header = [0u8; 4];
        let n = self
            .inner
            .read(&mut header[..1])
            .map_err(|e| IpcError::Io(e.to_string()))?;
        if n == 0 {
            return Ok(None);
        }
        self.inner
            .read_exact(&mut header[1..])
            .map_err(|e| IpcError::Io(e.to_string()))?;
        let len = u32::from_le_bytes(header) as usize;
        if len == 0 {
            return Err(IpcError::Decode("zero-length frame".into()));
        }
        if len > MAX_FRAME_BYTES {
            return Err(IpcError::Oversized {
                len,
                max: MAX_FRAME_BYTES,
            });
        }
        let mut payload = vec![0u8; len];
        self.inner
            .read_exact(&mut payload)
            .map_err(|e| IpcError::Io(e.to_string()))?;
        let msg = postcard::from_bytes(&payload).map_err(|e| IpcError::Decode(e.to_string()))?;
        Ok(Some(msg))
    }
}

/// Writes a stream of frames.
pub struct FrameWriter<W> {
    inner: W,
}

impl<W: Write> FrameWriter<W> {
    pub fn new(inner: W) -> Self {
        FrameWriter { inner }
    }

    /// Flush buffered writes to the underlying stream.
    pub fn flush(&mut self) -> Result<(), IpcError> {
        self.inner.flush().map_err(|e| IpcError::Io(e.to_string()))
    }

    /// Write one message; returns the number of bytes written.
    pub fn write_frame(&mut self, msg: &Message) -> Result<usize, IpcError> {
        let frame = encode_frame(msg)?;
        self.inner
            .write_all(&frame)
            .map_err(|e| IpcError::Io(e.to_string()))?;
        Ok(frame.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::sample_messages;

    #[test]
    fn every_message_round_trips() {
        for msg in sample_messages() {
            let frame = encode_frame(&msg).expect("encode");
            assert_eq!(&frame[..4], &(frame.len() as u32 - 4).to_le_bytes());
            let (back, used) = decode_frame(&frame).expect("decode");
            assert_eq!(back, msg, "{}", msg.name());
            assert_eq!(used, frame.len());
        }
    }

    #[test]
    fn a_stream_of_frames_is_read_back_in_order() {
        let mut buf = Vec::new();
        let mut writer = FrameWriter::new(&mut buf);
        let msgs = sample_messages();
        for msg in &msgs {
            writer.write_frame(msg).expect("write");
        }
        let mut reader = FrameReader::new(std::io::Cursor::new(buf));
        let mut seen = 0;
        while let Some(msg) = reader.read_frame().expect("read") {
            assert_eq!(&msg, &msgs[seen]);
            seen += 1;
        }
        assert_eq!(seen, msgs.len());
        // Clean EOF is not an error, and stays that way.
        assert!(reader.read_frame().expect("eof").is_none());
    }

    #[test]
    fn truncated_frames_are_rejected() {
        let frame = encode_frame(&sample_messages()[0]).expect("encode");
        for cut in [0usize, 1, 3, 4, frame.len() - 1] {
            let err = decode_frame(&frame[..cut]).unwrap_err();
            assert!(
                matches!(err, IpcError::Truncated { .. } | IpcError::Decode(_)),
                "cut {cut}: {err}"
            );
        }
        // A short stream that promised a payload is an io error.
        let mut reader = FrameReader::new(std::io::Cursor::new(&frame[..frame.len() - 1]));
        assert!(matches!(reader.read_frame(), Err(IpcError::Io(_))));
    }

    #[test]
    fn oversized_frames_are_rejected_before_allocating() {
        let mut header = ((MAX_FRAME_BYTES + 1) as u32).to_le_bytes().to_vec();
        assert!(matches!(
            decode_frame(&header),
            Err(IpcError::Oversized { .. })
        ));
        header.extend_from_slice(&[0u8; 8]);
        assert!(matches!(
            decode_frame(&header),
            Err(IpcError::Oversized { .. })
        ));
        // u32::MAX announces gigabytes on a 4-byte buffer; must not allocate.
        let huge = u32::MAX.to_le_bytes();
        assert!(matches!(
            decode_frame(&huge),
            Err(IpcError::Oversized { .. })
        ));
    }

    #[test]
    fn zero_length_frames_are_rejected() {
        assert!(matches!(
            decode_frame(&0u32.to_le_bytes()),
            Err(IpcError::Decode(_))
        ));
        let mut reader = FrameReader::new(std::io::Cursor::new(0u32.to_le_bytes().to_vec()));
        assert!(matches!(reader.read_frame(), Err(IpcError::Decode(_))));
    }

    #[test]
    fn random_bytes_never_panic() {
        // Deterministic xorshift: a stand-in for a fuzz target (cargo-fuzz needs
        // nightly; the invariant here is "no panic, errors only").
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        for _ in 0..5000 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let len = (state % 96) as usize;
            let mut bytes = Vec::with_capacity(len);
            for _ in 0..len {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                bytes.push((state & 0xff) as u8);
            }
            let _ = decode_frame(&bytes);
            let mut reader = FrameReader::new(std::io::Cursor::new(bytes));
            let _ = reader.read_frame();
        }
    }
}
