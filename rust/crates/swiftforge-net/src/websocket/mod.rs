//! WebSocket (RFC 6455): a connection the engine holds open, in both
//! directions.
//!
//! Why this module exists: the engine could fetch, but it could not keep a
//! connection and exchange messages on it. RFC 6455 opens one with an HTTP/1.1
//! upgrade and then frames what crosses it, so it belongs here, beside the
//! HTTP transports, rather than in the page layer.
//!
//! Scope, and nothing more: a client (never a server), text and binary
//! messages, fragments, ping/pong, an orderly close, over `ws://` and
//! `wss://`. TLS is the HTTP/2 path's — the platform roots plus any root the
//! caller added, never a relaxed check.
//!
//! What is absent is named rather than implied: there is no `new WebSocket`
//! binding in `swiftforge-webapi` yet, so a page cannot open one and no socket
//! passes through the broker; `permessage-deflate` is not offered; there is no
//! proxy support and no automatic reconnect. A subprotocol is passed through
//! and checked against the names the caller offered, and that is all.

mod digest;
mod frame;
mod handshake;

pub use handshake::{accept_for, Options};

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use ring::rand::SecureRandom;

use crate::fetcher::FetchError;

/// One message the socket received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    Text(String),
    Binary(Vec<u8>),
    /// The answer to a ping this client sent. A ping the server sends is
    /// answered by the socket itself and never handed to the caller.
    Pong(Vec<u8>),
    /// The server closed the socket: this code and reason came with it, and
    /// nothing more can arrive.
    Close { code: u16, reason: String },
}

/// The connection's bytes: a plain socket, or the same socket under TLS.
enum Socket {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

impl Read for Socket {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Socket::Plain(stream) => stream.read(buffer),
            Socket::Tls(stream) => stream.read(buffer),
        }
    }
}

impl Write for Socket {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        match self {
            Socket::Plain(stream) => stream.write(buffer),
            Socket::Tls(stream) => stream.write(buffer),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Socket::Plain(stream) => stream.flush(),
            Socket::Tls(stream) => stream.flush(),
        }
    }
}

impl Socket {
    fn set_read_timeout(&self, timeout: Option<Duration>) -> std::io::Result<()> {
        match self {
            Socket::Plain(stream) => stream.set_read_timeout(timeout),
            Socket::Tls(stream) => stream.sock.set_read_timeout(timeout),
        }
    }
}

/// One open WebSocket. Dropping it sends a normal close and closes the
/// connection; a caller that wants to read the server's farewell calls
/// [`WebSocket::close`] and then [`WebSocket::recv`] itself.
pub struct WebSocket {
    socket: Socket,
    random: ring::rand::SystemRandom,
    subprotocol: Option<String>,
    closed: bool,
    /// The fragments of a message that a control frame interrupted. It lives
    /// on the socket, not in one [`WebSocket::recv`] call, so a pong between
    /// fragments does not drop the message it interrupts.
    partial: Option<(frame::Opcode, Vec<u8>)>,
}

impl WebSocket {
    /// Open `url` with no origin, subprotocols or extra headers.
    pub fn connect(url: &str) -> Result<WebSocket, FetchError> {
        Self::connect_with(url, &Options::default())
    }

    /// Open `url`, trusting only the platform roots.
    pub fn connect_with(url: &str, options: &Options) -> Result<WebSocket, FetchError> {
        Self::build(url, options, None)
    }

    /// Open `url`, also trusting `der` (an enterprise root, or a test server).
    /// Trust is added, never relaxed.
    pub fn with_extra_root_der(url: &str, der: Vec<u8>) -> Result<WebSocket, FetchError> {
        Self::build(url, &Options::default(), Some(der))
    }

    fn build(
        url: &str,
        options: &Options,
        extra_root: Option<Vec<u8>>,
    ) -> Result<WebSocket, FetchError> {
        let target = handshake::Target::parse(url)?;
        let deadline = options.timeout.unwrap_or(Duration::from_secs(30));
        let tcp = dial(&target.host, target.port, deadline)?;
        // Latency, not throughput: a frame is small and a page waits for it.
        let _ = tcp.set_nodelay(true);
        let _ = tcp.set_write_timeout(Some(deadline));
        let _ = tcp.set_read_timeout(Some(deadline));

        let socket = if target.secure {
            let config = handshake::tls_config(extra_root)?;
            let name = rustls::pki_types::ServerName::try_from(target.host.clone())
                .map_err(|e| FetchError::Transport(format!("websocket tls name: {e}")))?;
            let connection = rustls::ClientConnection::new(config, name)
                .map_err(|e| FetchError::Transport(format!("websocket tls: {e}")))?;
            Socket::Tls(Box::new(rustls::StreamOwned::new(connection, tcp)))
        } else {
            Socket::Plain(tcp)
        };
        let mut socket = socket;

        let random = ring::rand::SystemRandom::new();
        let mut nonce = [0u8; 16];
        random
            .fill(&mut nonce)
            .map_err(|_| FetchError::Transport("no randomness for the handshake key".into()))?;
        let key = digest::base64(&nonce);

        let head = handshake::request_head(&target, &key, options)?;
        socket.write_all(head.as_bytes()).map_err(io_error)?;
        socket.flush().map_err(io_error)?;
        let answer = handshake::read_head(&mut socket)?;
        let subprotocol = handshake::check_answer(&answer, &key, &options.subprotocols)?;
        // The deadline covers the handshake. A socket that idles afterwards
        // waits for its caller, not for a clock.
        socket.set_read_timeout(None).map_err(io_error)?;
        Ok(WebSocket {
            socket,
            random,
            subprotocol,
            closed: false,
            partial: None,
        })
    }

    /// The subprotocol the server selected, if it selected one.
    pub fn subprotocol(&self) -> Option<&str> {
        self.subprotocol.as_deref()
    }

    /// Set how long [`WebSocket::recv`] waits before it reports
    /// [`crate::FetchError::Timeout`]. A host that owns the socket in a thread of
    /// its own uses this to look for work between reads; `None` waits forever,
    /// which is what [`WebSocket::connect`] leaves in place.
    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> Result<(), FetchError> {
        self.socket.set_read_timeout(timeout).map_err(io_error)
    }

    pub fn send_text(&mut self, text: &str) -> Result<(), FetchError> {
        self.send(frame::Opcode::Text, text.as_bytes())
    }

    pub fn send_binary(&mut self, bytes: &[u8]) -> Result<(), FetchError> {
        self.send(frame::Opcode::Binary, bytes)
    }

    /// Send a ping. The matching pong arrives at [`WebSocket::recv`] as
    /// [`Message::Pong`]; a server's own ping is answered without the caller.
    pub fn ping(&mut self, payload: &[u8]) -> Result<(), FetchError> {
        if payload.len() > 125 {
            return Err(protocol("a ping carries at most 125 bytes"));
        }
        self.send(frame::Opcode::Ping, payload)
    }

    /// The next message, with fragments joined and control frames handled.
    pub fn recv(&mut self) -> Result<Message, FetchError> {
        loop {
            let frame = frame::read(&mut self.socket)?;
            match frame.opcode {
                frame::Opcode::Ping => self.send(frame::Opcode::Pong, &frame.payload)?,
                frame::Opcode::Pong => return Ok(Message::Pong(frame.payload)),
                frame::Opcode::Close => {
                    let (code, reason) = close_details(&frame.payload);
                    // An unfinished message does not survive the close.
                    self.partial = None;
                    // A close is answered with a close, and it is the last
                    // frame either side sends.
                    let _ = self.answer_close(&frame.payload);
                    return Ok(Message::Close { code, reason });
                }
                frame::Opcode::Text | frame::Opcode::Binary => {
                    if self.partial.is_some() {
                        return Err(protocol("a new message began before the last one ended"));
                    }
                    if frame.fin {
                        return message(frame.opcode, frame.payload);
                    }
                    self.partial = Some((frame.opcode, frame.payload));
                }
                frame::Opcode::Continuation => {
                    let Some((opcode, mut bytes)) = self.partial.take() else {
                        return Err(protocol("a continuation arrived with nothing to continue"));
                    };
                    bytes.extend_from_slice(&frame.payload);
                    if frame.fin {
                        return message(opcode, bytes);
                    }
                    self.partial = Some((opcode, bytes));
                }
            }
        }
    }

    /// Send a close frame. It does not wait for the server's answer; a caller
    /// that wants it reads [`WebSocket::recv`] afterwards.
    pub fn close(&mut self, code: u16, reason: &str) -> Result<(), FetchError> {
        if self.closed {
            return Ok(());
        }
        let mut payload = code.to_be_bytes().to_vec();
        payload.extend_from_slice(reason.as_bytes());
        if payload.len() > 125 {
            return Err(protocol("a close reason carries at most 123 bytes"));
        }
        self.send_close(&payload)
    }

    /// Answer the server's close frame. The answer repeats a code that may go
    /// on the wire, is empty when the server sent no code, and is 1002 for a
    /// code that must never appear on it (§7.4.1).
    fn answer_close(&mut self, received: &[u8]) -> Result<(), FetchError> {
        if received.len() < 2 {
            return self.send_close(&[]);
        }
        let code = u16::from_be_bytes([received[0], received[1]]);
        if may_send(code) {
            self.send_close(received)
        } else {
            self.send_close(&1002u16.to_be_bytes())
        }
    }

    /// Write one close frame and mark the socket closed. This is the only
    /// place a close frame is written, so the code check here covers every
    /// caller. An empty payload is "closed, no status" (§5.5.1).
    fn send_close(&mut self, payload: &[u8]) -> Result<(), FetchError> {
        if self.closed {
            return Ok(());
        }
        if payload.len() >= 2 {
            let code = u16::from_be_bytes([payload[0], payload[1]]);
            if !may_send(code) {
                return Err(protocol(&format!(
                    "close code {code} has no value on the wire"
                )));
            }
        }
        self.closed = true;
        let mask = self.mask()?;
        self.socket
            .write_all(&frame::encode(frame::Opcode::Close, payload, true, mask))
            .map_err(io_error)?;
        self.socket.flush().map_err(io_error)
    }

    fn send(&mut self, opcode: frame::Opcode, payload: &[u8]) -> Result<(), FetchError> {
        if self.closed {
            return Err(protocol("the socket is closed"));
        }
        let mask = self.mask()?;
        self.socket
            .write_all(&frame::encode(opcode, payload, true, mask))
            .map_err(io_error)?;
        self.socket.flush().map_err(io_error)
    }

    fn mask(&self) -> Result<[u8; 4], FetchError> {
        let mut mask = [0u8; 4];
        self.random
            .fill(&mut mask)
            .map_err(|_| FetchError::Transport("no randomness for the frame mask".into()))?;
        Ok(mask)
    }
}

impl Drop for WebSocket {
    fn drop(&mut self) {
        let _ = self.close(1000, "");
    }
}

/// The address to dial. A name is resolved once here, and each address is
/// tried until one connects.
fn dial(host: &str, port: u16, timeout: Duration) -> Result<TcpStream, FetchError> {
    let addresses = (host, port)
        .to_socket_addrs()
        .map_err(|e| FetchError::Transport(format!("resolve {host}: {e}")))?;
    let mut last = None;
    for address in addresses {
        match TcpStream::connect_timeout(&address, timeout) {
            Ok(stream) => return Ok(stream),
            Err(error) => last = Some(error),
        }
    }
    Err(FetchError::Transport(match last {
        Some(error) => format!("connect {host}:{port}: {error}"),
        None => format!("{host} has no address"),
    }))
}

/// A completed message, or a text frame that is not valid UTF-8.
fn message(opcode: frame::Opcode, payload: Vec<u8>) -> Result<Message, FetchError> {
    match opcode {
        frame::Opcode::Text => match String::from_utf8(payload) {
            Ok(text) => Ok(Message::Text(text)),
            Err(_) => Err(protocol("a text message was not valid UTF-8")),
        },
        _ => Ok(Message::Binary(payload)),
    }
}

/// Whether `code` may be written in a close frame. 1005 and 1006 report a
/// state a frame cannot carry, 1015 the same for TLS, 1004 is reserved, and the
/// ranges below 1000 and from 5000 up are not assigned (§7.4).
fn may_send(code: u16) -> bool {
    (1000..5000).contains(&code) && !matches!(code, 1004 | 1005 | 1006 | 1015)
}

/// The code and reason a close frame carries. A frame with no payload means
/// "closed, no status", which is 1005 and has no wire value of its own.
fn close_details(payload: &[u8]) -> (u16, String) {
    if payload.len() < 2 {
        return (1005, String::new());
    }
    let code = u16::from_be_bytes([payload[0], payload[1]]);
    (code, String::from_utf8_lossy(&payload[2..]).into_owned())
}

pub(crate) fn io_error(error: std::io::Error) -> FetchError {
    if matches!(
        error.kind(),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
    ) {
        FetchError::Timeout
    } else {
        FetchError::Transport(format!("websocket: {error}"))
    }
}

pub(crate) fn protocol(message: &str) -> FetchError {
    FetchError::Transport(format!("websocket protocol error: {message}"))
}
