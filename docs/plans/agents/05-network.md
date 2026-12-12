# Stream 05 — full network stack (plan step 13)

Mission: fetch like a modern browser — parallel, HTTP/2, cached on disk, with
real charset and compression support, downloads and streaming.

Own: `rust/crates/swiftforge-net/**`, `rust/crates/swiftforge-browser/**`, new
tests under `rust/crates/swiftforge-net/tests/`, `docs/standards/networking.md`.

Do not touch: `swiftforge-page` (the pipeline), `swiftforge-webapi`, the FFI,
the shell.

## Status on 2026-12-10 — done

| Item | Test |
|---|---|
| Charsets and brotli | `tests/charset.rs::a_windows_1252_document_decodes_to_accented_text`, `compression.rs::a_brotli_body_is_decoded` |
| Disk cache, bounded, per origin, `ETag`/`Last-Modified`, `304` | `tests/disk_cache.rs::a_disk_entry_answers_a_request_after_a_restart`, `cache_revalidation.rs::a_304_answers_with_the_stored_body`, `a_cached_entry_is_never_served_to_another_origin` |
| HTTP/2 over ALPN, the choice remembered per authority | `tests/http2.rs::an_https_request_negotiates_http_2_by_alpn` |
| One kept connection per authority; a second request reuses it, and only `GET`/`HEAD`/`OPTIONS` are retried on a fresh connection | `http2.rs::two_requests_to_one_authority_share_a_connection` |
| Downloads, range, SSE, HSTS | `tests/download.rs::a_download_writes_its_bytes_and_reports_progress`, `range.rs::a_range_request_answers_only_the_asked_bytes`, `sse.rs::an_event_stream_delivers_three_events_in_order`, `hsts.rs::a_plain_http_url_is_upgraded_after_the_header` |
| `swiftforge-browser/src/lib.rs` split (2238 → 962 + six modules) | `cargo test -p swiftforge-browser` unchanged and green |
| HTTP/3 over QUIC, in the default build (`http3`) | `tests/http3.rs::a_request_over_http_3_is_answered_on_quic`, `a_request_that_asks_for_http_3_goes_over_quic` |
| A proxy from the environment or `with_proxy`; every hop stays on HTTP/1.1 when proxied | `tests/proxy.rs::a_request_goes_through_the_configured_proxy`, `a_proxy_url_that_is_not_a_proxy_is_refused` |
| DNS over HTTPS in front of HTTP/1.1, HTTP/2 and HTTP/3, with `SF_DOH`/`SF_DOH_ROOT` | `tests/doh.rs::a_name_is_resolved_by_the_doh_endpoint_and_its_address_is_used`, `the_endpoint_comes_from_the_environment` |
| A slow resource answered off the browser's pump loop (ADR 0056 step 3) | `swiftforge-renderer/tests/parallel_resources.rs::a_slow_subresource_does_not_hold_the_pump` |
| `Alt-Svc: h3` makes the next request to that authority try QUIC (ADR 0064) | `tests/http3_altsvc.rs::an_alt_svc_answer_makes_the_next_request_use_http_3` |
| A document's module scripts go out as one batch, then run in document order (ADR 0056 D4) | `swiftforge-page/tests/modules.rs::the_documents_module_scripts_go_out_together` |
| A module's own imports are fetched one level at a time (ADR 0056 D4) | `swiftforge-page/tests/modules.rs::a_modules_imports_are_fetched_together` |
| A renderer sends one import level before it reads any answer (ADR 0056 D4) | `swiftforge-renderer/tests/process_scripts.rs::module_imports_load_at_the_same_time` |
| A script does not wait for an `await`; its function resumes at a later task (ADR 0056 step 2) | `swiftforge-webapi/tests/fetch_async.rs::an_awaited_fetch_does_not_hold_the_script` |
| A cancelled request stops while its body arrives, and a cancelled group reaches the transport (ADR 0056 D7) | `swiftforge-net/tests/abort.rs::a_cancelled_request_stops_while_its_body_arrives`, `a_cancelled_group_reports_cancelled_and_hands_its_flag_to_the_transport` |
| A closed document wakes every waiting fetch worker (ADR 0056 step 2) | `swiftforge-renderer/src/brokered.rs::closing_a_document_wakes_every_waiter` |
| One six-per-host budget for a whole browser session and its frames (ADR 0056 D3) | `swiftforge-browser/src/resources.rs::one_host_never_has_more_than_six_requests_from_two_documents` |
| A script `fetch` runs on a worker, so the statement after it runs first (ADR 0056 step 2) | `swiftforge-webapi/tests/fetch_async.rs::a_statement_after_fetch_runs_before_the_answer`, `an_awaited_fetch_answers`; on the load path `swiftforge-page/tests/fetch_async.rs::a_statement_after_fetch_runs_before_the_answer_on_the_load_path`, in a renderer process `swiftforge-renderer/tests/process_scripts.rs::a_script_fetch_does_not_hold_the_script` |
| WebSocket RFC 6455 over `ws`/`wss`, on by default (`websocket`) | `tests/websocket.rs::a_sent_message_comes_back_through_the_socket`, `a_ping_is_answered_with_a_pong`, `a_fragmented_message_is_joined`, `a_handshake_with_the_wrong_accept_key_is_refused`, `an_answer_that_is_not_101_is_refused`, `a_secure_socket_handshakes_over_tls` |

The HTTP/2 dependencies are behind the `http2` default feature, licences written
beside them.

## Work, in this order

1. **A streaming body over `h2`** — done (`src/http2_stream.rs`, `Http2Client::open`):
   the body is handed out as a live reader while the connection stays owned.
   Test: `tests/http2.rs::a_streaming_body_uses_h2`. Server push is refused with
   a stream reset: `tests/http2.rs::a_push_promise_the_page_ignores_does_not_break_the_request`.
2. **Close an idle kept connection.** The pool keeps one per visited authority
   until the fetcher drops.
3. **Parallel subresources in the page.** `ResourceScheduler` runs four at once;
   `swiftforge-page` still loads sequentially. That file belongs to the page
   pipeline, so agree the hand-off first.
   Test: `swiftforge-page/tests/subresources.rs::four_images_are_in_flight_at_once`.
4. **`zstd`, TLS session resumption, ECH.** One test each, local server.
5. **OCSP, client certificates** — each needs a decision record. Proxy is done
   (`with_proxy`, standard variables) and DoH is done (ADR 0063), both in front
   of every transport.
6. **HTTP/3 (QUIC)** — done as a new transport, not a flag: `src/http3.rs`,
   off by default (`http3`), one request per connection with the body read
   whole.
7. **WebSocket (RFC 6455)** — the transport is done (`src/websocket/`, on by
   default): handshake with a checked `Sec-WebSocket-Accept`, masked frames,
   fragments, ping/pong, close, `ws` and `wss`. The `new WebSocket` page
   object is step 5 of `chrome-parity.md`, not this stream, and it needs the
   broker and an IPC message.

## Traps

- The renderer has no network (ADR 0010): every fetch stays brokered.
- A disk cache lives under `SF_HOME`, is size bounded, never answers with another
  origin's entry.
- TLS errors are never ignored, over any transport.

## Commands

```sh
cargo test -p swiftforge-net
cargo test -p swiftforge-browser
cargo test -p swiftforge-net --test http2
```

## Done when

- Each test uses a loopback server or `MockFetcher`, never the real internet.
- `docs/standards/networking.md` rows name the tests; what stays absent is
  written.
- Every touched file is inside the file limit (`docs/engineering/rust-guidelines.md`).
