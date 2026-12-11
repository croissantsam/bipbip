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

The HTTP/2 dependencies are behind the `http2` default feature, licences written
beside them.

## Work, in this order

1. **A streaming body over `h2`** (`open`, SSE, downloads stay HTTP/1.1). The
   body must be handed out as a live reader while the connection stays owned —
   a different API from the pooled `SendRequest`. No test exists for it yet.
2. **Close an idle kept connection.** The pool keeps one per visited authority
   until the fetcher drops.
3. **Parallel subresources in the page.** `ResourceScheduler` runs four at once;
   `swiftforge-page` still loads sequentially. That file belongs to the page
   pipeline, so agree the hand-off first.
   Test: `swiftforge-page/tests/subresources.rs::four_images_are_in_flight_at_once`.
4. **`zstd`, TLS session resumption, ECH.** One test each, local server.
5. **OCSP, client certificates, proxy, DoH** — each needs a decision record.
6. **HTTP/3 (QUIC)** last: a new transport, not a flag.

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
