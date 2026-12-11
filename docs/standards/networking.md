# Networking support matrix

The engine fetches through the `Fetcher` trait. Tests use `MockFetcher`
(offline, deterministic); production uses `UreqFetcher` (ureq 3 + rustls for
HTTP/1.1, `Http2Client` for a connection whose ALPN result is `h2`).

| Feature | Status | Notes |
|---|---|---|
| HTTP / HTTPS GET | ✅ | HTTP/1.1; TLS validation always on |
| Request methods + bodies (`fetch`) | ✅ | `GET`, `HEAD`, `POST`, `PUT`, `PATCH`, `DELETE`, `OPTIONS`; `text/plain` default content type unless the page sets one |
| Redirects (3xx) | ✅ | `301`/`302`/`303`/`307`/`308` followed by the engine (max 10), relative `Location` resolved; `307`/`308` keep the method and the body, `301`/`302` turn only a `POST` into a bodyless `GET`, `303` a `GET`. Other 3xx are answers, not redirects (`ureq_responses.rs::a_307_and_a_302_after_a_put_keep_the_method_and_the_body`, `…a_302_or_a_303_after_a_post_becomes_a_bodyless_get`, `…a_304_is_an_answer_not_a_broken_redirect`). The chain's hops share one 30 s deadline covering headers and body, not one each, and running out of it is a timeout rather than a transport error (`…a_slow_chain_is_cut_by_one_deadline`, `…a_body_that_never_arrives_is_a_timeout`) |
| Request/response headers | ✅ | Case-insensitive lookup; page headers filtered through a safelist + CORS opt-in |
| Content types | ✅ | Params stripped, lowercased |
| Compression | ✅ | gzip and brotli (ureq `gzip`/`brotli` features; `compression.rs::a_brotli_body_is_decoded`); no zstd |
| Charset decoding | ✅ | UTF-8, `windows-1252`, `iso-8859-1` (decoded as windows-1252, as the WHATWG encoding standard says), `us-ascii`, and UTF-16 with a byte-order mark. A byte-order mark wins over the label; an unknown label falls back to lossy UTF-8 (`charset.rs::a_windows_1252_document_decodes_to_accented_text`, `charset.rs::a_document_labelled_iso_8859_1_reads_its_high_bytes`) |
| Cache-Control `max-age` | ✅ | Logical clock, in-memory freshness. A stale entry is revalidated from the disk cache with `If-None-Match`/`If-Modified-Since`, and a `304` answers with the stored body (`cache_revalidation.rs::a_304_answers_with_the_stored_body`); `no-store` is honoured (`a_response_that_forbids_storage_is_not_written`) |
| Disk cache | ✅ | One directory per origin under `SF_CACHE_DIR` (or the user's cache directory), bounded in size, oldest entries evicted first, URL inside an entry checked on read (`disk_cache.rs::a_disk_entry_answers_a_request_after_a_restart`, `the_cache_drops_the_oldest_entries_to_stay_under_its_limit`). An entry never answers another origin (`a_cached_entry_is_never_served_to_another_origin`, `a_file_copied_into_the_wrong_origin_directory_is_still_not_an_answer`) |
| Page load path uses the cache | ✅ | `swiftforge_page::navigate` puts the document, stylesheets, scripts, modules and images behind `loaders::Loads` (a `RevalidatingFetcher` plus a freshness check), so a `max-age` entry answers a second navigation without a request (`page/disk_cache.rs::a_second_navigation_reads_the_image_from_the_disk_cache`, `a_second_navigation_fetches_a_script_from_the_disk_cache`) and an entry with only a validator is revalidated (`a_304_answers_the_second_navigation_with_the_stored_body`). Off unless `SF_CACHE_DIR` is set (`a_page_with_no_cache_configured_touches_no_disk`); a host or a test can pass a cache with `navigate_with_cache` |
| Cookies | ✅ | `name=value`, `Domain`/host-only, `Path`, `Secure`, `HttpOnly`, `SameSite` (Lax default), expiry; 4096-byte pair cap, 180/domain, 3000 total, expired-first eviction. Every hop's `Set-Cookie` is stored against the URL that sent it, so a redirect that sets a session cookie is kept (`ureq_responses.rs::a_cookie_set_on_a_redirect_keeps_the_url_that_set_it`, `the_broker_stores_a_hop_cookie_for_the_host_that_sent_it`); it then travels with the rest of the chain when it is in scope, and is withheld from a hop it does not cover (`…a_cookie_set_on_a_redirect_is_sent_with_the_next_hop`, `…a_hop_cookie_stays_with_the_host_that_set_it`) |
| 4xx / 5xx responses | ✅ | A status code is an answer, not a transport failure: status, headers and body reach the engine, so a site's own error page renders (`ureq_responses.rs::an_error_page_keeps_its_body_and_its_headers`) |
| `document.cookie` view | ✅ | Never exposes `HttpOnly` cookies |
| Resource cancellation | ⚠️ | The broker's `LoadGroup` cancels what has not started and reports it apart from a failure (`subresources.rs::a_navigation_cancels_the_pending_loads`, `a_failing_request_is_reported_apart_from_a_cancelled_one`). A request already on the wire finishes; its answer is dropped. The in-process navigation cancels its images' group when the page is replaced (`swiftforge-page/tests/subresources.rs::a_navigation_cancels_the_pending_loads`, `a_group_cancelled_before_the_images_load_issues_no_request`); a document fetch already inside the transport still cannot be stopped. The load itself is now a stage machine with a stop flag: setting it stops the load between stages, after the document, between stylesheets, and before the render, and issues no further request (`swiftforge-page/tests/load_cancel.rs::a_stop_lands_between_the_document_and_its_stylesheets`, `a_load_whose_flag_is_already_set_fetches_nothing`). The ABI steps a load too: `sf_page_begin_load` returns an id at once (never 0), `sf_page_pump_load(budget)` does one stage, and `sf_page_cancel_load` stops the load it names, after which the pump answers `SF_ERR_CANCELLED` (8) and the old page keeps its pixels and its address (`swiftforge-ffi/tests/load_steps.rs::a_stepped_load_fetches_the_document_and_commits_it`, `a_stopped_load_answers_cancelled_and_keeps_the_old_page`, `an_id_that_is_not_the_current_load_is_refused`). A load in a renderer process is stepped too, and **that part is not verified yet**: the renderer's `Stop` arm lets its document go, `SessionState::Cancelled` stops the browser from waiting, a frame the stopped document had already sent is dropped, a load no longer blanks the tab while it runs, and the address moves only at commit (ADR 0054 step 3, written; its tests are `swiftforge-renderer/tests/remote_steps.rs` and `process.rs::a_stop_keeps_the_pixels_and_the_address_the_tab_had`, and they have not run because the workspace does not compile outside this work). The shell has no stop button yet and there are no prefix frames (ADR 0054, steps 4 and 5) |
| Prioritization / parallel subresource loading | ⚠️ | `ResourceScheduler` runs four requests at once with a per-host ceiling, styles and scripts before images (`subresources.rs::four_images_are_in_flight_at_once`, `a_stylesheet_is_dispatched_before_an_image`). The in-process navigation dispatches the document's **images** through it (`swiftforge-page/tests/subresources.rs::four_images_are_in_flight_at_once`). Stylesheets, scripts, modules and a script `fetch` still load one at a time in document order, and the brokered Release path sends one blocking request at a time (ADR 0056, proposed) |
| Server-sent events (SSE) | ✅ | `UreqFetcher::open` hands back a live body and `EventStream` reads the `text/event-stream` framing (`sse.rs::an_event_stream_delivers_three_events_in_order`) |
| HTTP/2 (ALPN) | ✅ | A second transport, because ureq 3 speaks HTTP/1.1 only: the handshake offers `h2` then `http/1.1`, and a server that picks `h2` is answered by the `h2` client (`http2.rs::an_https_request_negotiates_http_2_by_alpn` — a loopback server that offers only `h2` answers 200 with its body and records that it received `GET /page` as HTTP/2). One hop per request: redirects, cookies, the chain deadline and the error rules stay in `UreqFetcher`, which asks the HTTP/2 client for that hop's bytes. The ALPN result is remembered per authority, so an HTTP/1.1-only site is probed once and not once per request. The connection is kept too: a second request to the same authority reuses the open connection instead of dialling again (`http2.rs::two_requests_to_one_authority_share_a_connection` — a loopback server that offers only `h2` answers both requests on the one connection it accepted), which is what HTTP/2 exists for. A kept connection the server has closed is dropped and the request retried once **only** for `GET`/`HEAD`/`OPTIONS`; a `POST` reports the failure rather than risk a second write. The pool needs its connection driven between requests, so the client owns one worker thread (`swiftforge-http2`). TLS trust and validation are the HTTP/1.1 path's (platform webpki roots, plus any root the caller added). Limits: no server push, no `h2` for a streaming body (`open`, SSE and downloads stay HTTP/1.1), one kept connection per authority with no idle close, and a server that picks `h2` and then fails is reported as a transport error rather than silently retried over HTTP/1.1 |
| HTTP/3 (QUIC) | ✅ (feature `http3`) | A third transport, off by default because it needs a UDP path: `Http3Client` offers `h3` alone in the handshake, and a request opts in with `FetchRequest::preferring_http3` (`http3.rs::a_request_over_http_3_is_answered_on_quic` — a loopback QUIC server answers one request and records that it arrived as HTTP/3 frames; `a_request_that_asks_for_http_3_goes_over_quic` — the same through the fetcher). A server that does not agree to `h3` falls back to HTTP/2 or HTTP/1.1; a request that did not opt in never opens a QUIC connection. Limits: one request per connection with the body read whole, so no pooling, no 0-RTT, no server push, no streaming body, and no body is sent over QUIC at all |
| WebSockets | ✅ (transport) | RFC 6455 over `ws://` and `wss://` (`websocket` feature, on by default): the client sends a random key and checks the server's `Sec-WebSocket-Accept`, sends the caller's `Origin` and offered subprotocols, masks every frame, joins fragments, answers a ping and sends a close code (`websocket.rs::a_sent_message_comes_back_through_the_socket` — a loopback server reads the masked text frame, echoes it, and the client gets `Message::Text` back; `a_ping_is_answered_with_a_pong`, `a_fragmented_message_is_joined`, `a_pong_between_fragments_keeps_the_message` (the fragment state outlives the `recv` that a pong interrupts), `an_empty_close_is_answered_with_an_empty_close` (1005 is reported but never written), `a_close_code_with_no_wire_value_is_refused` (1004, 1005, 1006, 1015, 0 and 5000 are refused; 1000 is sent), `a_close_code_that_no_server_may_send_is_answered_with_1002`, `a_handshake_with_the_wrong_accept_key_is_refused`, `an_answer_that_is_not_101_is_refused`, `a_secure_socket_handshakes_over_tls` — `wss://` against a loopback TLS server). TLS is the HTTP/2 path's roots, also used by `wss://`. A page opens one with `new WebSocket` (`swiftforge-webapi/tests/websocket.rs::a_sent_message_comes_back_through_the_socket` — a page's own `message` listener receives the echo of what it sent; `a_url_that_is_not_a_socket_throws_a_syntax_error`), the handshake carries the document's `Origin`, `connect-src` and mixed content are checked before the socket opens, and a thread of the socket's own dials, handshakes and queues what arrives for the page's event-loop pump, so the constructor returns while the server is still answering (`a_blocked_handshake_does_not_block_the_page`). Limits: `send()` carries text only (no `Blob`/`ArrayBuffer`), a binary frame arrives as a string, and there is no `permessage-deflate`, no proxy and no automatic reconnect |
| Downloads | ✅ | Streamed to disk with progress, through `UreqFetcher::download` (`download.rs::a_download_writes_its_bytes_and_reports_progress`) |
| Uploads (`multipart`) | ❌ | Forms submit `application/x-www-form-urlencoded` (GET in URL, POST in body) |
| Range requests / streaming responses | ✅ | The `Range` header travels and a `206` reaches the caller with its `Content-Range` (`range.rs::a_range_request_answers_only_the_asked_bytes`); a live body is read through `UreqFetcher::open` |
| HSTS | ✅ | `Strict-Transport-Security` remembered per host, `includeSubDomains`, `max-age` expiry; a header read over plain `http` is ignored (`hsts.rs::a_plain_http_url_is_upgraded_after_the_header`, `a_subdomain_is_upgraded_too`, `an_http_response_cannot_pin_a_host`, `a_pin_expires_and_max_age_zero_forgets_it`). The store lives in `UreqFetcher`, which is what every load path builds, so a plain URL to a pinned host is upgraded before any hop leaves — the document, a redirect, a subresource, `fetch`, a stream and a download (`hsts_load_path.rs::a_plain_http_url_is_upgraded_on_the_load_path_after_the_header`, against a TLS-only loopback server). Clones of the transport share the store, so a pin holds for the whole of one load — its redirects, its subresources, its `fetch` calls. The shell builds a transport per load and the store is in memory, so a new navigation and a restart start with none |
| Certificate pinning, OCSP, client certificates | ❌ | |
| Proxy configuration, DNS over HTTPS | ❌ | |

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

Every one of those loads — the document included — goes through
`swiftforge_page::loaders::Loads`: a fresh disk entry (`Cache-Control: max-age`)
answers with no request, a stale one with an `ETag`/`Last-Modified` is
revalidated, and a `304` is answered from the stored body. The cache is off
unless `SF_CACHE_DIR` names a directory; `navigate_with_cache` takes one
explicitly. Page script's own `fetch` and the navigation's subresources share
one broker, so no cached answer reaches a path that skipped the identity checks.

The loads are still sequential: `ResourceScheduler` needs a `Sync` dispatch
closure and the page's fetcher chain is `Rc`/`RefCell`, so parallel subresource
loading has to run in the browser process (ADR 0010) or wait for an `Arc`/`Mutex`
broker.

## Security posture

Enforced today: TLS errors are never ignored; only `http`, `https` and `file`
are handled; mixed content is blocked; the browser kills a renderer that
exceeds its node, memory or CPU limit (ADR 0010); `fetch` applies CORS
(including preflight
for non-simple methods/headers), CSP `connect-src`, and the page's
`Referrer-Policy`; subresource loads honour `img-src`/`style-src`/`script-src`
and `frame-src`; `frame-ancestors` is checked for every ancestor.

Still open (ADR 0010 phase 5): the full same-origin policy, permission prompts,
CSP nonces/hashes/`'strict-dynamic'`, certificate pinning and OCSP, client
certificates, proxy configuration, DNS over HTTPS, and download policy. This is
a research browser: do not treat it as secure for untrusted browsing.

See `docs/security/threat-model.md` and
`docs/decisions/0010-process-isolation-and-origin-model.md`.
