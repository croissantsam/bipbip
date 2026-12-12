//! The live body of an HTTP/2 response.
//!
//! [`crate::UreqFetcher::open`] returns before the body ends: an event stream
//! may never end, and a download should not wait for its last byte before the
//! first one lands. [`live_body`] is that body.
//!
//! Why a blocking reader: the engine is a blocking caller on one thread (ADR
//! 0045), and both consumers take `std::io::Read` — [`crate::EventStream`] for
//! SSE and [`crate::download`] for a file. A read blocks on the client's
//! runtime, which keeps the connection's framing driven between calls, so a
//! settings frame or a push promise that arrives mid-body is handled while the
//! reader waits.
//!
//! Dropping the reader while bytes are still due resets the stream
//! (`RST_STREAM`) instead of leaving it half open: a download the caller
//! abandoned stops on the wire.

use std::io::Read;
use std::sync::Arc;

/// The body of `recv`, read as the data frames arrive.
///
/// The runtime is held, not borrowed: the reader outlives the call that opened
/// the stream, and this runtime is what drives the connection behind it.
pub(crate) fn live_body(
    runtime: Arc<tokio::runtime::Runtime>,
    recv: h2::RecvStream,
) -> Box<dyn Read + Send> {
    Box::new(H2Body {
        runtime,
        recv,
        pending: bytes::Bytes::new(),
        done: false,
    })
}

/// The live body of one HTTP/2 stream.
struct H2Body {
    runtime: Arc<tokio::runtime::Runtime>,
    recv: h2::RecvStream,
    /// Bytes read out of a data frame that the caller has not asked for yet.
    pending: bytes::Bytes,
    /// Set at the end of the body, or after the first error: `read` answers 0
    /// instead of waiting again for a stream that will send nothing more.
    done: bool,
}

impl Read for H2Body {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            if !self.pending.is_empty() {
                let take = buf.len().min(self.pending.len());
                buf[..take].copy_from_slice(&self.pending[..take]);
                self.pending = self.pending.slice(take..);
                return Ok(take);
            }
            if self.done {
                return Ok(0);
            }
            match self.runtime.block_on(self.recv.data()) {
                Some(Ok(chunk)) => {
                    // Flow control only moves when the reader says it has taken
                    // the bytes, so the credit is released as they are handed
                    // over rather than when they arrive.
                    let _ = self.recv.flow_control().release_capacity(chunk.len());
                    self.pending = chunk;
                }
                Some(Err(error)) => {
                    self.done = true;
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::Other,
                        format!("http/2: {error}"),
                    ));
                }
                None => {
                    self.done = true;
                    return Ok(0);
                }
            }
        }
    }
}
