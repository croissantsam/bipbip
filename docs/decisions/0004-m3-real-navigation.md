# ADR 0004 — M3 real navigation

Status: Accepted
Date: 2026-11-28

## Context

M2 ran scripts on local fixtures. M3 requires real navigation: HTTP/HTTPS,
resource loading (stylesheets, scripts, images), redirects, and basic
cookies/cache — without special-casing and while keeping tests offline and
reproducible.

## Decision

- **`swiftforge-net`**: a `Fetcher` trait abstracts transport so the rest of the
  engine is client-agnostic and testable. `MockFetcher` (offline) backs tests;
  `UreqFetcher` (ureq + rustls, behind the `ureq` default feature) is the real
  transport. TLS validation is always on. Redirects are followed manually to
  enforce `RedirectPolicy` and capture the final URL. Includes a `CookieJar`
  (name/value/path/domain) and a `Cache` honoring `Cache-Control: max-age` on a
  logical clock (the engine has no wall clock).
- **`swiftforge_page::navigate`**: fetches HTML, discovers and loads
  subresources in order (stylesheets → external scripts → inline scripts →
  images), resolves relative URLs against the final document URL, injects author
  CSS as a `<style>` node so the cascade applies it, runs scripts, and renders.
  Returns a `NavigationReport` (counts + failures).
- **FFI**: `sf_page_load_url` now handles `http://`/`https://` via `navigate`
  with a `UreqFetcher`; `file://` unchanged; other schemes report unimplemented.
- **Tests** stay offline via `MockFetcher`; no real network in CI.

## Consequences

- Real websites can be fetched and rendered through the same pipeline as
  fixtures, with subresources. Verified by navigation tests (stylesheet applied,
  external script mutates DOM, redirect to final URL, image counting).
- Images are fetched and counted but not decoded (codec is a later milestone).
- Cookies lack a real expiry clock; cache uses a logical clock. Documented.
- Single-process, no CSP/isolation yet; not a secure browser.
- 77 workspace tests pass; engine + app build.

## Verification

- `cargo test --workspace` -> 77 tests pass (net + navigation + ffi).
- `xcodebuild` succeeds; engine static lib rebuilt with the ureq transport.