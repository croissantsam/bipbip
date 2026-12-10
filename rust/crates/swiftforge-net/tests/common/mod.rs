#![allow(dead_code)]
//! A loopback HTTP server for tests: it records the request heads it received
//! and answers with the bytes the test chose. No test here touches the real
//! internet.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

/// A running server on `127.0.0.1`.
pub struct Server {
    pub base: String,
    requests: Arc<Mutex<Vec<String>>>,
    handle: Option<thread::JoinHandle<()>>,
}

impl Server {
    /// Serve `count` connections, each answered with the bytes `respond`
    /// returns for the request head.
    pub fn serve<F>(count: usize, respond: F) -> Server
    where
        F: Fn(&str) -> Vec<u8> + Send + 'static,
    {
        Server::serve_parts(count, move |head| vec![respond(head)])
    }

    /// Serve `count` connections, writing `respond`'s parts one at a time with
    /// a short pause between them, so a body really does arrive in pieces.
    pub fn serve_parts<F>(count: usize, respond: F) -> Server
    where
        F: Fn(&str) -> Vec<Vec<u8>> + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let base = format!("http://{}", listener.local_addr().expect("local addr"));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&requests);
        let handle = thread::spawn(move || {
            for _ in 0..count {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let head = read_head(&mut stream);
                for part in respond(&head) {
                    let _ = stream.write_all(&part);
                    let _ = stream.flush();
                    if !part.is_empty() {
                        thread::sleep(Duration::from_millis(10));
                    }
                }
                let _ = stream.shutdown(Shutdown::Write);
                seen.lock().unwrap().push(head);
            }
        });
        Server {
            base,
            requests,
            handle: Some(handle),
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    /// Wait for the server to finish and hand back what it received.
    pub fn finish(mut self) -> Vec<String> {
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        self.requests.lock().unwrap().clone()
    }
}

/// A complete HTTP/1.1 response with a `Content-Length`.
pub fn response(status: &str, headers: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
    let mut out = format!("HTTP/1.1 {status}\r\n").into_bytes();
    for (name, value) in headers {
        out.extend(format!("{name}: {value}\r\n").as_bytes());
    }
    out.extend(format!("content-length: {}\r\n\r\n", body.len()).as_bytes());
    out.extend_from_slice(body);
    out
}

/// A response head for a chunked body, with no length: the pieces follow.
pub fn chunked_head(status: &str, headers: &[(&str, &str)]) -> Vec<u8> {
    let mut out = format!("HTTP/1.1 {status}\r\n").into_bytes();
    for (name, value) in headers {
        out.extend(format!("{name}: {value}\r\n").as_bytes());
    }
    out.extend_from_slice(b"transfer-encoding: chunked\r\n\r\n");
    out
}

/// One chunk of a chunked body.
pub fn chunk(bytes: &[u8]) -> Vec<u8> {
    let mut out = format!("{:x}\r\n", bytes.len()).into_bytes();
    out.extend_from_slice(bytes);
    out.extend_from_slice(b"\r\n");
    out
}

/// The chunk that ends a chunked body.
pub fn chunk_end() -> Vec<u8> {
    b"0\r\n\r\n".to_vec()
}

fn read_head(stream: &mut TcpStream) -> String {
    let mut request = Vec::new();
    let mut buffer = [0u8; 2048];
    loop {
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                request.extend_from_slice(&buffer[..read]);
                if request.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&request).into_owned()
}
