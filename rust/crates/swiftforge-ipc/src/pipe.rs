//! OS-pipe transport for the browser ↔ renderer split (ADR 0010, phase 3a).
//!
//! The browser side gives [`PipeTransport`] the child's stdout and stdin (or any
//! `Read`/`Write` pair). Frames are read on a dedicated thread so `try_recv`
//! never blocks the UI thread, and a closed pipe becomes
//! [`IpcError::Disconnected`] after the frames already sent have been delivered
//! — which is exactly how a crashed renderer is noticed.

use std::io::{Read, Write};
use std::sync::mpsc::{Receiver, TryRecvError};

use crate::codec::{encode_frame, FrameReader, IpcError};
use crate::message::{Direction, Message};
use crate::transport::Transport;

/// A [`Transport`] over OS handles, with a reader thread doing the framing.
pub struct PipeTransport {
    writer: Box<dyn Write + Send>,
    incoming: Receiver<Result<Message, IpcError>>,
    reader_thread: Option<std::thread::JoinHandle<()>>,
    side: Direction,
    closed: bool,
}

impl PipeTransport {
    /// Wrap one end of a pipe pair. `side` is the end this object represents,
    /// and it decides which messages may be sent.
    pub fn new<R, W>(reader: R, writer: W, side: Direction) -> Self
    where
        R: Read + Send + 'static,
        W: Write + Send + 'static,
    {
        let (tx, incoming) = std::sync::mpsc::channel();
        let reader_thread = std::thread::Builder::new()
            .name("swiftforge-ipc-reader".to_string())
            .spawn(move || {
                let mut frames = FrameReader::new(reader);
                loop {
                    match frames.read_frame() {
                        Ok(Some(msg)) => {
                            if tx.send(Ok(msg)).is_err() {
                                break;
                            }
                        }
                        // Clean EOF: the peer hung up.
                        Ok(None) => break,
                        Err(err) => {
                            let _ = tx.send(Err(err));
                            break;
                        }
                    }
                }
            })
            .expect("spawn ipc reader thread");
        PipeTransport {
            writer: Box::new(writer),
            incoming,
            reader_thread: Some(reader_thread),
            side,
            closed: false,
        }
    }

    /// Which end this object is.
    pub fn side(&self) -> Direction {
        self.side
    }
}

impl Transport for PipeTransport {
    fn send(&mut self, msg: Message) -> Result<(), IpcError> {
        if self.closed {
            return Err(IpcError::Disconnected);
        }
        if msg.direction() != self.side {
            return Err(IpcError::WrongDirection {
                expected: self.side,
                got: msg.direction(),
            });
        }
        let frame = encode_frame(&msg)?;
        self.writer
            .write_all(&frame)
            .map_err(|e| IpcError::Io(e.to_string()))?;
        self.writer
            .flush()
            .map_err(|e| IpcError::Io(e.to_string()))?;
        Ok(())
    }

    fn try_recv(&mut self) -> Result<Option<Message>, IpcError> {
        match self.incoming.try_recv() {
            Ok(Ok(msg)) => Ok(Some(msg)),
            Ok(Err(err)) => Err(err),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(IpcError::Disconnected),
        }
    }

    fn close(&mut self) {
        self.closed = true;
        // Dropping the writer tells the peer we are done; the reader thread ends
        // on its own when the peer closes its side.
        self.reader_thread.take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::{Credentials, ResourceKind};
    use std::os::unix::net::UnixStream;
    use std::time::{Duration, Instant};

    fn load(id: u64) -> Message {
        Message::LoadDocument {
            request_id: id,
            url: "https://a.example/".into(),
            body: b"<p>x</p>".to_vec(),
            content_type: "text/html".into(),
            headers: Vec::new(),
        }
    }

    fn request(id: u64) -> Message {
        Message::RequestResource {
            request_id: id,
            url: "https://a.example/a.js".into(),
            kind: ResourceKind::Script,
            credentials: Credentials::Include,
            referrer: None,
        }
    }

    fn pair() -> (PipeTransport, PipeTransport) {
        // A socketpair has pipe semantics (ordered bytes, EOF on close) and is
        // available without spawning a child in this test.
        let (a, b) = UnixStream::pair().expect("socketpair");
        let browser = PipeTransport::new(
            a.try_clone().expect("clone"),
            a,
            Direction::BrowserToRenderer,
        );
        let renderer = PipeTransport::new(
            b.try_clone().expect("clone"),
            b,
            Direction::RendererToBrowser,
        );
        (browser, renderer)
    }

    fn wait_for(transport: &mut PipeTransport) -> Result<Option<Message>, IpcError> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match transport.try_recv() {
                Ok(Some(msg)) => return Ok(Some(msg)),
                Ok(None) => {
                    assert!(Instant::now() < deadline, "timed out waiting for a frame");
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(err) => return Err(err),
            }
        }
    }

    #[test]
    fn frames_cross_a_real_pipe_in_both_directions() {
        let (mut browser, mut renderer) = pair();
        browser.send(load(1)).expect("send to renderer");
        assert_eq!(wait_for(&mut renderer).expect("recv"), Some(load(1)));

        renderer.send(request(2)).expect("send to browser");
        assert_eq!(wait_for(&mut browser).expect("recv"), Some(request(2)));
    }

    #[test]
    fn wrong_direction_is_rejected_before_writing() {
        let (mut browser, _renderer) = pair();
        assert!(matches!(
            browser.send(request(1)),
            Err(IpcError::WrongDirection { .. })
        ));
    }

    #[test]
    fn a_closed_pipe_reports_disconnected_after_delivery() {
        use std::net::Shutdown;

        let (a, b) = UnixStream::pair().expect("socketpair");
        let mut browser = PipeTransport::new(
            a.try_clone().expect("clone"),
            a,
            Direction::BrowserToRenderer,
        );
        let mut renderer = PipeTransport::new(
            b.try_clone().expect("clone"),
            b.try_clone().expect("clone"),
            Direction::RendererToBrowser,
        );

        renderer.send(request(3)).expect("send");
        // The renderer "crashes": every descriptor on its end is closed at once.
        b.shutdown(Shutdown::Both).expect("shutdown");

        // The message already written is delivered, then the pipe reads EOF.
        assert_eq!(wait_for(&mut browser).expect("recv"), Some(request(3)));
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match browser.try_recv() {
                Err(IpcError::Disconnected) => break,
                Ok(_) => assert!(Instant::now() < deadline, "still open"),
                Err(other) => panic!("unexpected error: {other}"),
            }
            assert!(Instant::now() < deadline, "timed out waiting for EOF");
            std::thread::sleep(Duration::from_millis(2));
        }

        browser.close();
        assert!(matches!(browser.send(load(4)), Err(IpcError::Disconnected)));
    }
}
