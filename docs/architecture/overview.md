# Architecture overview

SwiftForge is split into a Rust engine and a Swift shell that communicate over a
narrow C ABI. The shell's chrome is SwiftUI; the page surface is an AppKit view
that draws the engine's pixels (ADR 0060). The shell contains no engine logic; the engine depends on
no UI state.

```text
SwiftForge macOS App (SwiftUI chrome + AppKit page surface)
  └── EngineBridge (Engine, Page wrappers over the C ABI)
          │ C ABI (opaque handles, status codes)
          ▼
SwiftForge Engine (Rust)
  ├── swiftforge-core   Browser / Page / Frame lifecycle
  ├── swiftforge-ffi    C ABI boundary
  ├── swiftforge-dom    Arena DOM
  ├── swiftforge-html   HTML tokenizer + tree builder
  ├── swiftforge-css    CSS tokenizer/parser, selectors, cascade
  ├── swiftforge-js     JS interpreter, value model, builtins, cycle collector
  ├── swiftforge-js-syntax  JS front end: lexer, AST, parser (ADR 0053)
  ├── swiftforge-js-regex   JS RegExp engine: compile and match (ADR 0053)
  ├── swiftforge-js-intl    JS formatting: Intl, date math, zones, codecs (ADR 0072)
  ├── swiftforge-wasm   WebAssembly decoder/VM, installed by the host (ADR 0047)
  ├── swiftforge-canvas Canvas 2D + WebGL 1 contexts and their surfaces
  ├── swiftforge-webaudio   Web Audio graph, over its own host trait (ADR 0051)
  ├── swiftforge-media      <video>/<audio> elements, over its own host trait
  ├── swiftforge-selection  Range/Selection, over its own host trait
  ├── swiftforge-media-codec PCM WAVE and MJPEG AVI decoding
  ├── swiftforge-indexeddb The indexedDB binding, over its own host trait
  ├── swiftforge-opfs     navigator.storage and the origin private file system
  ├── swiftforge-cache-storage window.caches and the Cache objects
  ├── swiftforge-layout Block-flow layout + text wrapping
  ├── swiftforge-text   Shaping/measurement abstraction
  ├── swiftforge-display Display list
  ├── swiftforge-render Software RGBA rasterizer (serial and tiled)
  ├── swiftforge-gpu    Metal backend, feature-gated, spike only
  ├── swiftforge-page   End-to-end pipeline + navigation
  ├── swiftforge-webapi DOM bindings, events, timers, event loop
  ├── swiftforge-net    HTTP/HTTPS fetcher (trait + mock + ureq)
  ├── swiftforge-origin Origin/site identity and normalization
  ├── swiftforge-ipc    Browser ↔ renderer message protocol and framing
  ├── swiftforge-browser Browser-side renderer session (spawn, frames, crash)
  ├── swiftforge-renderer The renderer process binary
  ├── swiftforge-oracle Differential raster oracle (tiny-skia)
  └── swiftforge-bench  Microbenchmarks, Speedometer harness, site probes
          │
          ▼
Software rendering backend (Metal planned)
```

## Current status

- Milestones M0–M10 are implemented, plus post-M10 work (process isolation,
  CSP/CORS subset, grid/tables/sticky, borders/shadows/outlines, `@keyframes`).
  The capability detail lives in `docs/standards/` and the ADRs in
  `docs/decisions/`.
- Production runs the engine out of process: a sandboxed renderer per site, a
  browser-side broker for network and frames, and crash containment (ADR 0010).
  The browser also owns each renderer's limits — node count, resident memory,
  CPU per document and a hang watchdog — and kills a process that crosses one,
  as it would kill a crashed one, naming the limit on the crash page and in the
  shell. If the renderer cannot start, loads fail rather than falling back
  to the shell process. Only a debug/test host may opt into the in-process engine
  with `SF_RENDERER=in-process`; a Release binary refuses that escape.
- Rendering is software-only (RGBA canvas); the Metal backend is still planned.
  Text is measured by the platform text system (CoreText metrics, ADR 0011) and
  drawn by the shell; the deterministic built-in shaper keeps the engine
  headless.
- JavaScript is a tree-walking interpreter with a microtask queue, ES modules and
  async/await (pumped event loop), an inline cache and a profiler. Memory is
  reference-counted plus a bounded trial-deletion cycle collector (ADR 0042):
  cycles wider than the collection window are only reclaimed by an explicit full
  pass. There is no tracing heap and no JIT yet.
- Networking uses a `Fetcher` trait with `MockFetcher` (tests) and
  `UreqFetcher` (production, ureq 3 + rustls, gzip); cookies carry
  `Secure`/`HttpOnly`/`SameSite` and quotas.
- Speedometer 3.1 runs through the real harness but remains score-gated: on the
  2026-12-10 run 14 of the 20 suites answer OK and 6 fail on an uncaught page
  error of their own, so no official score is claimed (the score needs 20 of 20
  that work). The tests skip when the `/tmp/speedo` mirror is absent. Per-pass
  detail is in `docs/performance/speedometer-run.md`.
- The engine renders the real **Croissant** app (React 19 + TanStack Start): home,
  contact, explore and stack pages paint real content (see
  `STREAMING_HYDRATION_STATUS.md`).
- Web Audio, media elements and selection live in their own crates
  (`swiftforge-webaudio`, `swiftforge-media`, `swiftforge-selection`), each over
  a small `Host` trait the page host layer implements, and the WAVE/AVI decoders
  they share are `swiftforge-media-codec` (ADR 0051). `swiftforge-webapi` now
  answers only for the page host layer; no web API family reads `WebState`.

## Threading

The engine is **thread-confined**: every FFI call must occur on the thread that
created the engine. The shell funnels every call onto one serial thread
(`EngineThread`, `swiftforge.engine`).

This is **enforced**. Each handle records the thread id that created it, and
every `sf_*` call compares that id with `std::thread::current().id()` before it
reads or writes anything. A call from any other thread is refused with code `7`
(`SF_ERR_WRONG_THREAD`) and changes nothing: a getter answers 0 or null, a setter
returns the status, and `sf_page_destroy`/`sf_engine_destroy` free nothing, so a
handle reached from the wrong thread leaks instead of being dropped off its own
thread. The check is one id comparison; there is no lock and no allocation.

The refusal message lives in a thread-local buffer, so `sf_engine_last_error()`
must be read on the thread that made the refused call. The proof is
`swiftforge-ffi/tests/threads.rs`.

Because a load occupies that thread synchronously and cannot be cancelled, the
shell queues what arrives meanwhile (ADR 0041). The shell never waits on that
thread from the main one for a frame or a click: the call is queued, and its
result lands on the main queue (ADR 0059).

## One backend per page

A page's document runs in a renderer process (production) or in this process
(debug/test only, ADR 0010). The C ABI does not branch on that split: `SFPage`
holds one `Backend` value (`swiftforge-ffi/src/backend.rs`, ADR 0046), and each
`sf_*` call makes one call into it. `sf_page_is_remote` still reports which side
is running.

## Status codes

`SFStatus.code`: 0 ok, 1 invalid handle, 2 invalid utf-8, 3 unimplemented,
4 internal, 5 IO, 6 invalid arg, 7 wrong thread. The last error message is
retrievable via
`sf_engine_last_error()` and is valid until the next FFI call on the same thread.