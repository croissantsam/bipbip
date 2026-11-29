# Networking support matrix (M3)

The engine fetches through the `Fetcher` trait. Tests use `MockFetcher`
(offline, deterministic); production uses `UreqFetcher` (ureq + rustls).

| Feature | Status | Notes |
|---|---|---|
| HTTP / HTTPS GET | ✅ | TLS validation always on |
| Redirects (3xx) | ✅ | Manual follow, `max` 10, relative Location resolved |
| Request/response headers | ✅ | Case-insensitive lookup |
| Content types | ✅ | Params stripped, lowercased |
| Cache-Control max-age | ✅ | Logical clock (no wall clock in engine) |
| Cookies | ⚠️ | name=value, path, domain match; no real expiry clock |
| Resource cancellation | ❌ | |
| Prioritization | ❌ | Sequential loading in M3 |
| Compression (gzip) | ✅ | via ureq gzip feature |
| Charset decoding | ⚠️ | UTF-8 (lossy); other charsets not decoded |
| CSP / origin security | ❌ | Planned; single-process, not isolated |
| WebSockets, HTTP/2 tuning | ❌ | |

## Subresource loading

`swiftforge_page::navigate` fetches the HTML, then:
1. `<link rel=stylesheet>` → fetched, CSS concatenated and applied.
2. External `<script src>` (document order), then inline `<script>`.
3. `<img src>` → fetched and counted (decode lands with a codec).

Relative URLs resolve against the final document URL. Failures are collected in
`NavigationReport.failed` and surfaced as the FFI last-error (first failure).

## Security posture

TLS certificate errors are never ignored. This is a single-process research
browser: no site isolation, no CSP enforcement yet. Do not treat as a secure
general-purpose browser until a threat model and isolation exist.