//! Renderer ↔ browser IPC (ADR 0010, phase 2).
//!
//! The browser process and each renderer exchange [`Message`]s over a
//! [`Transport`]. Messages are serialized with serde + postcard inside a
//! length-prefixed frame ([`encode_frame`] / [`FrameReader`]); the decoder is
//! the trust boundary between processes, so it rejects oversized and truncated
//! frames instead of allocating first and asking later.
//!
//! Phase 2 ships the in-process transport ([`pair`]) so the browser and the
//! renderer can be wired together and tested on one thread. OS pipes and the
//! sandbox arrive in phase 3; the wire format does not change with the
//! transport.
//!
//! Nothing here depends on the engine's DOM, layout, or network types: the
//! wire is data only, which keeps a compromised renderer's parser surface small
//! and independently fuzzable.

mod codec;
mod message;
mod pipe;
#[cfg(unix)]
pub mod shm;
mod transport;

pub use codec::{decode_frame, encode_frame, FrameReader, FrameWriter, IpcError, MAX_FRAME_BYTES};
pub use message::{
    CacheEntry, CacheOp, CacheResult,
    ConsoleLevel, Credentials, Direction, FetchOutcome, FrameBox, InputEvent, LinkInfo, Message,
    NavMethod, QueryKind, QueryValue,
    Rect, RequestId, ResourceKind, TextRun, WorkerRegistration,
};
pub use pipe::{PipeTransport, WriteEnd};
pub use transport::{pair, Loopback, Transport};
