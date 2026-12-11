//! RFC 6455 framing: the bytes that follow the handshake.
//!
//! One frame in, one frame out. A client masks every frame it sends and
//! refuses a masked frame from the server (§5.1); a control frame is never
//! fragmented and carries at most 125 bytes (§5.5). Joining the fragments of
//! one message is the socket's job, not this module's.

use std::io::Read;

use crate::fetcher::FetchError;

/// The largest frame this client accepts. The length is the server's claim
/// until the bytes arrive, so a claim past this is refused, not allocated.
const MAX_PAYLOAD: u64 = 16 * 1024 * 1024;

/// A frame's kind, as the low nibble of its first byte names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opcode {
    Continuation,
    Text,
    Binary,
    Close,
    Ping,
    Pong,
}

impl Opcode {
    pub fn from_byte(byte: u8) -> Option<Opcode> {
        match byte {
            0x0 => Some(Opcode::Continuation),
            0x1 => Some(Opcode::Text),
            0x2 => Some(Opcode::Binary),
            0x8 => Some(Opcode::Close),
            0x9 => Some(Opcode::Ping),
            0xa => Some(Opcode::Pong),
            _ => None,
        }
    }

    pub fn byte(self) -> u8 {
        match self {
            Opcode::Continuation => 0x0,
            Opcode::Text => 0x1,
            Opcode::Binary => 0x2,
            Opcode::Close => 0x8,
            Opcode::Ping => 0x9,
            Opcode::Pong => 0xa,
        }
    }

    /// Control frames may arrive between the fragments of a message and are
    /// never part of one.
    pub fn is_control(self) -> bool {
        matches!(self, Opcode::Close | Opcode::Ping | Opcode::Pong)
    }
}

/// One frame, decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub fin: bool,
    pub opcode: Opcode,
    pub payload: Vec<u8>,
}

/// Encode a client frame. `mask` comes from a system random source and is
/// fresh for every frame, as §5.3 requires.
pub fn encode(opcode: Opcode, payload: &[u8], fin: bool, mask: [u8; 4]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 14);
    out.push(if fin { 0x80 } else { 0 } | opcode.byte());
    let length = payload.len();
    if length < 126 {
        out.push(0x80 | length as u8);
    } else if length <= usize::from(u16::MAX) {
        out.push(0x80 | 126);
        out.extend_from_slice(&(length as u16).to_be_bytes());
    } else {
        out.push(0x80 | 127);
        out.extend_from_slice(&(length as u64).to_be_bytes());
    }
    out.extend_from_slice(&mask);
    out.extend(
        payload
            .iter()
            .enumerate()
            .map(|(index, byte)| byte ^ mask[index % 4]),
    );
    out
}

/// Read one frame. A server frame is never masked, and a masked one is a
/// protocol error rather than something to unmask and trust.
pub fn read(stream: &mut impl Read) -> Result<Frame, FetchError> {
    let mut head = [0u8; 2];
    read_exact(stream, &mut head)?;
    if head[0] & 0x70 != 0 {
        return Err(protocol("a frame sets a reserved bit"));
    }
    let fin = head[0] & 0x80 != 0;
    let opcode =
        Opcode::from_byte(head[0] & 0x0f).ok_or_else(|| protocol("a frame has a reserved opcode"))?;
    if head[1] & 0x80 != 0 {
        return Err(protocol("the server masked a frame"));
    }
    let mut length = u64::from(head[1] & 0x7f);
    if length == 126 {
        let mut extra = [0u8; 2];
        read_exact(stream, &mut extra)?;
        length = u64::from(u16::from_be_bytes(extra));
    } else if length == 127 {
        let mut extra = [0u8; 8];
        read_exact(stream, &mut extra)?;
        length = u64::from_be_bytes(extra);
        if length >> 63 != 0 {
            return Err(protocol("a frame length has its high bit set"));
        }
    }
    if length > MAX_PAYLOAD {
        return Err(protocol("a frame is larger than this client accepts"));
    }
    if opcode.is_control() && (!fin || length > 125) {
        return Err(protocol("a control frame is fragmented or too large"));
    }
    let mut payload = vec![0u8; length as usize];
    read_exact(stream, &mut payload)?;
    Ok(Frame {
        fin,
        opcode,
        payload,
    })
}

fn read_exact(stream: &mut impl Read, bytes: &mut [u8]) -> Result<(), FetchError> {
    let mut filled = 0;
    while filled < bytes.len() {
        match stream.read(&mut bytes[filled..]) {
            Ok(0) => {
                return Err(FetchError::Transport(
                    "the socket ended in the middle of a frame".into(),
                ))
            }
            Ok(count) => filled += count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(super::io_error(error)),
        }
    }
    Ok(())
}

fn protocol(message: &str) -> FetchError {
    super::protocol(message)
}
