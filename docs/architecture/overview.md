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
  ├── swiftforge-dom    Arena DOM
  ├── swiftforge-html   HTML tokenizer + tree builder
  ├── swiftforge-css    CSS tokenizer/parser, selectors, cascade
  ├── swiftforge-js     JS lexer, parser, AST, interpreter
  ├── swiftforge-layout Block-flow layout + text wrapping
  ├── swiftforge-text   Shaping/measurement abstraction
  ├── swiftforge-display Display list
  ├── swiftforge-render Software RGBA rasterizer
  ├── swiftforge-page   End-to-end pipeline + navigation
  ├── swiftforge-webapi DOM bindings, events, timers, event loop
  └── swiftforge-net    HTTP/HTTPS fetcher (trait + mock + ureq)
          │
          ▼
Software rendering backend (Metal planned)
```

## Current status

- Milestones M0–M10 are implemented as documented in `README.md` and the ADRs
  in `docs/decisions/` (M10 single-process research browser).
- Rendering is currently software-only (RGBA canvas); Metal backend is planned.
- Text is measured by the platform text system: layout asks CoreText for the
  width, ascent/descent and per-character advances of the same system UI font
  the Swift shell draws with, so computed and drawn widths agree (ADR 0011).
  Elsewhere the deterministic built-in shaper keeps the engine headless.
- JavaScript is a tree-walking interpreter (no JIT/GC tracing yet).
- Networking uses a `Fetcher` trait with `MockFetcher` (tests) and
  `UreqFetcher` (production, rustls).
- Speedometer 3.1 runs through the real harness but remains compatibility-gated
  (no official score claimed).
- The engine renders the real **Croissant** app (React 19 + TanStack Start): home,
  contact, explore and stack pages paint real content (see
  `STREAMING_HYDRATION_STATUS.md`).

## Threading

The engine is **thread-confined**: all FFI calls must occur on the thread that
created the engine (currently the main thread). This is documented as a
precondition and not yet enforced.

## Status codes

`SFStatus.code`: 0 ok, 1 invalid handle, 2 invalid utf-8, 3 unimplemented,
4 internal, 5 IO. The last error message is retrievable via
`sf_engine_last_error()` and is valid until the next FFI call on the same thread.