//! The protocol between the browser and a worker host (ADR 0058, D2).
//!
//! One host answers one origin's worker. It owns the realm, so the worker
//! outlives every tab that used it; the browser owns the host, so it decides
//! when a controlled request is offered and what happens when the host is gone.
//!
//! Frames are a `u32` little-endian length and postcard bytes, like the
//! renderer's pipe, because the same rules (never allocate on a bad length, a
//! clean EOF is not an error) apply to a peer that may be untrusted.

use std::io::{Error, ErrorKind, Read, Write};

use serde::de::DeserializeOwned;
use swiftforge_ipc::{CacheOp, CacheResult};
use serde::{Deserialize, Serialize};

/// Largest frame this protocol accepts, in bytes.
pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// What the browser tells the host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostCommand {
    /// Start the realm. The browser already fetched the script, so the host
    /// needs no network to begin.
    Init {
        script_url: String,
        scope: String,
        origin: String,
        page_url: String,
        source: String,
    },
    /// Offer a controlled request to the worker before the network.
    Fetch {
        id: u64,
        url: String,
        method: String,
    },
    /// The browser's answer to a cache call the realm made.
    CacheAnswer { id: u64, result: CacheResult },
    /// The browser is done with this host.
    Shutdown,
}

/// What the host tells the browser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostEvent {
    /// The realm started. Requests may be offered.
    Ready,
    /// The realm could not start, and this host answers nothing.
    Failed(String),
    /// The worker's answer to `Fetch` with this id.
    Answer { id: u64, outcome: Outcome },
    /// A Cache Storage call the realm made: the browser owns the store, so the
    /// host forwards it and waits (ADR 0010).
    Cache { id: u64, origin: String, op: CacheOp },
    /// A line the worker's `console` wrote.
    Console(String),
}

/// What a worker answered a fetched request with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    /// `respondWith` answered: this status, content type and body.
    Response {
        status: u16,
        content_type: String,
        body: Vec<u8>,
    },
    /// The worker did not answer: the browser uses the network.
    Fallback,
    /// `respondWith` threw: the request fails.
    Failed(String),
}

/// Write one frame and flush it.
pub fn write_frame<W: Write, T: Serialize>(out: &mut W, msg: &T) -> std::io::Result<()> {
    let payload = postcard::to_allocvec(msg)
        .map_err(|e| Error::new(ErrorKind::InvalidData, e.to_string()))?;
    if payload.is_empty() || payload.len() > MAX_FRAME_BYTES {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "frame length outside the protocol's bound",
        ));
    }
    out.write_all(&(payload.len() as u32).to_le_bytes())?;
    out.write_all(&payload)?;
    out.flush()
}

/// Read one frame. `Ok(None)` is a clean end of stream between frames.
pub fn read_frame<R: Read, T: DeserializeOwned>(input: &mut R) -> std::io::Result<Option<T>> {
    let mut header = [0u8; 4];
    let mut read = 0;
    while read < 4 {
        let n = input.read(&mut header[read..])?;
        if n == 0 {
            return if read == 0 {
                Ok(None)
            } else {
                Err(Error::new(ErrorKind::UnexpectedEof, "short frame header"))
            };
        }
        read += n;
    }
    let len = u32::from_le_bytes(header) as usize;
    if len == 0 || len > MAX_FRAME_BYTES {
        return Err(Error::new(
            ErrorKind::InvalidData,
            format!("frame length {len} outside the protocol's bound"),
        ));
    }
    let mut payload = vec![0u8; len];
    input.read_exact(&mut payload)?;
    let msg = postcard::from_bytes(&payload)
        .map_err(|e| Error::new(ErrorKind::InvalidData, e.to_string()))?;
    Ok(Some(msg))
}
