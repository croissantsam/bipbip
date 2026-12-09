# Networking support matrix

The engine fetches through the `Fetcher` trait. Tests use `MockFetcher`
(offline, deterministic); production uses `UreqFetcher` (ureq 3 + rustls).

| Feature | Status | Notes |
|---|---|---|
| HTTP / HTTPS GET | ✅ | HTTP/1.1; TLS validation always on |
| Request methods + bodies (`fetch`) | ✅ | `GET`, `HEAD`, `POST`, `PUT`, `PATCH`, `DELETE`, `OPTIONS`; `text/plain` default content type unless the page sets one |
| Redirects (3xx) | ✅ | `301`/`302`/`303`/`307`/`308` followed by the engine (max 10), relative `Location` resolved; `307`/`308` keep the method and the body, `301`/`302` turn only a `POST` into a bodyless `GET`, `303` a `GET`. Other 3xx are answers, not redirects (`ureq_responses.rs::a_307_and_a_302_after_a_put_keep_the_method_and_the_body`, `…a_302_or_a_303_after_a_post_becomes_a_bodyless_get`, `…a_304_is_an_answer_not_a_broken_redirect`). The chain's hops share one 30 s deadline covering headers and body, not one each, and running out of it is a timeout rather than a transport error (`…a_slow_chain_is_cut_by_one_deadline`, `…a_body_that_never_arrives_is_a_timeout`) |
| Request/response headers | ✅ | Case-insensitive lookup; page headers filtered through a safelist + CORS opt-in |
| Content types | ✅ | Params stripped, lowercased |
| Compression | ✅ | gzip (ureq `gzip` feature); no brotli/zstd |
| Charset decoding | ⚠️ | UTF-8 (lossy); other charsets are not decoded |
| Cache-Control `max-age` | ✅ | Logical clock, in-memory only; no disk cache, no ETag/`Last-Modified` revalidation |
| Cookies | ✅ | `name=value`, `Domain`/host-only, `Path`, `Secure`, `HttpOnly`, `SameSite` (Lax default), expiry; 4096-byte pair cap, 180/domain, 3000 total, expired-first eviction. Every hop's `Set-Cookie` is stored against the URL that sent it, so a redirect that sets a session cookie is kept (`ureq_responses.rs::a_cookie_set_on_a_redirect_keeps_the_url_that_set_it`, `the_broker_stores_a_hop_cookie_for_the_host_that_sent_it`); it then travels with the rest of the chain when it is in scope, and is withheld from a hop it does not cover (`…a_cookie_set_on_a_redirect_is_sent_with_the_next_hop`, `…a_hop_cookie_stays_with_the_host_that_set_it`) |
| 4xx / 5xx responses | ✅ | A status code is an answer, not a transport failure: status, headers and body reach the engine, so a site's own error page renders (`ureq_responses.rs::an_error_page_keeps_its_body_and_its_headers`) |
| `document.cookie` view | ✅ | Never exposes `HttpOnly` cookies |
| Resource cancellation | ❌ | |
| Prioritization / parallel subresource loading | ❌ | Sequential loading |
| HTTP/2, HTTP/3, WebSockets, SSE | ❌ | |
| Downloads / uploads (`multipart`) | ❌ | Forms submit `application/x-www-form-urlencoded` (GET in URL, POST in body) |
| Range requests / streaming responses | ❌ | Whole-body fetch |
| HSTS, certificate pinning, OCSP | ❌ | |
| Proxy configuration | ❌ | |

## Subresource loading

`swiftforge_page::navigate` fetches the HTML, then:

1. `<link rel=stylesheet>` → fetched, CSS concatenated and applied (CSP
   `style-src` respected).
2. External `<script src>` (document order), then inline `<script>`; modules and
   their imports are loaded through the same fetcher (`script-src` respected).
3. `<img src>` → fetched, decoded (PNG/JPEG/GIF) or rendered as SVG via
   `resvg`/`usvg`, cached and painted; inline `data:` images supported.

Relative URLs resolve against the final document URL. Failures are collected in
`NavigationReport.failed` and surfaced as the FFI last-error (first failure).

## Security posture

Enforced today: TLS errors are never ignored; only `http`, `https` and `file`
are handled; mixed content is blocked; the browser kills a renderer that
exceeds its node, memory or CPU limit (ADR 0010); `fetch` applies CORS
(including preflight
for non-simple methods/headers), CSP `connect-src`, and the page's
`Referrer-Policy`; subresource loads honour `img-src`/`style-src`/`script-src`
and `frame-src`; `frame-ancestors` is checked for every ancestor.

Still open (ADR 0010 phase 5): the full same-origin policy, permission prompts,
CSP nonces/hashes/`'strict-dynamic'`, HSTS, and download policy. This is a research browser: do not treat it as secure for
untrusted browsing.

See `docs/security/threat-model.md` and
`docs/decisions/0010-process-isolation-and-origin-model.md`.
