# ADR 0001 — M0 build and bridge

Status: Accepted
Date: 2026-11-28

## Context

M0 requires a buildable Cargo workspace, a launching macOS app, a Rust engine
lifecycle, a C ABI bridge, logging/error handling, and a minimal integration
test — with no browser-engine dependencies.

## Decision

- **Workspace layout** mirrors the instruction's repository structure. Only
  crates with real content are created (`core`, `ffi`, `bench`); empty placeholder
  crates are deferred to avoid one-function wrappers.
- **Bridge**: opaque `SFEngine`/`SFPage` handles, explicit create/destroy,
  status-code returns, and a thread-local last-error buffer. No Rust types cross
  the boundary. Functions are `extern "C"` and `#[no_mangle]`.
- **Header generation**: `cbindgen` produces `swiftforge_ffi.h`; the Xcode target
  consumes it through a bridging header and links the static library.
- **Swift shell**: `Engine`/`Page` RAII classes wrap the handles. The view
  controller forwards commands and renders engine-reported state only.
- **Build scripts**: `build-engine.sh`, `build-app.sh`, `run.sh`.
- **Tracing** via the `tracing` crate for lifecycle observability.

## Consequences

- The shell and engine are decoupled and independently testable.
- Thread-safety is a documented precondition, not yet enforced.
- Navigation is intentionally unimplemented: `sf_page_load_url` transitions state
  and returns `unimplemented` until M1.
- The Info.plist copy-resources warning is cosmetic and benign.

## Verification

- `cargo test --workspace` passes (core lifecycle + FFI bridge integration tests).
- `xcodebuild ... build` succeeds; the app launches (`open` + process check).
- `nm` confirms `sf_engine_create` / `sf_page_create` are linked into the app.