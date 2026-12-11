# 0063 — Names resolve through DoH when an endpoint is set

Status: accepted (2026-12-11). Built.

## Context

ADR 0062 added a proxy and left DNS over HTTPS open, because the HTTP/1.1
client offers no resolver hook in ordinary use: it dials the name it was given.

ureq 3 does expose one, marked unstable and living under `unversioned`: the
`Resolver` trait, and `Agent::with_parts(config, connector, resolver)`. A
resolver is asked for the socket addresses of a URI; the connector then dials
those addresses and keeps the URI's name for `Host` and for TLS. That is exactly
the shape DoH needs.

The other two transports dial themselves (`Http2Client` and `Http3Client`), so
they need the same resolver passed in, or a page would resolve its document one
way and its HTTP/3 asset another.

## Decision

### D1. One resolver, in front of all three transports

`swiftforge_net::DohResolver` sends an RFC 8484 question — a DNS message in a
`POST /dns-query` with `Content-Type: application/dns-message` — reads the
answer, and hands back `SocketAddr`s. It plugs in twice:

- **HTTP/1.1**: `UreqFetcher` builds its agent with `Agent::with_parts`, so the
  resolver decides the address and ureq keeps the URL's name on the wire.
- **HTTP/2 and HTTP/3**: both clients take the same resolver and dial the
  address it answers. `connect_and_ask` no longer resolves the name; only the
  socket target changes, and the TLS `ServerName` stays the origin's.

A fetcher without a DoH endpoint keeps the platform lookup, unchanged.

### D2. The endpoint is `https://`, and its own name is bootstrapped once

A plain `http` endpoint is refused at construction: the TLS is what keeps the
name off the wire, and a DoH question has no secrecy of its own. The endpoint's
name is resolved **once** with the platform lookup, because a DoH endpoint
cannot resolve itself; an endpoint given as an IP address needs no lookup at
all. That bootstrap is the only name that reaches the platform resolver.

### D3. Trust is replaced only when the caller names a certificate

`UreqFetcher::with_doh` uses the platform roots. `with_doh_trusting_endpoint_root`
replaces them with one certificate the caller owns — a private DoH server, or a
loopback test. There is no "skip verification" switch: a certificate error on
the endpoint is an error.

### D4. No TTL, and no silent fallback

An answer is cached for the life of the fetcher. A browser honours the record's
TTL; this engine keeps a navigation from asking one question per image, and a
new navigation builds a new fetcher. A name the endpoint does not know is a
failure: falling back to the platform lookup would put that name on the wire,
which is the thing the caller asked to avoid.

`A` is asked first; `AAAA` only when the name has no IPv4 address.

### D5. The shell turns it on with two variables

`SF_DOH` names the endpoint; `SF_DOH_ROOT` names a DER certificate to trust for
it. A value that is not a usable endpoint is logged and the fetcher keeps the
platform lookup, because a typo in the environment must not leave the browser
unable to open a page.

## Consequences

- Every hop of a chain — the document, its stylesheets, a redirect, a script
  `fetch`, an image — resolves the same way, over the same endpoint.
- The resolved address decides the socket, never the name: `Host` and SNI stay
  the origin's, so a shared CDN address still serves the right site with a valid
  certificate.
- One extra round-trip per new name, then cached. A page with forty images on
  one host asks once.
- **A proxy and DoH both set** resolve the proxy's own name through DoH too.
  That is coherent, and it is not a tested combination.
- Not done: TTL, cache eviction, `HTTPS`/`SVCB` records, and an `Alt-Svc` to go
  with them.

## Tests

- `swiftforge-net/tests/doh.rs::a_name_is_resolved_by_the_doh_endpoint_and_its_address_is_used`
  — a TLS loopback endpoint receives `POST /dns-query` with
  `application/dns-message` and the question `doh-only.test`, answers
  `127.0.0.1`, and the target server on that address receives
  `GET /page` with `Host: doh-only.test:<port>`. The name exists nowhere else,
  so no platform lookup could have answered.
- `swiftforge-net/tests/doh.rs::the_endpoint_comes_from_the_environment` — the
  same path from `SF_DOH` and `SF_DOH_ROOT`.

## Files

| File | Change |
| --- | --- |
| `rust/crates/swiftforge-net/src/doh.rs` | new: `DohResolver`, DNS question and answer encoding, the ureq `Resolver` impl |
| `rust/crates/swiftforge-net/src/fetcher_ureq.rs` | `with_doh`, `with_doh_trusting_endpoint_root`, `uses_doh`; `SF_DOH`/`SF_DOH_ROOT`; a rebuild that hands the resolver to both other transports |
| `rust/crates/swiftforge-net/src/http2.rs`, `http3.rs` | dial the resolver's address, keep the TLS name |
| `rust/crates/swiftforge-net/tests/doh.rs` | new: the two tests above |
