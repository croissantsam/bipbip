# Architecture overview

SwiftForge is split into a Rust engine and a Swift/AppKit shell that communicate
over a narrow C ABI. The shell contains no engine logic; the engine depends on
no UI state.

```text
SwiftForge macOS App (Swift / AppKit)
  └── EngineBridge (Engine, Page wrappers over the C ABI)
          │ C ABI (opaque handles, status codes)
          ▼
SwiftForge Engine (Rust)
  ├── swiftforge-core   Browser / Page / Frame lifecycle
  ├── swiftforge-ffi    C ABI boundary
  └── (future) net, html, dom, js, css, style, layout, text, display, render, webapi
          │
          ▼
Metal backend (future)
```

## Current crates (M0)

- `swiftforge-core` — `Browser`, `Page`, `PageState`, `Viewport`, error type.
- `swiftforge-ffi` — opaque `SFEngine` / `SFPage` handles and the C symbols.
- `swiftforge-bench` — placeholder for future microbenchmarks.

## Threading

The engine is **thread-confined**: all FFI calls must occur on the thread that
created the engine (currently the main thread). This is documented as a
precondition and not yet enforced.

## Status codes

`SFStatus.code`: 0 ok, 1 invalid handle, 2 invalid utf-8, 3 unimplemented,
4 internal. The last error message is retrievable via `sf_engine_last_error()`
and is valid until the next FFI call on the same thread.