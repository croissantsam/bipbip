//! DNS over HTTPS, in front of every transport.
//!
//! The engine used to resolve every name with the platform lookup. This module
//! answers the same question over HTTPS: the name goes to a DoH endpoint as a
//! DNS message (`application/dns-message`), the answer comes back as one, and
//! the addresses it names are the ones the transports dial.
//!
//! It plugs into ureq as a [`Resolver`], so the HTTP/1.1 path resolves through
//! it without changing the URL it sends: the socket goes to the address, and
//! the `Host` header and the TLS name stay the origin's. `Http2Client` and
//! `Http3Client` take the same [`DohResolver`] and dial its address, which is
//! what makes the resolution apply to every hop of a chain.
//!
//! Two limits are deliberate:
//!
//! - **One bootstrap lookup.** The endpoint's own name is resolved once with
//!   the platform lookup in [`DohResolver::new`], because a DoH endpoint
//!   cannot resolve itself. An endpoint given as an IP address needs no lookup
//!   at all, and a test or an embedder can pin one that way.
//! - **No TTL.** An address is cached for the life of the fetcher. A browser
//!   honours the record's TTL; this keeps a navigation from asking the same
//!   question once per image, and a new navigation gets a new fetcher.

use std::collections::HashMap;
use std::fmt;
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ureq::unversioned::resolver::{ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::NextTimeout;

use crate::fetcher::FetchError;

/// How long one DNS question may take. A lookup is a step inside a request
/// that already has a budget; it must not be allowed to spend it all.
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);

/// `A`: an IPv4 address.
const TYPE_A: u16 = 1;
/// `AAAA`: an IPv6 address.
const TYPE_AAAA: u16 = 28;
/// `IN`: the Internet class.
const CLASS_IN: u16 = 1;

/// A resolver that asks a DoH endpoint. Cheap to clone: every clone shares the
/// endpoint agent and the cache.
#[derive(Clone)]
pub struct DohResolver {
    inner: Arc<Inner>,
}

struct Inner {
    endpoint: String,
    /// The agent that carries the questions. It keeps the platform resolver:
    /// this one would ask itself.
    agent: ureq::Agent,
    cache: Mutex<HashMap<String, Vec<IpAddr>>>,
    next_id: AtomicU16,
}

impl DohResolver {
    /// Ask `endpoint` (for example `https://dns.example/dns-query`).
    ///
    /// The endpoint's own name is resolved once, with the platform lookup.
    /// Give the endpoint as an IP address to avoid even that lookup.
    pub fn new(endpoint: &str) -> Result<Self, FetchError> {
        Self::build(endpoint, None)
    }

    /// The same, also trusting `der` for the connection to the endpoint.
    ///
    /// Trust is *replaced*, not added: this is for a resolver the caller owns
    /// (a private DoH server, or a loopback test) whose certificate is the one
    /// the caller meant. The default path trusts the platform roots.
    pub fn with_extra_root(endpoint: &str, der: Vec<u8>) -> Result<Self, FetchError> {
        Self::build(endpoint, Some(der))
    }

    fn build(endpoint: &str, extra_root: Option<Vec<u8>>) -> Result<Self, FetchError> {
        let parsed = url::Url::parse(endpoint)
            .map_err(|e| FetchError::BadUrl(format!("DoH endpoint {endpoint}: {e}")))?;
        // A DoH question carries no secrecy of its own: it is the TLS the
        // endpoint promises that keeps the name away from the wire. A plain
        // `http` endpoint would be a DNS query anyone can read.
        if parsed.scheme() != "https" {
            return Err(FetchError::Transport(format!(
                "a DoH endpoint must be https://, not {}",
                parsed.scheme()
            )));
        }
        let host = parsed
            .host_str()
            .ok_or_else(|| FetchError::BadUrl(format!("DoH endpoint {endpoint} has no host")))?
            .to_string();
        let port = parsed.port_or_known_default().unwrap_or(443);
        // Bootstrap: an IP needs no lookup, a name is looked up once here.
        if host.parse::<IpAddr>().is_err() {
            (host.as_str(), port)
                .to_socket_addrs()
                .map_err(|e| FetchError::Transport(format!("bootstrap {host}: {e}")))?;
        }

        let mut tls = ureq::tls::TlsConfig::builder();
        if let Some(der) = extra_root {
            let certificate = ureq::tls::Certificate::from_der(&der).to_owned();
            tls = tls.root_certs(ureq::tls::RootCerts::Specific(Arc::new(vec![certificate])));
        }
        let config = ureq::Agent::config_builder()
            // A DoH endpoint answers a status code; the message is the answer
            // only at 200, and a caller checks that itself.
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_global(Some(LOOKUP_TIMEOUT))
            .tls_config(tls.build())
            .build();

        Ok(DohResolver {
            inner: Arc::new(Inner {
                endpoint: endpoint.to_string(),
                agent: config.new_agent(),
                cache: Mutex::new(HashMap::new()),
                next_id: AtomicU16::new(1),
            }),
        })
    }

    /// The address of `host` as the DoH endpoint gives it.
    ///
    /// `A` is asked first; `AAAA` only when the name has no IPv4 address. The
    /// answer is cached for the life of the resolver.
    pub fn lookup(&self, host: &str, port: u16) -> Result<Vec<SocketAddr>, FetchError> {
        if let Ok(ip) = host.parse::<IpAddr>() {
            return Ok(vec![SocketAddr::new(ip, port)]);
        }
        if let Some(cached) = self
            .inner
            .cache
            .lock()
            .ok()
            .and_then(|cache| cache.get(host).cloned())
        {
            return Ok(cached
                .into_iter()
                .map(|ip| SocketAddr::new(ip, port))
                .collect());
        }
        let mut ips = self.query(host, TYPE_A)?;
        if ips.is_empty() {
            ips = self.query(host, TYPE_AAAA)?;
        }
        if ips.is_empty() {
            return Err(FetchError::Transport(format!(
                "DoH: {host} has no address"
            )));
        }
        if let Ok(mut cache) = self.inner.cache.lock() {
            cache.insert(host.to_string(), ips.clone());
        }
        Ok(ips
            .into_iter()
            .map(|ip| SocketAddr::new(ip, port))
            .collect())
    }

    /// Ask one `qtype` question for `host`, and read the addresses back.
    fn query(&self, host: &str, qtype: u16) -> Result<Vec<IpAddr>, FetchError> {
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let question = encode_question(id, host, qtype)?;
        let response = self
            .inner
            .agent
            .post(&self.inner.endpoint)
            .header("content-type", "application/dns-message")
            .header("accept", "application/dns-message")
            .send(question.as_slice())
            .map_err(|e| FetchError::Transport(format!("DoH {}: {e}", self.inner.endpoint)))?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(FetchError::Transport(format!(
                "DoH {} answered {status}",
                self.inner.endpoint
            )));
        }
        let mut message = Vec::new();
        response
            .into_body()
            .into_reader()
            .read_to_end(&mut message)
            .map_err(|e| FetchError::Transport(format!("DoH body: {e}")))?;
        parse_answers(&message, id, qtype)
    }
}

impl fmt::Debug for DohResolver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DohResolver")
            .field("endpoint", &self.inner.endpoint)
            .finish()
    }
}

impl Resolver for DohResolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        _config: &ureq::config::Config,
        _timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let host = uri.host().ok_or(ureq::Error::HostNotFound)?;
        let port = uri.port_u16().unwrap_or(match uri.scheme_str() {
            Some("http") => 80,
            _ => 443,
        });
        let addresses = self.lookup(host, port).map_err(|error| {
            // The resolver trait has one failure shape; the reason is not lost,
            // it is logged where a debugger can see it.
            tracing::warn!(%error, host, "DoH lookup failed");
            ureq::Error::HostNotFound
        })?;
        let mut out = self.empty();
        for address in addresses.into_iter().take(16) {
            out.push(address);
        }
        Ok(out)
    }
}

/// One DNS question: header, the name as labels, `qtype`, `IN`.
fn encode_question(id: u16, host: &str, qtype: u16) -> Result<Vec<u8>, FetchError> {
    let mut out = Vec::with_capacity(host.len() + 18);
    out.extend_from_slice(&id.to_be_bytes());
    // Recursion desired: the endpoint is a recursive resolver.
    out.extend_from_slice(&0x0100u16.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    // No answer, authority or additional records are sent.
    out.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
    for label in host.trim_end_matches('.').split('.') {
        if label.is_empty() || label.len() > 63 {
            return Err(FetchError::BadUrl(format!("{host} is not a DNS name")));
        }
        out.push(label.len() as u8);
        out.extend_from_slice(label.as_bytes());
    }
    out.push(0);
    out.extend_from_slice(&qtype.to_be_bytes());
    out.extend_from_slice(&CLASS_IN.to_be_bytes());
    Ok(out)
}

/// The addresses in a DNS answer, for the question that was asked.
///
/// Only `A` and `AAAA` records of the Internet class count. A response that
/// answers another id, that is not a response, or that reports an error code is
/// a failure, never an empty answer.
fn parse_answers(message: &[u8], id: u16, qtype: u16) -> Result<Vec<IpAddr>, FetchError> {
    if message.len() < 12 {
        return Err(FetchError::Transport("DoH: answer shorter than a header".into()));
    }
    let answered_id = u16::from_be_bytes([message[0], message[1]]);
    if answered_id != id {
        return Err(FetchError::Transport(format!(
            "DoH: answer for id {answered_id}, question was {id}"
        )));
    }
    let flags = u16::from_be_bytes([message[2], message[3]]);
    if flags & 0x8000 == 0 {
        return Err(FetchError::Transport("DoH: answer is not a response".into()));
    }
    let rcode = flags & 0x000f;
    if rcode != 0 {
        return Err(FetchError::Transport(format!(
            "DoH: the endpoint reported rcode {rcode}"
        )));
    }
    let questions = u16::from_be_bytes([message[4], message[5]]) as usize;
    let answers = u16::from_be_bytes([message[6], message[7]]) as usize;
    let mut offset = 12;
    for _ in 0..questions {
        offset = skip_name(message, offset)?;
        // qtype and qclass
        offset += 4;
    }
    let mut out = Vec::new();
    for _ in 0..answers {
        offset = skip_name(message, offset)?;
        if offset + 10 > message.len() {
            return Err(FetchError::Transport("DoH: answer record is cut".into()));
        }
        let record_type = u16::from_be_bytes([message[offset], message[offset + 1]]);
        let record_class = u16::from_be_bytes([message[offset + 2], message[offset + 3]]);
        // type, class, ttl (4 bytes)
        let length = u16::from_be_bytes([message[offset + 8], message[offset + 9]]) as usize;
        offset += 10;
        if offset + length > message.len() {
            return Err(FetchError::Transport("DoH: record data is cut".into()));
        }
        if record_class == CLASS_IN && record_type == qtype {
            match (record_type, length) {
                (TYPE_A, 4) => {
                    let octets = &message[offset..offset + 4];
                    out.push(IpAddr::V4(Ipv4Addr::new(
                        octets[0], octets[1], octets[2], octets[3],
                    )));
                }
                (TYPE_AAAA, 16) => {
                    let mut octets = [0u8; 16];
                    octets.copy_from_slice(&message[offset..offset + 16]);
                    out.push(IpAddr::V6(Ipv6Addr::from(octets)));
                }
                _ => {}
            }
        }
        offset += length;
    }
    Ok(out)
}

/// Step over a name at `offset`; a compression pointer ends it.
fn skip_name(message: &[u8], mut offset: usize) -> Result<usize, FetchError> {
    loop {
        let length = *message
            .get(offset)
            .ok_or_else(|| FetchError::Transport("DoH: name runs past the answer".into()))?
            as usize;
        if length == 0 {
            return Ok(offset + 1);
        }
        if length & 0xc0 == 0xc0 {
            return Ok(offset + 2);
        }
        offset += 1 + length;
        if offset > message.len() {
            return Err(FetchError::Transport("DoH: name runs past the answer".into()));
        }
    }
}
