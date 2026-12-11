#![cfg(feature = "websocket")]
//! A WebSocket is a checked handshake and then frames in both directions.
//!
//! Why these tests exist: the engine could fetch but not hold a connection
//! open. Each test drives a real loopback socket and asserts on the bytes that
//! crossed it, so the masking, the fragmentation and the handshake checks are
//! proven against a server that is not this client.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use swiftforge_net::{accept_for, Message, Options, WebSocket};

const CONTINUATION: u8 = 0x0;
const TEXT: u8 = 0x1;
const CLOSE: u8 = 0x8;
const PING: u8 = 0x9;
const PONG: u8 = 0xa;

#[test]
fn a_sent_message_comes_back_through_the_socket() {
    let server = Server::start(|mut socket| {
        let head = read_head(&mut socket);
        let key = header(&head, "sec-websocket-key").expect("the client sends a key");
        write_handshake(&mut socket, &key, None);
        let (opcode, payload) = read_client_frame(&mut socket);
        assert_eq!(opcode, TEXT, "the text travels as a text frame");
        assert_eq!(payload, b"hello", "and arrives unmasked");
        write_frame(&mut socket, TEXT, b"hello", true);
        head
    });

    let options = Options {
        origin: Some("https://example.test".to_string()),
        timeout: Some(Duration::from_secs(10)),
        ..Options::default()
    };
    let mut socket =
        WebSocket::connect_with(&server.url("/chat"), &options).expect("the handshake passes");
    assert_eq!(socket.subprotocol(), None);
    socket.send_text("hello").expect("the text is sent");
    assert_eq!(
        socket.recv().expect("the echo arrives"),
        Message::Text("hello".into())
    );

    let head = server.finish();
    assert!(head.starts_with("GET /chat HTTP/1.1\r\n"), "{head}");
    assert!(
        head.to_ascii_lowercase()
            .contains("origin: https://example.test\r\n"),
        "the caller's origin is sent: {head}"
    );
    assert!(head.contains("Sec-WebSocket-Version: 13\r\n"), "{head}");
}

#[test]
fn a_ping_is_answered_with_a_pong() {
    let server = Server::start(|mut socket| {
        let head = read_head(&mut socket);
        let key = header(&head, "sec-websocket-key").expect("a key");
        write_handshake(&mut socket, &key, None);
        write_frame(&mut socket, PING, b"beat", true);
        let (opcode, payload) = read_client_frame(&mut socket);
        assert_eq!(
            (opcode, payload.as_slice()),
            (PONG, b"beat".as_slice()),
            "the ping comes back as a pong with its own payload"
        );
        write_frame(&mut socket, TEXT, b"after", true);
        head
    });

    let mut socket = WebSocket::connect(&server.url("/ping")).expect("the handshake passes");
    // A ping is not a message: the next message is the text that follows it.
    assert_eq!(
        socket.recv().expect("the text arrives"),
        Message::Text("after".into())
    );
    server.finish();
}

#[test]
fn a_fragmented_message_is_joined() {
    let server = Server::start(|mut socket| {
        let head = read_head(&mut socket);
        let key = header(&head, "sec-websocket-key").expect("a key");
        write_handshake(&mut socket, &key, None);
        write_frame(&mut socket, TEXT, b"hel", false);
        write_frame(&mut socket, CONTINUATION, b"lo", true);
        head
    });

    let mut socket = WebSocket::connect(&server.url("/fragments")).expect("the handshake passes");
    assert_eq!(
        socket.recv().expect("the joined message arrives"),
        Message::Text("hello".into())
    );
    server.finish();
}

#[test]
fn a_pong_between_fragments_keeps_the_message() {
    let server = Server::start(|mut socket| {
        let head = read_head(&mut socket);
        let key = header(&head, "sec-websocket-key").expect("a key");
        write_handshake(&mut socket, &key, None);
        write_frame(&mut socket, TEXT, b"hel", false);
        write_frame(&mut socket, PONG, b"beat", true);
        write_frame(&mut socket, CONTINUATION, b"lo", true);
        head
    });

    let mut socket = WebSocket::connect(&server.url("/interrupted")).expect("the handshake passes");
    assert_eq!(
        socket.recv().expect("the pong arrives"),
        Message::Pong(b"beat".to_vec()),
        "the pong comes first, and it is the whole pull"
    );
    assert_eq!(
        socket.recv().expect("the message still arrives"),
        Message::Text("hello".into()),
        "the fragment held across the pong is joined, not lost"
    );
    server.finish();
}

#[test]
fn an_empty_close_is_answered_with_an_empty_close() {
    let server = Server::start(|mut socket| {
        let head = read_head(&mut socket);
        let key = header(&head, "sec-websocket-key").expect("a key");
        write_handshake(&mut socket, &key, None);
        write_frame(&mut socket, CLOSE, b"", true);
        let (opcode, payload) = read_client_frame(&mut socket);
        assert_eq!(opcode, CLOSE, "the close is answered with a close");
        assert!(
            payload.is_empty(),
            "1005 means no status and is never on the wire: {payload:?}"
        );
        head
    });

    let mut socket = WebSocket::connect(&server.url("/bye")).expect("the handshake passes");
    assert_eq!(
        socket.recv().expect("the close arrives"),
        Message::Close {
            code: 1005,
            reason: String::new()
        },
        "the caller still learns that the close carried no status"
    );
    server.finish();
}

#[test]
fn a_close_code_with_no_wire_value_is_refused() {
    let server = Server::start(|mut socket| {
        let head = read_head(&mut socket);
        let key = header(&head, "sec-websocket-key").expect("a key");
        write_handshake(&mut socket, &key, None);
        let (opcode, payload) = read_client_frame(&mut socket);
        assert_eq!(opcode, CLOSE, "the close that is allowed is sent");
        assert_eq!(
            u16::from_be_bytes([payload[0], payload[1]]),
            1000,
            "and it is the code the caller asked for, so the refused one never reached the wire"
        );
        head
    });

    let mut socket = WebSocket::connect(&server.url("/codes")).expect("the handshake passes");
    for code in [1005, 1006, 1015, 1004, 0, 5000] {
        let error = socket
            .close(code, "")
            .expect_err(&format!("{code} has no value on the wire"));
        assert!(
            error.to_string().contains(&code.to_string()),
            "the failure names the code: {error}"
        );
    }
    socket.close(1000, "").expect("a normal close is sent");
    server.finish();
}

#[test]
fn a_close_code_that_no_server_may_send_is_answered_with_1002() {
    let server = Server::start(|mut socket| {
        let head = read_head(&mut socket);
        let key = header(&head, "sec-websocket-key").expect("a key");
        write_handshake(&mut socket, &key, None);
        write_frame(&mut socket, CLOSE, &1006u16.to_be_bytes(), true);
        let (opcode, payload) = read_client_frame(&mut socket);
        assert_eq!(opcode, CLOSE, "the close is answered");
        assert_eq!(
            u16::from_be_bytes([payload[0], payload[1]]),
            1002,
            "a code that never goes on the wire is not echoed"
        );
        head
    });

    let mut socket = WebSocket::connect(&server.url("/bad-close")).expect("the handshake passes");
    assert_eq!(
        socket.recv().expect("the close arrives"),
        Message::Close {
            code: 1006,
            reason: String::new()
        },
        "the caller still learns what the server sent"
    );
    server.finish();
}

#[test]
fn a_handshake_with_the_wrong_accept_key_is_refused() {
    let server = Server::start(|mut socket| {
        let head = read_head(&mut socket);
        let key = header(&head, "sec-websocket-key").expect("a key");
        write_handshake(&mut socket, &key, Some("not-the-answer"));
        head
    });

    let error = match WebSocket::connect(&server.url("/wrong")) {
        Ok(_) => panic!("a wrong accept value must be refused"),
        Err(error) => error,
    };
    assert!(
        error.to_string().contains("Sec-WebSocket-Accept"),
        "the failure names the check: {error}"
    );
    server.finish();
}

#[test]
fn an_answer_that_is_not_101_is_refused() {
    let server = Server::start(|mut socket| {
        let head = read_head(&mut socket);
        socket
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
            .expect("the answer");
        head
    });

    let error = match WebSocket::connect(&server.url("/missing")) {
        Ok(_) => panic!("a 404 is not an upgrade"),
        Err(error) => error,
    };
    assert!(
        error.to_string().contains("404"),
        "the failure names the status: {error}"
    );
    server.finish();
}

#[test]
fn a_secure_socket_handshakes_over_tls() {
    let key = rcgen::KeyPair::generate().expect("a test key");
    let params =
        rcgen::CertificateParams::new(vec!["127.0.0.1".to_string()]).expect("certificate params");
    let cert = params.self_signed(&key).expect("a self-signed certificate");
    // One copy is the server's identity; the other is the root the client is
    // told to trust.
    let root = cert.der().to_vec();
    let server_root = root.clone();
    let key_der = key.serialize_der();

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let address = listener.local_addr().expect("local addr");
    let handle = thread::spawn(move || {
        let (tcp, _) = listener.accept().expect("one connection");
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("tls versions")
            .with_no_client_auth()
            .with_single_cert(
                vec![rustls::pki_types::CertificateDer::from(server_root)],
                rustls::pki_types::PrivateKeyDer::Pkcs8(key_der.into()),
            )
            .expect("a server certificate");
        let connection =
            rustls::ServerConnection::new(Arc::new(config)).expect("a server connection");
        let mut socket = rustls::StreamOwned::new(connection, tcp);
        let head = read_head(&mut socket);
        let key = header(&head, "sec-websocket-key").expect("a key");
        write_handshake(&mut socket, &key, None);
        let (opcode, payload) = read_client_frame(&mut socket);
        assert_eq!((opcode, payload), (TEXT, b"tls".to_vec()));
        write_frame(&mut socket, TEXT, b"tls", true);
        head
    });

    let url = format!("wss://{address}/secure");
    let mut socket = WebSocket::with_extra_root_der(&url, root).expect("the TLS handshake");
    socket.send_text("tls").expect("the text is sent");
    assert_eq!(
        socket.recv().expect("the echo arrives over TLS"),
        Message::Text("tls".into())
    );
    handle.join().expect("the server finished");
}

/// A running loopback server on `127.0.0.1`, serving one connection.
struct Server {
    base: String,
    handle: Option<thread::JoinHandle<String>>,
}

impl Server {
    fn start<F>(serve: F) -> Server
    where
        F: FnOnce(TcpStream) -> String + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let address = listener.local_addr().expect("local addr");
        let handle = thread::spawn(move || {
            let (socket, _) = listener.accept().expect("one connection");
            serve(socket)
        });
        Server {
            base: format!("ws://{address}"),
            handle: Some(handle),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    fn finish(mut self) -> String {
        self.handle
            .take()
            .expect("a server")
            .join()
            .expect("the server finished")
    }
}

fn read_head(socket: &mut impl Read) -> String {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        socket.read_exact(&mut byte).expect("a request head");
        head.push(byte[0]);
    }
    String::from_utf8(head).expect("utf-8")
}

fn header(head: &str, name: &str) -> Option<String> {
    head.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.trim()
            .eq_ignore_ascii_case(name)
            .then(|| value.trim().to_string())
    })
}

fn write_handshake(socket: &mut impl Write, key: &str, accept: Option<&str>) {
    let accept = accept
        .map(str::to_string)
        .unwrap_or_else(|| accept_for(key));
    let answer = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    socket.write_all(answer.as_bytes()).expect("the answer");
    socket.flush().expect("flush");
}

/// A server frame. A server never masks one.
fn write_frame(socket: &mut impl Write, opcode: u8, payload: &[u8], fin: bool) {
    let mut bytes = vec![(if fin { 0x80 } else { 0 }) | opcode];
    let length = payload.len();
    if length < 126 {
        bytes.push(length as u8);
    } else {
        bytes.push(126);
        bytes.extend_from_slice(&(length as u16).to_be_bytes());
    }
    bytes.extend_from_slice(payload);
    socket.write_all(&bytes).expect("a server frame");
    socket.flush().expect("flush");
}

/// A client frame: the mask is required, so a frame without one fails here.
fn read_client_frame(socket: &mut impl Read) -> (u8, Vec<u8>) {
    let mut head = [0u8; 2];
    socket.read_exact(&mut head).expect("a frame head");
    assert_eq!(head[1] & 0x80, 0x80, "a client masks every frame");
    let opcode = head[0] & 0x0f;
    let mut length = usize::from(head[1] & 0x7f);
    if length == 126 {
        let mut extra = [0u8; 2];
        socket.read_exact(&mut extra).expect("a frame length");
        length = usize::from(u16::from_be_bytes(extra));
    }
    let mut mask = [0u8; 4];
    socket.read_exact(&mut mask).expect("a mask");
    let mut payload = vec![0u8; length];
    socket.read_exact(&mut payload).expect("a payload");
    for (index, byte) in payload.iter_mut().enumerate() {
        *byte ^= mask[index % 4];
    }
    (opcode, payload)
}
