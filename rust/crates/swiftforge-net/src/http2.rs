//! HTTP/2: a hop over a connection that chose `h2` from the ALPN list.
//!
//! Why a second transport exists: `ureq` 3 speaks HTTP/1.1 only, so a server
//! that answers `h2` to a modern client cannot be reached at all through it.
//! This module offers `h2` then `http/1.1` in the handshake and drives the `h2`
//! client when the server picks `h2`. It answers **one hop**; the redirect,
//! cookie and deadline rules stay in [`crate::UreqFetcher`], which asks here
//! only for one request's bytes — whole ([`Http2Client::request`]) or as a live
//! body ([`Http2Client::open`]).
//!
//! Two things outlive one request, and both are why the client sits on the
//! fetcher rather than on each call: the ALPN result per authority (an
//! HTTP/1.1-only site is probed once, not once per request), and the connection
//! itself (a second request reuses it, which is what HTTP/2 exists for). A kept
//! connection the server has closed is dropped and the request retried once
//! **only** for `GET`/`HEAD`/`OPTIONS`; a `POST` reports the failure instead of
//! risking a second write.
//!
//! Server push is refused, not kept: the page cannot use a resource it never
//! asked for, so each promise is taken off the connection and its stream reset
//! with `CANCEL` (RFC 9113 section 8.1) — one code for every refusal. The
//! promise is taken either way, because a promised stream nobody reads holds
//! flow-control credit and could slow the request the page did make.
//!
//! Not covered: HTTP/3 (its own module). The pool keeps one connection per
//! authority and never closes it early: it ends when the server does or the
//! client is dropped.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[cfg(feature = "ureq")]
use crate::doh::DohResolver;
use crate::fetcher::{FetchError, Method};
use crate::http2_hop::{build_config, build_request, head_parts, hop_target, transport, Hop};
use crate::http2_stream::live_body;

/// The request half of one HTTP/2 connection.
type Sender = h2::client::SendRequest<bytes::Bytes>;

/// One hop's answer, with the body already read out of its data frames.
#[derive(Debug, Clone)]
pub struct HopResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// One hop's answer with its body still arriving.
pub struct HopStream {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    /// The body, read as it arrives. Dropping it cancels the stream.
    pub reader: Box<dyn Read + Send>,
}

/// The HTTP/2 client: the ALPN policy, the async runtime the connection runs
/// on, the authorities already known to prefer HTTP/1.1, and the live
/// connection of each authority that speaks HTTP/2.
///
/// The runtime has one worker thread of its own. The engine is a blocking
/// caller and stays one: a request blocks its thread on the runtime, while the
/// worker keeps the connection's framing driven — that is what holds a kept
/// connection open between requests, and what lets a streamed body deliver its
/// next data frame while the caller waits inside `read`.
pub struct Http2Client {
    config: Arc<rustls::ClientConfig>,
    /// Held behind an `Arc` because a streamed body outlives the call that
    /// opened it: its reader blocks on this runtime for the next data frame.
    runtime: Arc<tokio::runtime::Runtime>,
    plain: Mutex<HashSet<String>>,
    pool: Mutex<HashMap<String, Sender>>,
    /// The name resolver, when a DoH endpoint is configured. The socket goes to
    /// the address it answers; the TLS name stays the origin's (ADR 0063).
    #[cfg(feature = "ureq")]
    doh: Option<DohResolver>,
}

impl Http2Client {
    /// A client over the platform roots, offering `h2` first.
    pub fn new() -> Self {
        Self::build(None).expect("the ring provider supports the default TLS versions")
    }

    /// The same, also trusting `der` (an enterprise root, or a test server).
    /// Trust is added, never relaxed: an unknown certificate still fails.
    pub fn with_extra_root_der(der: Vec<u8>) -> Result<Self, FetchError> {
        Self::build(Some(der))
    }

    fn build(extra_root: Option<Vec<u8>>) -> Result<Self, FetchError> {
        let config = build_config(extra_root)?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("swiftforge-http2")
            .enable_all()
            .build()
            .map_err(|e| FetchError::Transport(format!("no async runtime: {e}")))?;
        Ok(Self {
            config,
            runtime: Arc::new(runtime),
            plain: Mutex::new(HashSet::new()),
            pool: Mutex::new(HashMap::new()),
            #[cfg(feature = "ureq")]
            doh: None,
        })
    }

    /// The same client, with a name resolver in front of its dials.
    #[cfg(feature = "ureq")]
    pub(crate) fn with_parts(
        extra_root: Option<Vec<u8>>,
        doh: Option<DohResolver>,
    ) -> Result<Self, FetchError> {
        let mut client = Self::build(extra_root)?;
        client.doh = doh;
        Ok(client)
    }

    /// Send one request over HTTP/2.
    ///
    /// `Ok(None)` means the server did not select `h2` — the caller must send
    /// the request over HTTP/1.1 instead. `Err` is a real failure of a server
    /// that did select `h2`, and is not retried over another protocol:
    /// silently answering from one would hide the defect.
    pub fn request(
        &self,
        url: &str,
        method: Method,
        headers: &[(String, String)],
        body: Option<&[u8]>,
        timeout: Option<Duration>,
    ) -> Result<Option<HopResponse>, FetchError> {
        let Some(hop) = hop_target(url)? else {
            return Ok(None);
        };
        if self.is_plain(&hop.authority) {
            return Ok(None);
        }
        let method = method.as_str();
        let body = body.unwrap_or(&[]);
        // Repeating a write on a fresh connection could duplicate it; a read
        // cannot. Only the reads get the retry a stale pool entry needs.
        let safe_to_retry = matches!(method, "GET" | "HEAD" | "OPTIONS");

        if let Some(sender) = self.pooled(&hop.authority) {
            // `drive` answers the future's own result, so the two layers are
            // flattened: a timeout and a protocol error are both failures here.
            let answer = self
                .drive(self.exchange(sender, &hop.uri, method, headers, body), timeout)
                .and_then(|answer| answer);
            match answer {
                Ok(response) => return Ok(Some(response)),
                Err(e) => {
                    // The connection a server closed (GOAWAY, a restart) is
                    // still in the map; forget it so the next request dials.
                    self.forget(&hop.authority);
                    if !safe_to_retry {
                        return Err(e);
                    }
                }
            }
        }

        let connected = self
            .drive(self.connect_and_ask(&hop, method, headers, body), timeout)
            .and_then(|answer| answer)?;
        match connected {
            Some((sender, response)) => {
                self.keep(&hop.authority, sender);
                Ok(Some(response))
            }
            None => {
                self.note_plain(&hop.authority);
                Ok(None)
            }
        }
    }

    /// Send one `GET` and hand back its head with the body still arriving.
    ///
    /// `Ok(None)` means the server did not select `h2`, as in [`Self::request`]:
    /// the caller must open the stream over HTTP/1.1 instead. A stream is
    /// always a `GET`, so a kept connection the server closed is dialled again.
    ///
    /// `timeout` covers the handshake and the head only. The body has no
    /// deadline: an event stream has no end to wait for, and a download stops
    /// when the caller drops the reader.
    pub fn open(
        &self,
        url: &str,
        headers: &[(String, String)],
        timeout: Option<Duration>,
    ) -> Result<Option<HopStream>, FetchError> {
        let Some(hop) = hop_target(url)? else {
            return Ok(None);
        };
        if self.is_plain(&hop.authority) {
            return Ok(None);
        }

        if let Some(sender) = self.pooled(&hop.authority) {
            match self.stream_hop(sender, &hop.uri, headers, timeout) {
                Ok((sender, head)) => return Ok(Some(self.hand_over(&hop.authority, sender, head))),
                Err(error) => {
                    self.forget(&hop.authority);
                    tracing::debug!(%error, url, "http/2: a kept connection failed; dialling again");
                }
            }
        }

        let connected = self
            .drive(self.connect(&hop), timeout)
            .and_then(|connected| connected)?;
        let Some(sender) = connected else {
            self.note_plain(&hop.authority);
            return Ok(None);
        };
        let (sender, head) = self.stream_hop(sender, &hop.uri, headers, timeout)?;
        Ok(Some(self.hand_over(&hop.authority, sender, head)))
    }

    /// A fresh connection to `hop`, or `None` when the server answered
    /// `http/1.1` to the ALPN offer.
    async fn connect(&self, hop: &Hop) -> Result<Option<Sender>, FetchError> {
        // A configured resolver decides the address; without one the dial keeps
        // the socket API's own lookup, which tries every address.
        #[cfg(feature = "ureq")]
        let address = match &self.doh {
            Some(resolver) => Some(
                *resolver
                    .lookup(&hop.host, hop.port)?
                    .first()
                    .ok_or_else(|| FetchError::Transport(format!("{} has no address", hop.host)))?,
            ),
            None => None,
        };
        #[cfg(not(feature = "ureq"))]
        let address = None;
        connect_h2(Arc::clone(&self.config), hop, address).await
    }

    /// The whole-body path: dial when needed, ask, and read the answer to its
    /// end. One future, so the caller's timeout covers the handshake and the
    /// body together rather than each on its own.
    async fn connect_and_ask(
        &self,
        hop: &Hop,
        method: &str,
        headers: &[(String, String)],
        body: &[u8],
    ) -> Result<Option<(Sender, HopResponse)>, FetchError> {
        let Some(sender) = self.connect(hop).await? else {
            return Ok(None);
        };
        let response = self
            .exchange(sender.clone(), &hop.uri, method, headers, body)
            .await?;
        Ok(Some((sender, response)))
    }

    /// Send one request over an open connection and read its answer.
    async fn exchange(
        &self,
        mut sender: Sender,
        uri: &str,
        method: &str,
        headers: &[(String, String)],
        body: &[u8],
    ) -> Result<HopResponse, FetchError> {
        let request = build_request(uri, method, headers, body)?;
        let (mut response, mut send) = sender
            .send_request(request, body.is_empty())
            .map_err(transport)?;
        self.refuse_pushes(response.push_promises());
        if !body.is_empty() {
            send.send_data(bytes::Bytes::copy_from_slice(body), true)
                .map_err(transport)?;
        }

        let response = response.await.map_err(transport)?;
        let (status, headers) = head_parts(&response);
        let mut recv = response.into_body();
        let mut out = Vec::new();
        while let Some(chunk) = recv.data().await {
            let chunk = chunk.map_err(transport)?;
            // Flow control only moves when the reader says it has the bytes.
            let _ = recv.flow_control().release_capacity(chunk.len());
            out.extend_from_slice(&chunk);
        }
        Ok(HopResponse {
            status,
            headers,
            body: out,
        })
    }

    /// Send a `GET` and stop at the response head, leaving the body open.
    fn stream_hop(
        &self,
        mut sender: Sender,
        uri: &str,
        headers: &[(String, String)],
        timeout: Option<Duration>,
    ) -> Result<(Sender, http::Response<h2::RecvStream>), FetchError> {
        let request = build_request(uri, "GET", headers, &[])?;
        let (mut response, send) = sender.send_request(request, true).map_err(transport)?;
        // A `GET` has no body: the send half ended with the head.
        drop(send);
        self.refuse_pushes(response.push_promises());
        let head = self
            .drive(response, timeout)
            .and_then(|head| head.map_err(transport))?;
        Ok((sender, head))
    }

    /// Keep the connection for later requests and hand its live body out.
    fn hand_over(
        &self,
        authority: &str,
        sender: Sender,
        head: http::Response<h2::RecvStream>,
    ) -> HopStream {
        self.keep(authority, sender);
        let (status, headers) = head_parts(&head);
        HopStream {
            status,
            headers,
            reader: live_body(Arc::clone(&self.runtime), head.into_body()),
        }
    }

    /// Take every push promise off one request and refuse its stream, always
    /// with the same code: dropping the promised stream sends
    /// `RST_STREAM(CANCEL)` (RFC 9113 section 8.1).
    ///
    /// The promise is taken either way: a promised stream nobody reads holds
    /// flow-control credit, and a server that pushed a large body would slow
    /// the request the page did make. The stream of promises ends with the
    /// request's own response, so this task lives as long as that request.
    fn refuse_pushes(&self, mut promises: h2::client::PushPromises) {
        let spawned = self.runtime.spawn(async move {
            while let Some(promise) = promises.push_promise().await {
                let Ok(promise) = promise else {
                    break;
                };
                let (request, body) = promise.into_parts();
                tracing::debug!(uri = %request.uri(), "http/2: refused a push promise");
                // Nothing reads a pushed body. Dropping the last reference to
                // the promised stream is what resets it, with `CANCEL`.
                drop(body);
            }
        });
        // The task answers no caller, so nothing awaits it; a runtime that is
        // already shutting down is not an error to report.
        drop(spawned);
    }

    /// Run one future on the client's runtime, under `timeout` when the caller
    /// named one. A timeout is the same answer the HTTP/1.1 path gives.
    fn drive<F>(&self, future: F, timeout: Option<Duration>) -> Result<F::Output, FetchError>
    where
        F: Future,
    {
        match timeout {
            Some(limit) => self
                .runtime
                .block_on(async { tokio::time::timeout(limit, future).await })
                .map_err(|_| FetchError::Timeout),
            None => Ok(self.runtime.block_on(future)),
        }
    }

    /// Whether this authority already answered `http/1.1` to the ALPN offer.
    fn is_plain(&self, authority: &str) -> bool {
        self.plain
            .lock()
            .map(|seen| seen.contains(authority))
            .unwrap_or(false)
    }

    fn note_plain(&self, authority: &str) {
        if let Ok(mut seen) = self.plain.lock() {
            seen.insert(authority.to_string());
        }
    }

    /// Take an authority's kept connection, if it has one.
    fn pooled(&self, authority: &str) -> Option<Sender> {
        self.pool
            .lock()
            .ok()
            .and_then(|pool| pool.get(authority).cloned())
    }

    fn keep(&self, authority: &str, sender: Sender) {
        if let Ok(mut pool) = self.pool.lock() {
            pool.insert(authority.to_string(), sender);
        }
    }

    fn forget(&self, authority: &str) {
        if let Ok(mut pool) = self.pool.lock() {
            pool.remove(authority);
        }
    }
}

impl Default for Http2Client {
    fn default() -> Self {
        Self::new()
    }
}

/// Handshake with `h2` first in the ALPN list and start driving the connection.
///
/// `Ok(None)` is an ALPN result that is not `h2`: the connection is dropped
/// unread, because HTTP/1.1 needs the socket from its start.
async fn connect_h2(
    config: Arc<rustls::ClientConfig>,
    hop: &Hop,
    address: Option<std::net::SocketAddr>,
) -> Result<Option<Sender>, FetchError> {
    // The TLS name is the hop's host in both cases: a resolved address decides
    // where the socket goes, never what the certificate must name.
    let tcp = match address {
        Some(address) => tokio::net::TcpStream::connect(address)
            .await
            .map_err(|e| FetchError::Transport(format!("connect {address}: {e}")))?,
        None => tokio::net::TcpStream::connect((hop.host.as_str(), hop.port))
            .await
            .map_err(|e| FetchError::Transport(format!("connect {}: {e}", hop.authority)))?,
    };
    let _ = tcp.set_nodelay(true);
    let server_name = rustls::pki_types::ServerName::try_from(hop.host.clone())
        .map_err(|_| FetchError::BadUrl(format!("{} is not a server name", hop.host)))?;
    let tls = tokio_rustls::TlsConnector::from(config)
        .connect(server_name, tcp)
        .await
        .map_err(|e| FetchError::Transport(format!("tls: {e}")))?;
    if tls.get_ref().1.alpn_protocol() != Some(b"h2".as_ref()) {
        return Ok(None);
    }

    let (sender, connection) = h2::client::handshake(tls).await.map_err(transport)?;
    // The connection future drives framing for both directions; it ends when
    // the socket closes or the peer sends GOAWAY. It runs on the client's
    // worker thread, which is why the client keeps the runtime alive.
    tokio::spawn(async move {
        let _ = connection.await;
    });
    Ok(Some(sender))
}
