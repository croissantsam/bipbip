//! OS-pipe transport for the browser ↔ renderer split (ADR 0010, phase 3a).
//!
//! The browser side gives [`PipeTransport`] the child's stdout and stdin (or any
//! `Read`/`Write` pair). Frames are read on a dedicated thread so `try_recv`
//! never blocks the UI thread, and a closed pipe becomes
//! [`IpcError::Disconnected`] after the frames already sent have been delivered
//! — which is exactly how a crashed renderer is noticed. Writes get the same
//! treatment from the other end: the write side is non-blocking, and frames the
//! pipe has no room for wait in an outbox, so a peer that has stopped reading
//! delays its mail instead of holding its caller — or being declared dead (see
//! [`PipeTransport::flush_outbox`]).

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::sync::mpsc::{Receiver, TryRecvError};

use crate::codec::{encode_frame, FrameReader, IpcError};
use crate::message::{Direction, Message};
use crate::transport::Transport;


/// What the write end has to be: a `Write`, and on Unix something whose
/// descriptor can be watched — that is what turns "the pipe is full" into a
/// decision instead of a wait.
#[cfg(unix)]
pub trait WriteEnd: Write + Send + std::os::unix::io::AsRawFd + 'static {}
#[cfg(unix)]
impl<T: Write + Send + std::os::unix::io::AsRawFd + 'static> WriteEnd for T {}

/// Elsewhere there is no descriptor to watch, and no shell waiting on one: a
/// plain `Write` is the whole contract.
#[cfg(not(unix))]
pub trait WriteEnd: Write + Send + 'static {}
#[cfg(not(unix))]
impl<T: Write + Send + 'static> WriteEnd for T {}

/// Switch a descriptor to non-blocking. A failure is not fatal: the transport
/// still carries frames, its writes just keep their old blocking behaviour.
#[cfg(unix)]
fn make_non_blocking(fd: std::os::unix::io::RawFd) {
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return;
    }
    unsafe {
        libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
    }
}

/// A [`Transport`] over OS handles, with a reader thread doing the framing.
pub struct PipeTransport {
    writer: Box<dyn Write + Send>,
    /// Frames accepted in order that are not on the pipe yet, oldest first. A
    /// write that runs out of room mid-frame cannot be abandoned — the peer
    /// would resume halfway through a frame nobody could finish — so the rest
    /// waits here and leaves when the peer reads again.
    ///
    /// The transport keeps no budget of its own and never refuses a `send`:
    /// there is no `Busy` variant, because a peer that is not reading is also
    /// not asking for anything, so a refusal would have nobody to tell. The
    /// engine that owns the process owns the patience instead — a backlog past
    /// its budget is a reader that has stopped, and it takes the same crash path
    /// as silence (`RendererLimits::max_backlog_bytes` in `swiftforge-browser`).
    outbox: VecDeque<Vec<u8>>,
    /// How many bytes of the oldest frame in `outbox` are already on the wire.
    head_written: usize,
    /// How many bytes `outbox` holds, headers included: what `pending_bytes`
    /// reports minus the frame in hand.
    queued_bytes: usize,
    incoming: Receiver<Result<Message, IpcError>>,
    reader_thread: Option<std::thread::JoinHandle<()>>,
    side: Direction,
    closed: bool,
}

/// A write to a peer that is already gone must fail, never kill this process.
///
/// The two ends of this pipe are separate processes, so either one can die
/// while the other is still writing: a renderer killed by a limit, a crash or a
/// SIGKILL leaves the browser holding the write end of a pipe nobody reads.
/// POSIX answers that write with `SIGPIPE`, whose default action is to kill the
/// writer — the browser — which is precisely what the process split exists to
/// prevent. A Rust binary is safe because its runtime ignores `SIGPIPE`; a host
/// that links the engine as a library (the C ABI, the Cocoa shell, an XCTest
/// bundle) starts with the C default and dies there instead. So the disposition
/// is set here, once, before the first pipe is used: a dead peer becomes
/// `EPIPE`/`Disconnected` and the session recovers with a crash page.
fn survive_a_dead_peer() {
    #[cfg(unix)]
    {
        use std::sync::Once;

        static ONCE: Once = Once::new();
        ONCE.call_once(|| unsafe {
            libc::signal(libc::SIGPIPE, libc::SIG_IGN);
        });
    }
}

impl PipeTransport {
    /// Wrap one end of a pipe pair. `side` is the end this object represents,
    /// and it decides which messages may be sent.
    ///
    /// On Unix the write end is made non-blocking here, once, so that every
    /// `send` either puts the frame on the pipe or says why it could not — and
    /// never waits for a peer that has stopped reading.
    pub fn new<R>(reader: R, writer: impl WriteEnd, side: Direction) -> Self
    where
        R: Read + Send + 'static,
    {
        survive_a_dead_peer();
        #[cfg(unix)]
        make_non_blocking(writer.as_raw_fd());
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
            outbox: VecDeque::new(),
            head_written: 0,
            queued_bytes: 0,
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

    /// Put as much of the outbox on the pipe as the peer is reading.
    ///
    /// Nothing here waits, and nothing here decides that the peer is dead. The
    /// descriptor is non-blocking, so a full pipe is neither an error nor a
    /// death: the rest of the outbox stays where it is and the next call — a
    /// later `send`, or a `try_recv` from the shell's twice-a-second idle check
    /// — carries on from the exact byte it stopped at, in order. A renderer that
    /// is SIGSTOPped, paused in a debugger or merely behind is alive and will
    /// read again; replacing its page with a crash screen because it was quiet
    /// for a moment is the disproportional reaction this design removes.
    ///
    /// The peer is declared gone only when the OS says something about the peer
    /// itself — a closed pipe (`EPIPE`), a zero-byte write, a broken descriptor
    /// — which is a fact about the process, not a guess from a clock.
    fn flush_outbox(&mut self) -> Result<(), IpcError> {
        if self.closed {
            return Err(IpcError::Disconnected);
        }
        let mut wrote = false;
        // The head keeps its place while it goes out, partial write by partial
        // write; the next attempt resumes at `head_written`, so order holds.
        while let Some(len) = self.outbox.front().map(Vec::len) {
            if self.head_written == len {
                self.outbox.pop_front();
                self.queued_bytes -= len;
                self.head_written = 0;
                continue;
            }
            let written = {
                let rest = &self.outbox[0][self.head_written..];
                self.writer.write(rest)
            };
            match written {
                Ok(0) => return Err(self.peer_gone()),
                Ok(n) => {
                    self.head_written += n;
                    wrote = true;
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
                // No room right now: stop here, nothing is lost, and the next
                // attempt picks up at the same byte.
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => return Ok(()),
                Err(err) if err.kind() == std::io::ErrorKind::BrokenPipe => {
                    return Err(self.peer_gone())
                }
                Err(err) => {
                    self.closed = true;
                    return Err(IpcError::Io(err.to_string()));
                }
            }
        }
        if wrote {
            if let Err(err) = self.writer.flush() {
                self.closed = true;
                return Err(IpcError::Io(err.to_string()));
            }
        }
        Ok(())
    }

    /// The peer is gone: whatever waited in the outbox can never be delivered.
    fn peer_gone(&mut self) -> IpcError {
        self.closed = true;
        self.outbox.clear();
        self.head_written = 0;
        self.queued_bytes = 0;
        IpcError::Disconnected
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
        self.queued_bytes += frame.len();
        self.outbox.push_back(frame);
        self.flush_outbox()
    }

    fn has_backlog(&self) -> bool {
        !self.outbox.is_empty()
    }

    fn pending_bytes(&self) -> usize {
        // The frame in hand is on its way out; what queues behind it is the
        // backlog, and it is what grows without limit when the peer stops.
        self.queued_bytes - self.outbox.front().map_or(0, Vec::len)
    }

    fn try_recv(&mut self) -> Result<Option<Message>, IpcError> {
        // Servicing the pipe includes carrying the outbox out: the shell calls
        // this from its idle check, so a backlog leaves even when nothing new is
        // sent to drive it.
        let write_error = if self.closed {
            None
        } else {
            self.flush_outbox().err()
        };
        match self.incoming.try_recv() {
            Ok(Ok(msg)) => Ok(Some(msg)),
            Ok(Err(err)) => Err(err),
            // A close — or a write that gave up on its peer — ends the stream,
            // not the frames already on their way: they are handed over first,
            // and only an empty queue reports the failure.
            Err(TryRecvError::Empty) if self.closed => {
                Err(write_error.unwrap_or(IpcError::Disconnected))
            }
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => {
                Err(write_error.unwrap_or(IpcError::Disconnected))
            }
        }
    }

    fn close(&mut self) {
        self.closed = true;
        // Nothing left in the outbox can go out now, and what the reader thread
        // has already delivered is still read (see `try_recv`); dropping the
        // writer tells the peer we are done, and the reader thread ends on its
        // own when the peer closes its side.
        self.outbox.clear();
        self.head_written = 0;
        self.queued_bytes = 0;
        self.reader_thread.take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::decode_frame;
    use crate::message::{Credentials, ResourceKind};
    use std::os::unix::net::UnixStream;
    use std::time::{Duration, Instant};

    fn load(id: u64) -> Message {
        document(id, b"<p>x</p>")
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

    /// A document with `body` as its payload: big enough for one frame to fill
    /// a pipe on its own.
    fn document(id: u64, body: &[u8]) -> Message {
        Message::LoadDocument {
            request_id: id,
            url: "https://a.example/".into(),
            body: body.to_vec(),
            content_type: "text/html".into(),
            headers: Vec::new(),
        }
    }

    fn pair() -> (PipeTransport, PipeTransport) {
        // Two one-way socketpairs, the shape production has: a socketpair's two
        // halves share one open file description, so a flag set for writing on
        // it would apply to reading as well — and the write end is now made
        // non-blocking. Separating them keeps each descriptor one-directional,
        // as a child's stdin and stdout already are.
        let (browser_read, renderer_write) = UnixStream::pair().expect("socketpair");
        let (renderer_read, browser_write) = UnixStream::pair().expect("socketpair");
        let browser = PipeTransport::new(browser_read, browser_write, Direction::BrowserToRenderer);
        let renderer =
            PipeTransport::new(renderer_read, renderer_write, Direction::RendererToBrowser);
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

    /// A peer that is behind — paused, busy, or simply not reading yet — costs
    /// the writer nothing: its frames wait in the outbox and arrive, in order,
    /// once the peer drains. Nothing is abandoned, so nothing is lost, and a
    /// slow peer is never mistaken for a dead one.
    #[test]
    fn frames_wait_out_a_slow_reader_and_arrive_in_order() {
        let (write_end, read_end) = UnixStream::pair().expect("socketpair");
        // The browser's own read side, so its channel stays open for the test.
        let (browser_read, _unread) = UnixStream::pair().expect("socketpair");
        let capacity = set_send_buffer(&write_end, 4096);
        let mut browser =
            PipeTransport::new(browser_read, write_end, Direction::BrowserToRenderer);
        // Several pipefuls: the first writes fill the pipe, the rest wait in the
        // outbox until the reader below works through them.
        let frames: Vec<Message> = (0..12u64)
            .map(|id| document(id, &vec![b'x'; capacity as usize]))
            .collect();
        let total: usize = frames
            .iter()
            .map(|msg| encode_frame(msg).expect("encode").len())
            .sum();
        for msg in &frames {
            browser
                .send(msg.clone())
                .expect("a peer that is behind is not a peer that is gone");
        }

        // A reader that pauses between buffers, the way a busy renderer does.
        let (seen, seen_rx) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            let mut reader = read_end;
            let mut bytes = Vec::with_capacity(total);
            let mut buf = vec![0u8; capacity as usize];
            while bytes.len() < total {
                match reader.read(&mut buf).expect("read") {
                    0 => break,
                    n => {
                        bytes.extend_from_slice(&buf[..n]);
                        std::thread::sleep(Duration::from_millis(10));
                    }
                }
            }
            let mut messages = Vec::new();
            while let Ok((msg, used)) = decode_frame(&bytes) {
                messages.push(msg);
                bytes.drain(..used);
            }
            let _ = seen.send(messages);
        });

        // The shell drives the outbox from its idle check; here the test is the
        // driver, so it can wait for the last frame to land.
        let deadline = Instant::now() + Duration::from_secs(10);
        let delivered = loop {
            if let Ok(messages) = seen_rx.try_recv() {
                break messages;
            }
            assert!(
                Instant::now() < deadline,
                "the deferred frames never arrived"
            );
            let _ = browser.try_recv();
            std::thread::sleep(Duration::from_millis(5));
        };
        reader.join().expect("reader thread");

        assert_eq!(delivered, frames, "every deferred frame arrives, in order");
    }

    /// The backlog flag is what lets the engine tell "the renderer was spoken
    /// to" from "we queued something": a frame the pipe could not take must not
    /// count as activity, and the flag must clear once it is out.
    #[test]
    fn the_backlog_reports_frames_that_have_not_reached_the_pipe() {
        let (write_end, read_end) = UnixStream::pair().expect("socketpair");
        let (browser_read, _unread) = UnixStream::pair().expect("socketpair");
        set_send_buffer(&write_end, 4096);
        let mut browser =
            PipeTransport::new(browser_read, write_end, Direction::BrowserToRenderer);
        assert!(!browser.has_backlog(), "nothing has been sent yet");

        let message = document(1, &vec![b'x'; 64 * 1024]);
        let total = encode_frame(&message).expect("encode").len();
        browser.send(message).expect("send");
        assert!(
            browser.has_backlog(),
            "a frame the pipe could not take is a backlog"
        );

        // A reader takes all of it; the next attempt at the pipe clears it.
        let reader = std::thread::spawn(move || {
            let mut reader = read_end;
            let mut seen = 0;
            let mut buf = vec![0u8; 8 * 1024];
            while seen < total {
                match reader.read(&mut buf).expect("read") {
                    0 => break,
                    n => seen += n,
                }
            }
            seen
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        while browser.has_backlog() {
            assert!(Instant::now() < deadline, "the backlog never drained");
            let _ = browser.try_recv();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(reader.join().expect("reader thread"), total);
        assert!(!browser.has_backlog());
    }

    /// Ask for a small send buffer and report the one the kernel settled on, so
    /// a test sizes its frames against the real capacity instead of guessing.
    fn set_send_buffer(stream: &UnixStream, bytes: i32) -> i32 {
        use std::os::unix::io::AsRawFd;

        let fd = stream.as_raw_fd();
        let rc = unsafe {
            libc::setsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_SNDBUF,
                &bytes as *const i32 as *const libc::c_void,
                std::mem::size_of::<i32>() as libc::socklen_t,
            )
        };
        assert_eq!(rc, 0, "SO_SNDBUF: {}", std::io::Error::last_os_error());

        let mut actual: i32 = 0;
        let mut len = std::mem::size_of::<i32>() as libc::socklen_t;
        let rc = unsafe {
            libc::getsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_SNDBUF,
                &mut actual as *mut i32 as *mut libc::c_void,
                &mut len,
            )
        };
        assert_eq!(rc, 0, "SO_SNDBUF: {}", std::io::Error::last_os_error());
        assert!(actual > 0, "the kernel reported a {actual}-byte send buffer");
        actual
    }

    /// A reader over fixed bytes that parks instead of ending, so a test knows
    /// exactly what the transport has received when it closes.
    struct GatedReader {
        bytes: std::io::Cursor<Vec<u8>>,
        parked: std::sync::Arc<std::sync::atomic::AtomicBool>,
        release: std::sync::mpsc::Receiver<()>,
    }

    impl Read for GatedReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            match self.bytes.read(buf) {
                Ok(0) => {
                    self.parked
                        .store(true, std::sync::atomic::Ordering::SeqCst);
                    let _ = self.release.recv();
                    Ok(0)
                }
                other => other,
            }
        }
    }

    /// `close` is how a session lets go of a page, and what the renderer already
    /// sent still belongs to it: the frames already received are delivered, and
    /// only then is the peer reported gone. A close that dropped them would eat
    /// the last frame of a tab being closed.
    #[test]
    fn closing_drains_the_frames_already_received() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{mpsc, Arc};

        let message = request(7);
        let parked = Arc::new(AtomicBool::new(false));
        let (release, gate) = mpsc::channel();
        let (write_end, _unread) = UnixStream::pair().expect("socketpair");
        let mut transport = PipeTransport::new(
            GatedReader {
                bytes: std::io::Cursor::new(encode_frame(&message).expect("encode")),
                parked: parked.clone(),
                release: gate,
            },
            write_end,
            Direction::RendererToBrowser,
        );

        // The frame is in the transport's queue and the reader is parked on its
        // way out, so what follows is a close with something to deliver.
        let deadline = Instant::now() + Duration::from_secs(5);
        while !parked.load(Ordering::SeqCst) {
            assert!(
                Instant::now() < deadline,
                "the reader never received the frame"
            );
            std::thread::sleep(Duration::from_millis(1));
        }

        transport.close();
        assert_eq!(
            transport
                .try_recv()
                .expect("a received frame survives the close"),
            Some(message)
        );
        assert!(matches!(transport.try_recv(), Err(IpcError::Disconnected)));
        drop(release);
    }

    /// A frame far bigger than any buffer is accepted in one piece and arrives
    /// whole: the outbox has no size budget of its own, because traffic only
    /// queues while the peer is not reading.
    #[test]
    fn one_big_frame_is_accepted_and_arrives_whole() {
        let (write_end, read_end) = UnixStream::pair().expect("socketpair");
        let (browser_read, _unread) = UnixStream::pair().expect("socketpair");
        let mut browser =
            PipeTransport::new(browser_read, write_end, Direction::BrowserToRenderer);
        let message = document(1, &vec![b'x'; 9 * 1024 * 1024]);
        let total = encode_frame(&message).expect("encode").len();

        let (seen, seen_rx) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            let mut reader = read_end;
            let mut bytes = Vec::with_capacity(total);
            let mut buf = vec![0u8; 16 * 1024];
            while bytes.len() < total {
                match reader.read(&mut buf).expect("read") {
                    0 => break,
                    n => bytes.extend_from_slice(&buf[..n]),
                }
            }
            let _ = seen.send(bytes);
        });

        browser.send(message.clone()).expect("one big frame is still one frame");

        let deadline = Instant::now() + Duration::from_secs(10);
        let bytes = loop {
            if let Ok(bytes) = seen_rx.try_recv() {
                break bytes;
            }
            assert!(Instant::now() < deadline, "the big frame never arrived");
            let _ = browser.try_recv();
            std::thread::sleep(Duration::from_millis(2));
        };
        reader.join().expect("reader thread");

        let (decoded, used) = decode_frame(&bytes).expect("decode");
        assert_eq!(decoded, message);
        assert_eq!(used, bytes.len(), "the whole frame arrived");
    }

    #[test]
    fn a_closed_pipe_reports_disconnected_after_delivery() {
        let (mut browser, mut renderer) = pair();

        renderer.send(request(3)).expect("send");
        // The renderer "crashes": every descriptor on its end is closed at once.
        drop(renderer);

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
