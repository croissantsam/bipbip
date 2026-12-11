# 0062 — The transport carries a proxy, and DoH waits for a resolver

Status: accepted (2026-12-11). Proxy built. DNS over HTTPS was deferred here
and is built in ADR 0063.

## Context

`swiftforge-net` fetches through `UreqFetcher` (ureq 3 + rustls) for HTTP/1.1,
`Http2Client` for an `h2` connection, and `Http3Client` for QUIC. The engine had
no proxy setting and no DNS over HTTPS: `docs/standards/networking.md` said ❌ for
both, and a browser that cannot follow the network it is behind is not a browser
a user can adopt.

Two facts shape the decision:

- ureq reads `ALL_PROXY`, `HTTPS_PROXY`, `HTTP_PROXY` and `NO_PROXY` when it
  builds a default configuration, and it can tunnel with `CONNECT` or forward a
  plain `http` request in absolute form. The HTTP/1.1 path therefore already
  spoke proxy; nothing in the engine set one on purpose, and nothing said so.
- The HTTP/2 and HTTP/3 transports open their own connection to the origin. A
  proxy configured only on the ureq agent would leave every `h2` and `h3` hop
  outside the proxy — the request still worked, which is what makes that shape
  dangerous.

## Decision

### D1. The proxy is the transport's, and every hop uses it

- `UreqFetcher` reads the standard variables, and `UreqFetcher::with_proxy`
  sets one explicitly for a host, a test or an embedder that owns the choice.
  The explicit call does not depend on process-wide environment state.
- **A proxied fetcher keeps every hop on HTTP/1.1.** It checks the configuration
  once (`proxied`) and skips the `h2` and `h3` paths for every hop. HTTP/1.1 is
  the one form every proxy carries, and a hop the proxy never saw must not
  happen at all — not even to be faster.
- An invalid proxy URL is an error from `with_proxy`, never a silent direct
  connection.
- Redirects, cookies, the chain deadline and the error rules are unchanged:
  the proxy sits under the hop loop, not next to it.

### D2. DoH left this ADR

This ADR first recorded DNS over HTTPS as deferred, because the client seemed
to offer no resolver hook. It does: `ureq::unversioned::resolver::Resolver`,
with `Agent::with_parts`. ADR 0063 deals with DoH: one resolver in front of all
three transports, its own bootstrap rule, and its tests.

## Consequences

- A browser behind a proxy now works, and no request escapes it through the
  HTTP/2 or HTTP/3 transport.
- `NO_PROXY` is honoured for the hosts it names, because ureq applies it to the
  proxy it read from the environment. A proxy set with `with_proxy` has no
  `NO_PROXY` list: the caller that names a proxy names it for every host.
- A proxied load is HTTP/1.1, so it loses HTTP/2 multiplexing. That is the
  proxy's cost, not a regression: the direct path keeps both transports.
- The WebSocket transport dials its own connection and does not use the proxy.
  It is named in the matrix as a limit.

## Tests

- `swiftforge-net/tests/proxy.rs::a_request_goes_through_the_configured_proxy`
  — a loopback proxy receives `CONNECT a.invalid:80`, agrees, and then reads
  `GET /page` inside the tunnel. The target host never resolves, so the answer
  proves the proxy was used and no local lookup happened.
- `swiftforge-net/tests/proxy.rs::a_proxy_url_that_is_not_a_proxy_is_refused`.

## Files

| File | Change |
| --- | --- |
| `rust/crates/swiftforge-net/src/fetcher_ureq.rs` | `agent_for`, `with_proxy`, `uses_proxy`; `proxied` skips the `h2`/`h3` paths |
| `rust/crates/swiftforge-net/tests/proxy.rs` | new: the two tests above |
| `docs/standards/networking.md` | the Proxy row, and DoH named as open |
