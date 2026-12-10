# Stream 05 — full network stack (plan step 13)

Mission: fetch like a modern browser — parallel, HTTP/2, cached on disk, with
real charset and compression support, downloads and streaming.

Own: `rust/crates/swiftforge-net/**`, `rust/crates/swiftforge-browser/**`, new
tests under `rust/crates/swiftforge-net/tests/`, `docs/standards/networking.md`.

Do not touch: `swiftforge-page` (the pipeline; stream 02 owns its new files),
`swiftforge-webapi`, the FFI, the shell.

## Work, in this order

1. **Charsets** (`windows-1252`, `iso-8859-1`) and **brotli**.
   Tests: `swiftforge-net/tests/charset.rs::a_windows_1252_document_decodes_to_accented_text`,
   `compression.rs::a_brotli_body_is_decoded`.
2. **Parallel subresources with priority and cancellation.**
   Test: `swiftforge-page/tests/subresources.rs::four_images_are_in_flight_at_once`
   (write it in a new `net/tests` file if the page file is owned; say so).
   Cancellation: `a_navigation_cancels_the_pending_loads`.
3. **Disk cache** under `SF_HOME`, bounded, per origin, `ETag`/`Last-Modified`.
   Tests: `swiftforge-net/tests/disk_cache.rs::a_disk_entry_answers_a_request_after_a_restart`,
   `cache_revalidation.rs::a_304_answers_with_the_stored_body`,
   and the non-negotiable `a_cached_entry_is_never_served_to_another_origin`.
4. **HTTP/2 over ALPN.** If ureq 3 cannot, add `h2` + `rustls` (one line,
   licence noted) and keep the same `Fetcher` trait.
   Test: `swiftforge-net/tests/http2.rs::an_https_request_negotiates_http_2_by_alpn`.
5. **Downloads, range requests, streaming, SSE.**
   Tests: `download.rs::a_download_writes_its_bytes_and_reports_progress`,
   `range.rs::a_range_request_answers_only_the_asked_bytes`,
   `sse.rs::an_event_stream_delivers_three_events_in_order`.
6. **HSTS, OCSP, client certificates, proxy, DoH** — in that order.
   Test: `hsts.rs::a_plain_http_url_is_upgraded_after_the_header`.
7. **HTTP/3 (QUIC)** last. It is a new transport, not a flag.

## Traps

- The renderer has no network (ADR 0010). Every fetch stays brokered in the
  browser process; keep it that way.
- A disk cache writes to the user's disk. It must live under `SF_HOME`, be size
  bounded, and never answer with another origin's entry.
- `ureq` never ignores a certificate error today. Do not relax that for HTTP/2
  or HTTP/3.

## Commands

```sh
cargo test -p swiftforge-net
cargo test -p swiftforge-browser
cargo test -p swiftforge-net --test http2
```

## Done when

- Each test uses a local server (dev-dependency) or `MockFetcher`, never the
  real internet.
- `docs/standards/networking.md` ❌ rows that moved to ✅ are updated with test
  names; what stays absent (HTTP/3 until step 7, DoH, proxy) is still written.
