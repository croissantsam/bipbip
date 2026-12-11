# 0064 — `Alt-Svc` is how a page gets HTTP/3

Status: accepted (2026-12-11). Built.

## Context

HTTP/3 is a transport in the default build (ADR 0062's neighbour, the feature
list in `swiftforge-net/Cargo.toml`), and it has tests. Nothing used it: a
request tried QUIC only when its caller called `preferring_http3`, and no caller
in the engine did. A transport no request takes is dead weight, and the matrix
said so.

A browser picks HTTP/3 the way the protocol says: an HTTPS response carries
`Alt-Svc: h3=":443"`, the browser remembers it for that authority, and the next
request to that authority asks over QUIC first.

## Decision

### D1. The fetcher remembers what an HTTPS answer announced

`UreqFetcher` keeps a store of authorities (`host:port`, lowercased, default
port filled in) that announced `h3`, with the announcement's expiry. It is an
`Arc<Mutex<…>>` shared by clones, like the HSTS store: one transport is the
browser's session, so a discovery made for one page holds for the next request
in the same load.

- Only an **HTTPS** answer can announce it. A plain `http` answer that names
  `h3` is ignored: anyone on the path could have written it.
- `h3` is the only protocol understood. `h2` in `Alt-Svc` changes nothing,
  because HTTP/2 is already chosen by ALPN.
- `ma=` sets the lifetime (default 86 400 s). `ma=0` means "stop using it" and
  removes the entry.

### D2. An announced authority tries QUIC first, then falls back

The hop loop asks `alt_svc_h3(url)` before choosing a transport. A request whose
authority announced `h3` takes the HTTP/3 path even without `preferring_http3`,
as long as it has no body and no proxy is set. A QUIC attempt that fails (a
blocked UDP path, a network that drops it) falls back to HTTP/2 and then
HTTP/1.1, exactly as an explicit `preferring_http3` does: the page still loads.

### D3. A different port is skipped, not guessed

`Alt-Svc` may name another port (`h3="alt.example:8443"`). Carrying that
correctly means a connection whose TLS name and `:authority` are the origin's
while its address is different, which this transport does not build yet. Such an
announcement is ignored. The engine therefore takes QUIC only when the announced
authority is the origin's own.

## Consequences

- A site that advertises `h3` is fetched over QUIC from its second request on,
  and its later resources too: the same fetcher serves the document and its
  subresources.
- A network that blocks UDP costs one failed QUIC attempt per announced
  authority, then falls back. The announcement is not trusted again for the
  lifetime the site named.
- The store lives in the fetcher. The shell builds one per load, so a new
  navigation starts with no announcement and re-learns it from the first answer.
  That is the same shape as HSTS, and for the same reason.
- Not done: `Alt-Svc: clear`, a different port, `HTTPS`/`SVCB` records,
  `0-RTT`, and QUIC connection pooling.

## Tests

- `swiftforge-net/tests/http3_altsvc.rs::an_alt_svc_answer_makes_the_next_request_use_http_3`
  — one loopback authority on one port: TCP answers the first request over
  HTTP/2 with `Alt-Svc: h3=":port"; ma=3600` and the body `over http/2`; UDP
  answers the second request over QUIC and reports that it received `/page`.
  The second fetch returns `over http/3`, so the bytes say which transport
  carried it. Without the announcement the second fetch would use the pooled
  HTTP/2 connection.

## Files

| File | Change |
| --- | --- |
| `rust/crates/swiftforge-net/src/fetcher_ureq.rs` | the `alt_svc` store, `note_alt_svc`, `alt_svc_h3`, `authority_of`, `split_authority`; the hop loop consults it |
| `rust/crates/swiftforge-net/tests/http3_altsvc.rs` | new: the test above |
